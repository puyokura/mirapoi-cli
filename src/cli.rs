use crate::wire::{AppError, AppResult, ProfileUpdateRequest};
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Json,
    Table,
}

#[derive(Debug, Clone)]
pub struct GlobalOpts {
    pub config_path: Option<PathBuf>,
    pub state_path: Option<PathBuf>,
    pub base_url: Option<String>,
    pub output: OutputMode,
    pub output_explicit: bool,
}

impl Default for GlobalOpts {
    fn default() -> Self {
        Self {
            config_path: None,
            state_path: None,
            base_url: None,
            output: OutputMode::Json,
            output_explicit: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MutationFlags {
    pub dry_run: bool,
    pub yes: bool,
}

#[derive(Debug, Clone)]
pub enum Command {
    Version,
    Help,
    Mcp,
    Doctor,
    Config,
    HowToPlay,
    Me,
    Questions {
        status: String,
        category: Option<String>,
        cursor: Option<String>,
    },
    Question {
        id: String,
    },
    Predictions,
    History,
    BonusStatus,
    BonusClaim(MutationFlags),
    Missions {
        one_time: bool,
    },
    Gifts,
    Redemptions,
    RedemptionsCap,
    RedemptionCode {
        id: String,
    },
    ReferralStatus,
    ReferralRedeem {
        code: String,
        flags: MutationFlags,
    },
    Notifications {
        limit: Option<u32>,
    },
    NotificationsRead {
        all: bool,
        ids: Option<Vec<String>>,
        flags: MutationFlags,
    },
    OnboardingStatus,
    OnboardingComplete(MutationFlags),
    Offerwall {
        provider: String,
    },
    BetPlace {
        question_id: String,
        option_index: u32,
        stake: u64,
        key: Option<String>,
        flags: MutationFlags,
    },
    BetUpdate {
        bet_id: String,
        option_index: u32,
        stake: u64,
        key: Option<String>,
        flags: MutationFlags,
    },
    BetCancel {
        bet_id: String,
        flags: MutationFlags,
    },
    Claim {
        position_id: String,
        receive_as: String,
        flags: MutationFlags,
    },
    ClaimAll {
        receive_as: String,
        flags: MutationFlags,
    },
    Redeem {
        gift_id: String,
        key: Option<String>,
        flags: MutationFlags,
    },
    ProfileUpdate {
        req: ProfileUpdateRequest,
        flags: MutationFlags,
    },
    ProfileUpdateName {
        name: String,
        flags: MutationFlags,
    },
    PhoneStart {
        phone: String,
        flags: MutationFlags,
    },
    PhoneCheck {
        phone: String,
        code: String,
        flags: MutationFlags,
    },
    PushEnabled {
        enabled: bool,
        flags: MutationFlags,
    },
    AuthStatus {
        verify: bool,
    },
    AuthLoginStart {
        email: String,
        flags: MutationFlags,
    },
    AuthLoginVerify {
        email: String,
        otp: String,
        name: Option<String>,
        flags: MutationFlags,
    },
    AuthImport {
        cookie: Option<String>,
        from_stdin: bool,
        dry_run: bool,
    },
    AuthLogout(MutationFlags),
    AuthEmailChangeStart {
        new_email: String,
        flags: MutationFlags,
    },
    AuthEmailChangeVerify {
        new_email: String,
        otp: String,
        flags: MutationFlags,
    },
}

#[derive(Debug, Clone)]
pub struct ParsedCli {
    pub global: GlobalOpts,
    pub command: Command,
}

pub fn parse_args(raw_args: &[String]) -> AppResult<ParsedCli> {
    let mut global = GlobalOpts::default();
    let mut rest: Vec<String> = Vec::new();

    let mut i = 0;
    while i < raw_args.len() {
        let arg = &raw_args[i];
        match arg.as_str() {
            "--config" => {
                let v = next_val(raw_args, &mut i, "--config")?;
                global.config_path = Some(PathBuf::from(v));
            }
            "--state" => {
                let v = next_val(raw_args, &mut i, "--state")?;
                global.state_path = Some(PathBuf::from(v));
            }
            "--base-url" => {
                let v = next_val(raw_args, &mut i, "--base-url")?;
                global.base_url = Some(v);
            }
            "--table" => {
                if global.output_explicit && global.output == OutputMode::Json {
                    return Err(AppError::Validation(
                        "--table と --json は同時に指定できません".to_string(),
                    ));
                }
                global.output = OutputMode::Table;
                global.output_explicit = true;
            }
            "--json" => {
                if global.output_explicit && global.output == OutputMode::Table {
                    return Err(AppError::Validation(
                        "--table と --json は同時に指定できません".to_string(),
                    ));
                }
                global.output = OutputMode::Json;
                global.output_explicit = true;
            }
            _ => rest.push(arg.clone()),
        }
        i += 1;
    }

    if rest.is_empty() {
        return Ok(ParsedCli {
            global,
            command: Command::Help,
        });
    }

    let head = rest[0].as_str();
    let tail = &rest[1..];

    let command = match head {
        "version" | "--version" | "-V" => {
            expect_no_args(tail, "version")?;
            Command::Version
        }
        "help" | "--help" | "-h" => {
            expect_no_args(tail, "help")?;
            Command::Help
        }
        "mcp" => {
            expect_no_args(tail, "mcp")?;
            if global.output_explicit {
                return Err(AppError::Validation(
                    "mcp サブコマンドでは --table / --json を指定できません".to_string(),
                ));
            }
            Command::Mcp
        }
        "doctor" => {
            expect_no_args(tail, "doctor")?;
            Command::Doctor
        }
        "config" => {
            expect_no_args(tail, "config")?;
            Command::Config
        }
        "how-to-play" => {
            expect_no_args(tail, "how-to-play")?;
            Command::HowToPlay
        }
        "me" => {
            expect_no_args(tail, "me")?;
            Command::Me
        }
        "questions" => parse_questions(tail)?,
        "question" => parse_single_positional(tail, "question", "question_id")
            .map(|id| Command::Question { id })?,
        "predictions" => {
            expect_no_args(tail, "predictions")?;
            Command::Predictions
        }
        "history" => {
            expect_no_args(tail, "history")?;
            Command::History
        }
        "bonus" => parse_bonus(tail)?,
        "missions" => parse_missions(tail)?,
        "gifts" => {
            expect_no_args(tail, "gifts")?;
            Command::Gifts
        }
        "redemptions" => {
            expect_no_args(tail, "redemptions")?;
            Command::Redemptions
        }
        "redemptions-cap" => {
            expect_no_args(tail, "redemptions-cap")?;
            Command::RedemptionsCap
        }
        "redemption-code" => parse_single_positional(tail, "redemption-code", "redemption_id")
            .map(|id| Command::RedemptionCode { id })?,
        "referral" => parse_referral(tail)?,
        "notifications" => parse_notifications(tail)?,
        "notifications-read" => parse_notifications_read(tail)?,
        "onboarding" => parse_onboarding(tail)?,
        "offerwall" => parse_offerwall(tail)?,
        "bet" => parse_bet(tail)?,
        "claim" => parse_claim(tail)?,
        "claim-all" => parse_claim_all(tail)?,
        "redeem" => parse_redeem(tail)?,
        "profile" => parse_profile(tail)?,
        "phone" => parse_phone(tail)?,
        "push-enabled" => parse_push_enabled(tail)?,
        "auth" => parse_auth(tail)?,
        other => {
            return Err(AppError::Validation(format!(
                "不明なサブコマンドです: {other}（`mirapoi help` を確認してください）"
            )));
        }
    };

    Ok(ParsedCli { global, command })
}

fn next_val(args: &[String], idx: &mut usize, flag: &str) -> AppResult<String> {
    if *idx + 1 >= args.len() {
        return Err(AppError::Validation(format!("{flag} には値が必要です")));
    }
    *idx += 1;
    Ok(args[*idx].clone())
}

fn expect_no_args(args: &[String], cmd: &str) -> AppResult<()> {
    if let Some(first) = args.first() {
        return Err(AppError::Validation(format!(
            "{cmd} は未対応の引数/フラグを受け付けません: {first}"
        )));
    }
    Ok(())
}

fn parse_single_positional(args: &[String], cmd: &str, label: &str) -> AppResult<String> {
    if args.is_empty() {
        return Err(AppError::Validation(format!(
            "{cmd} には <{label}> が必要です"
        )));
    }
    if args[0].starts_with('-') {
        return Err(AppError::Validation(format!(
            "{cmd} で未対応のフラグが指定されました: {}",
            args[0]
        )));
    }
    if args.len() > 1 {
        return Err(AppError::Validation(format!(
            "{cmd} に余剰な引数が指定されました: {}",
            args[1]
        )));
    }
    Ok(args[0].clone())
}

fn parse_bool_str(flag: &str, raw: &str) -> AppResult<bool> {
    match raw {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err(AppError::Validation(format!(
            "{flag} には true または false を指定してください: {raw}"
        ))),
    }
}

fn parse_questions(args: &[String]) -> AppResult<Command> {
    let mut status = "open".to_string();
    let mut category = None;
    let mut cursor = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--status" => status = next_val(args, &mut i, "--status")?,
            "--category" => category = Some(next_val(args, &mut i, "--category")?),
            "--cursor" => cursor = Some(next_val(args, &mut i, "--cursor")?),
            other => {
                return Err(AppError::Validation(format!(
                    "questions で未対応の引数です: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(Command::Questions {
        status,
        category,
        cursor,
    })
}

fn parse_bonus(args: &[String]) -> AppResult<Command> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(AppError::Validation(
            "bonus にはサブコマンド (status | claim) が必要です".to_string(),
        ));
    };
    let tail = &args[1..];
    match sub {
        "status" => {
            expect_no_args(tail, "bonus status")?;
            Ok(Command::BonusStatus)
        }
        "claim" => Ok(Command::BonusClaim(parse_mutation_only(
            tail,
            "bonus claim",
        )?)),
        other => Err(AppError::Validation(format!(
            "bonus の不明なサブコマンドです: {other}"
        ))),
    }
}

fn parse_missions(args: &[String]) -> AppResult<Command> {
    let mut one_time = true;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--one-time" => {
                let v = next_val(args, &mut i, "--one-time")?;
                one_time = parse_bool_str("--one-time", &v)?;
            }
            other => {
                return Err(AppError::Validation(format!(
                    "missions で未対応の引数です: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(Command::Missions { one_time })
}

fn parse_referral(args: &[String]) -> AppResult<Command> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(AppError::Validation(
            "referral にはサブコマンド (status | redeem) が必要です".to_string(),
        ));
    };
    let tail = &args[1..];
    match sub {
        "status" => {
            expect_no_args(tail, "referral status")?;
            Ok(Command::ReferralStatus)
        }
        "redeem" => {
            let mut code = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--code" => code = Some(next_val(tail, &mut i, "--code")?),
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "referral redeem で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            let code = code.ok_or_else(|| {
                AppError::Validation("referral redeem には --code <CODE> が必要です".to_string())
            })?;
            Ok(Command::ReferralRedeem { code, flags })
        }
        other => Err(AppError::Validation(format!(
            "referral の不明なサブコマンドです: {other}"
        ))),
    }
}

fn parse_notifications(args: &[String]) -> AppResult<Command> {
    let mut limit = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--limit" => {
                let raw = next_val(args, &mut i, "--limit")?;
                let n = raw.parse::<u32>().map_err(|_| {
                    AppError::Validation(format!("--limit は整数で指定してください: {raw}"))
                })?;
                limit = Some(n);
            }
            other => {
                return Err(AppError::Validation(format!(
                    "notifications で未対応の引数です: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(Command::Notifications { limit })
}

fn parse_notifications_read(args: &[String]) -> AppResult<Command> {
    let mut all = false;
    let mut ids: Option<Vec<String>> = None;
    let mut flags = MutationFlags {
        dry_run: false,
        yes: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--all" => all = true,
            "--ids" => {
                let raw = next_val(args, &mut i, "--ids")?;
                let list: Vec<String> = raw
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                ids = Some(list);
            }
            "--dry-run" => flags.dry_run = true,
            "--yes" => flags.yes = true,
            other => {
                return Err(AppError::Validation(format!(
                    "notifications-read で未対応の引数です: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(Command::NotificationsRead { all, ids, flags })
}

fn parse_onboarding(args: &[String]) -> AppResult<Command> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(AppError::Validation(
            "onboarding にはサブコマンド (status | complete) が必要です".to_string(),
        ));
    };
    let tail = &args[1..];
    match sub {
        "status" => {
            expect_no_args(tail, "onboarding status")?;
            Ok(Command::OnboardingStatus)
        }
        "complete" => Ok(Command::OnboardingComplete(parse_mutation_only(
            tail,
            "onboarding complete",
        )?)),
        other => Err(AppError::Validation(format!(
            "onboarding の不明なサブコマンドです: {other}"
        ))),
    }
}

fn parse_offerwall(args: &[String]) -> AppResult<Command> {
    let mut provider = "default".to_string();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--provider" => provider = next_val(args, &mut i, "--provider")?,
            other => {
                return Err(AppError::Validation(format!(
                    "offerwall で未対応の引数です: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(Command::Offerwall { provider })
}

fn parse_bet(args: &[String]) -> AppResult<Command> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(AppError::Validation(
            "bet にはサブコマンド (place | update | cancel) が必要です".to_string(),
        ));
    };
    let tail = &args[1..];
    match sub {
        "place" => {
            let mut question_id = None;
            let mut option_index = None;
            let mut stake = None;
            let mut key = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--question-id" => question_id = Some(next_val(tail, &mut i, "--question-id")?),
                    "--option" => {
                        let raw = next_val(tail, &mut i, "--option")?;
                        option_index = Some(raw.parse::<u32>().map_err(|_| {
                            AppError::Validation(format!(
                                "--option は非負整数で指定してください: {raw}"
                            ))
                        })?);
                    }
                    "--stake" => {
                        let raw = next_val(tail, &mut i, "--stake")?;
                        stake = Some(raw.parse::<u64>().map_err(|_| {
                            AppError::Validation(format!(
                                "--stake は正の整数で指定してください: {raw}"
                            ))
                        })?);
                    }
                    "--key" => key = Some(next_val(tail, &mut i, "--key")?),
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "bet place で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            Ok(Command::BetPlace {
                question_id: question_id.ok_or_else(|| {
                    AppError::Validation("bet place には --question-id が必要です".to_string())
                })?,
                option_index: option_index.ok_or_else(|| {
                    AppError::Validation("bet place には --option が必要です".to_string())
                })?,
                stake: stake.ok_or_else(|| {
                    AppError::Validation("bet place には --stake が必要です".to_string())
                })?,
                key,
                flags,
            })
        }
        "update" => {
            if tail.is_empty() || tail[0].starts_with('-') {
                return Err(AppError::Validation(
                    "bet update には先頭引数 <BET_ID> が必要です".to_string(),
                ));
            }
            let bet_id = tail[0].clone();
            let mut option_index = None;
            let mut stake = None;
            let mut key = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 1;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--option" => {
                        let raw = next_val(tail, &mut i, "--option")?;
                        option_index = Some(raw.parse::<u32>().map_err(|_| {
                            AppError::Validation(format!(
                                "--option は非負整数で指定してください: {raw}"
                            ))
                        })?);
                    }
                    "--stake" => {
                        let raw = next_val(tail, &mut i, "--stake")?;
                        stake = Some(raw.parse::<u64>().map_err(|_| {
                            AppError::Validation(format!(
                                "--stake は正の整数で指定してください: {raw}"
                            ))
                        })?);
                    }
                    "--key" => key = Some(next_val(tail, &mut i, "--key")?),
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "bet update で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            Ok(Command::BetUpdate {
                bet_id,
                option_index: option_index.ok_or_else(|| {
                    AppError::Validation("bet update には --option が必要です".to_string())
                })?,
                stake: stake.ok_or_else(|| {
                    AppError::Validation("bet update には --stake が必要です".to_string())
                })?,
                key,
                flags,
            })
        }
        "cancel" => {
            if tail.is_empty() || tail[0].starts_with('-') {
                return Err(AppError::Validation(
                    "bet cancel には先頭引数 <BET_ID> が必要です".to_string(),
                ));
            }
            let bet_id = tail[0].clone();
            let flags = parse_mutation_only(&tail[1..], "bet cancel")?;
            Ok(Command::BetCancel { bet_id, flags })
        }
        other => Err(AppError::Validation(format!(
            "bet の不明なサブコマンドです: {other}"
        ))),
    }
}

fn parse_claim(args: &[String]) -> AppResult<Command> {
    let mut position_id = None;
    let mut receive_as = None;
    let mut flags = MutationFlags {
        dry_run: false,
        yes: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--position-id" => position_id = Some(next_val(args, &mut i, "--position-id")?),
            "--receive-as" => receive_as = Some(next_val(args, &mut i, "--receive-as")?),
            "--dry-run" => flags.dry_run = true,
            "--yes" => flags.yes = true,
            other => {
                return Err(AppError::Validation(format!(
                    "claim で未対応の引数です: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(Command::Claim {
        position_id: position_id.ok_or_else(|| {
            AppError::Validation("claim には --position-id が必要です".to_string())
        })?,
        receive_as: receive_as.ok_or_else(|| {
            AppError::Validation("claim には --receive-as (coin|point) が必要です".to_string())
        })?,
        flags,
    })
}

fn parse_claim_all(args: &[String]) -> AppResult<Command> {
    let mut receive_as = None;
    let mut flags = MutationFlags {
        dry_run: false,
        yes: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--receive-as" => receive_as = Some(next_val(args, &mut i, "--receive-as")?),
            "--dry-run" => flags.dry_run = true,
            "--yes" => flags.yes = true,
            other => {
                return Err(AppError::Validation(format!(
                    "claim-all で未対応の引数です: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(Command::ClaimAll {
        receive_as: receive_as.ok_or_else(|| {
            AppError::Validation("claim-all には --receive-as (coin|point) が必要です".to_string())
        })?,
        flags,
    })
}

fn parse_redeem(args: &[String]) -> AppResult<Command> {
    let mut gift_id = None;
    let mut key = None;
    let mut flags = MutationFlags {
        dry_run: false,
        yes: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--gift-id" => gift_id = Some(next_val(args, &mut i, "--gift-id")?),
            "--key" => key = Some(next_val(args, &mut i, "--key")?),
            "--dry-run" => flags.dry_run = true,
            "--yes" => flags.yes = true,
            other => {
                return Err(AppError::Validation(format!(
                    "redeem で未対応の引数です: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(Command::Redeem {
        gift_id: gift_id
            .ok_or_else(|| AppError::Validation("redeem には --gift-id が必要です".to_string()))?,
        key,
        flags,
    })
}

fn parse_profile(args: &[String]) -> AppResult<Command> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(AppError::Validation(
            "profile にはサブコマンド (update | update-name) が必要です".to_string(),
        ));
    };
    let tail = &args[1..];
    match sub {
        "update" => {
            let mut req = ProfileUpdateRequest::default();
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--gender" => req.gender = Some(next_val(tail, &mut i, "--gender")?),
                    "--age" => {
                        let raw = next_val(tail, &mut i, "--age")?;
                        req.age = Some(raw.parse::<u32>().map_err(|_| {
                            AppError::Validation(format!("--age は整数で指定してください: {raw}"))
                        })?);
                    }
                    "--occupation" => {
                        req.occupation = Some(next_val(tail, &mut i, "--occupation")?)
                    }
                    "--interests" => {
                        let raw = next_val(tail, &mut i, "--interests")?;
                        let list: Vec<String> = raw
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        req.interests = Some(list);
                    }
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "profile update で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            Ok(Command::ProfileUpdate { req, flags })
        }
        "update-name" => {
            let mut name = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--name" => name = Some(next_val(tail, &mut i, "--name")?),
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "profile update-name で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            Ok(Command::ProfileUpdateName {
                name: name.ok_or_else(|| {
                    AppError::Validation("profile update-name には --name が必要です".to_string())
                })?,
                flags,
            })
        }
        other => Err(AppError::Validation(format!(
            "profile の不明なサブコマンドです: {other}"
        ))),
    }
}

fn parse_phone(args: &[String]) -> AppResult<Command> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(AppError::Validation(
            "phone にはサブコマンド (start | check) が必要です".to_string(),
        ));
    };
    let tail = &args[1..];
    match sub {
        "start" => {
            let mut phone = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--phone" => phone = Some(next_val(tail, &mut i, "--phone")?),
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "phone start で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            Ok(Command::PhoneStart {
                phone: phone.ok_or_else(|| {
                    AppError::Validation("phone start には --phone が必要です".to_string())
                })?,
                flags,
            })
        }
        "check" => {
            let mut phone = None;
            let mut code = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--phone" => phone = Some(next_val(tail, &mut i, "--phone")?),
                    "--code" => code = Some(next_val(tail, &mut i, "--code")?),
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "phone check で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            Ok(Command::PhoneCheck {
                phone: phone.ok_or_else(|| {
                    AppError::Validation("phone check には --phone が必要です".to_string())
                })?,
                code: code.ok_or_else(|| {
                    AppError::Validation("phone check には --code が必要です".to_string())
                })?,
                flags,
            })
        }
        other => Err(AppError::Validation(format!(
            "phone の不明なサブコマンドです: {other}"
        ))),
    }
}

fn parse_push_enabled(args: &[String]) -> AppResult<Command> {
    let mut enabled = None;
    let mut flags = MutationFlags {
        dry_run: false,
        yes: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--enabled" => {
                let raw = next_val(args, &mut i, "--enabled")?;
                enabled = Some(parse_bool_str("--enabled", &raw)?);
            }
            "--dry-run" => flags.dry_run = true,
            "--yes" => flags.yes = true,
            other => {
                return Err(AppError::Validation(format!(
                    "push-enabled で未対応の引数です: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(Command::PushEnabled {
        enabled: enabled.ok_or_else(|| {
            AppError::Validation("push-enabled には --enabled true|false が必要です".to_string())
        })?,
        flags,
    })
}

fn parse_auth(args: &[String]) -> AppResult<Command> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(AppError::Validation(
            "auth にはサブコマンド (status | login-start | login-verify | import | logout | email-change-start | email-change-verify) が必要です".to_string(),
        ));
    };
    let tail = &args[1..];
    match sub {
        "status" => {
            let mut verify = false;
            for arg in tail {
                match arg.as_str() {
                    "--verify" => verify = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "auth status で未対応の引数です: {other}"
                        )));
                    }
                }
            }
            Ok(Command::AuthStatus { verify })
        }
        "login-start" => {
            let mut email = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--email" => email = Some(next_val(tail, &mut i, "--email")?),
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "auth login-start で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            Ok(Command::AuthLoginStart {
                email: email.ok_or_else(|| {
                    AppError::Validation("auth login-start には --email が必要です".to_string())
                })?,
                flags,
            })
        }
        "login-verify" => {
            let mut email = None;
            let mut otp = None;
            let mut name = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--email" => email = Some(next_val(tail, &mut i, "--email")?),
                    "--otp" => otp = Some(next_val(tail, &mut i, "--otp")?),
                    "--name" => name = Some(next_val(tail, &mut i, "--name")?),
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "auth login-verify で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            Ok(Command::AuthLoginVerify {
                email: email.ok_or_else(|| {
                    AppError::Validation("auth login-verify には --email が必要です".to_string())
                })?,
                otp: otp.ok_or_else(|| {
                    AppError::Validation("auth login-verify には --otp が必要です".to_string())
                })?,
                name,
                flags,
            })
        }
        "import" => {
            let mut cookie = None;
            let mut from_stdin = false;
            let mut dry_run = false;
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--stdin" => from_stdin = true,
                    "--cookie" => cookie = Some(next_val(tail, &mut i, "--cookie")?),
                    "--dry-run" => dry_run = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "auth import で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            if from_stdin && cookie.is_some() {
                return Err(AppError::Validation(
                    "--stdin と --cookie は同時に指定できません".to_string(),
                ));
            }
            if !from_stdin && cookie.is_none() {
                return Err(AppError::Validation(
                    "auth import には --stdin または --cookie <RAW> が必要です（シェル履歴に残らない --stdin を推奨します）".to_string(),
                ));
            }
            Ok(Command::AuthImport {
                cookie,
                from_stdin,
                dry_run,
            })
        }
        "logout" => Ok(Command::AuthLogout(parse_mutation_only(
            tail,
            "auth logout",
        )?)),
        "email-change-start" => {
            let mut new_email = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--new-email" => new_email = Some(next_val(tail, &mut i, "--new-email")?),
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "auth email-change-start で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            Ok(Command::AuthEmailChangeStart {
                new_email: new_email.ok_or_else(|| {
                    AppError::Validation(
                        "auth email-change-start には --new-email が必要です".to_string(),
                    )
                })?,
                flags,
            })
        }
        "email-change-verify" => {
            let mut new_email = None;
            let mut otp = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--new-email" => new_email = Some(next_val(tail, &mut i, "--new-email")?),
                    "--otp" => otp = Some(next_val(tail, &mut i, "--otp")?),
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "auth email-change-verify で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            Ok(Command::AuthEmailChangeVerify {
                new_email: new_email.ok_or_else(|| {
                    AppError::Validation(
                        "auth email-change-verify には --new-email が必要です".to_string(),
                    )
                })?,
                otp: otp.ok_or_else(|| {
                    AppError::Validation(
                        "auth email-change-verify には --otp が必要です".to_string(),
                    )
                })?,
                flags,
            })
        }
        other => Err(AppError::Validation(format!(
            "auth の不明なサブコマンドです: {other}"
        ))),
    }
}

fn parse_mutation_only(args: &[String], cmd: &str) -> AppResult<MutationFlags> {
    let mut flags = MutationFlags {
        dry_run: false,
        yes: false,
    };
    for arg in args {
        match arg.as_str() {
            "--dry-run" => flags.dry_run = true,
            "--yes" => flags.yes = true,
            other => {
                return Err(AppError::Validation(format!(
                    "{cmd} で未対応の引数です: {other}"
                )));
            }
        }
    }
    Ok(flags)
}

/// Requires exact `yes` confirmation on stdin unless `--dry-run` or `--yes` is set.
pub fn confirm_mutation(flags: &MutationFlags, summary: &str) -> AppResult<()> {
    if flags.dry_run || flags.yes {
        return Ok(());
    }
    let stdin = io::stdin();
    let stderr = io::stderr();
    confirm_mutation_with_io(summary, stdin.lock(), stderr.lock())
}

pub fn confirm_mutation_with_io<R: BufRead, W: Write>(
    summary: &str,
    mut reader: R,
    mut err_out: W,
) -> AppResult<()> {
    let _ = writeln!(err_out, "実行確認: {summary}");
    let _ = write!(err_out, "続行するには `yes` と完全一致で入力してください: ");
    let _ = err_out.flush();

    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .map_err(|e| AppError::Io(format!("確認入力の読み取りに失敗しました: {e}")))?;
    if n == 0 {
        return Err(AppError::ConfirmationDeclined(
            "確認入力が提供されなかったため中止しました（非対話実行時は --yes を指定してください）"
                .to_string(),
        ));
    }
    let answer = line.trim_end_matches(&['\r', '\n'][..]);
    if answer != "yes" {
        return Err(AppError::ConfirmationDeclined(
            "入力が `yes` と一致しなかったため操作を中止しました".to_string(),
        ));
    }
    Ok(())
}

pub fn read_stdin_trimmed() -> AppResult<String> {
    let mut buf = String::new();
    io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| AppError::Io(format!("標準入力の読み取りに失敗しました: {e}")))?;
    Ok(buf.trim().to_string())
}

pub fn help_text() -> String {
    format!(
        r#"mirapoi {ver} - ミラポイ非公式ヘッドレス CLI + MCP サーバー

使い方:
  mirapoi [グローバルオプション] <サブコマンド> [引数]

グローバルオプション:
  --config <PATH>      config.toml のパスを上書き (環境変数: MIRAPOI_CONFIG)
  --state <PATH>       state.json のパスを上書き (環境変数: MIRAPOI_STATE)
  --base-url <URL>     API ベース URL を上書き (環境変数: MIRAPOI_BASE_URL)
  --json               JSON 出力（既定）
  --table              CJK 幅対応・切り詰め無しの表出力

診断・基本:
  version              バージョンを表示
  help                 このヘルプを表示
  doctor               設定・状態・公開到達性・認証境界を診断
  mcp                  MCP over stdio JSON-RPC サーバーを起動

認証管理:
  auth status [--verify]
  auth login-start --email <EMAIL> [--dry-run] [--yes]
  auth login-verify --email <EMAIL> --otp <6桁> [--name <表示名>] [--dry-run] [--yes]
  auth import (--stdin | --cookie <RAW>) [--dry-run]
  auth logout [--dry-run] [--yes]
  auth email-change-start --new-email <EMAIL> [--dry-run] [--yes]
  auth email-change-verify --new-email <EMAIL> --otp <6桁> [--dry-run] [--yes]

読み取り系:
  config
  how-to-play
  me
  questions [--status open|settled] [--category <CAT>] [--cursor <CUR>]
  question <QUESTION_UUID>
  predictions
  history
  bonus status
  missions [--one-time true|false]
  gifts
  redemptions
  redemptions-cap
  redemption-code <REDEMPTION_ID>
  referral status
  notifications [--limit 1..100]
  onboarding status
  offerwall [--provider default|skyflag]

獲得・操作系（すべて --dry-run および yes 完全一致確認 / --yes に対応）:
  bonus claim
  bet place --question-id <UUID> --option <INT> --stake <INT> [--key <UUID>]
  bet update <BET_UUID> --option <INT> --stake <INT> [--key <UUID>]
  bet cancel <BET_UUID>
  claim --position-id <UUID> --receive-as coin|point
  claim-all --receive-as coin|point
  redeem --gift-id <ID> [--key <UUID>]
  referral redeem --code <CODE>
  profile update [--gender male|female|unspecified] [--age 10..99] [--occupation ...] [--interests a,b]
  profile update-name --name <表示名>
  onboarding complete
  phone start --phone <070/080/090...>
  phone check --phone <070/080/090...> --code <6桁>
  notifications-read (--all | --ids <UUID,UUID,...>)
  push-enabled --enabled true|false

終了コード:
  0: 成功
  1: ローカル I/O・設定エラー
  2: 引数・バリデーションエラー・確認中止（未送信）
  3: 認証エラー（未ログイン・401）
  4: API 業務エラー・ルート不一致（400/404/406/409/429/5xx 等）
  5: 未送信エラー（接続確立前の失敗・再試行可）
  6: 結果不明エラー（書き込み送信後の通信断・二重送信防止のため自動再試行なし）
"#,
        ver = env!("CARGO_PKG_VERSION")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn rejects_unknown_flags() {
        assert!(parse_args(&s(&["config", "--bogus"])).is_err());
        assert!(parse_args(&s(&["questions", "--unknown", "1"])).is_err());
        assert!(parse_args(&s(&["mcp", "--table"])).is_err());
        assert!(parse_args(&s(&["config", "--json", "--table"])).is_err());
    }

    #[test]
    fn confirm_requires_exact_yes() {
        let mut err_buf = Vec::new();
        assert!(confirm_mutation_with_io("test", io::Cursor::new("yes\n"), &mut err_buf).is_ok());

        let mut err_buf2 = Vec::new();
        assert!(confirm_mutation_with_io("test", io::Cursor::new("y\n"), &mut err_buf2).is_err());

        let mut err_buf3 = Vec::new();
        assert!(confirm_mutation_with_io("test", io::Cursor::new("YES\n"), &mut err_buf3).is_err());

        let mut err_buf4 = Vec::new();
        assert!(confirm_mutation_with_io("test", io::Cursor::new(""), &mut err_buf4).is_err());
    }
}
