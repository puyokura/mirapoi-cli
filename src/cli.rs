use crate::wire::{AppError, AppResult};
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
        tab: Option<String>,
        subcategory: Option<String>,
        sort: Option<String>,
        cursor: Option<String>,
        limit: Option<u32>,
    },
    Question {
        id: String,
    },
    QuestionHistory {
        id: String,
        range: Option<String>,
    },
    HomeTabs,
    OpenSubcategories,
    FeaturedQuestions,
    Predictions,
    History,
    BonusStatus,
    BonusClaim(MutationFlags),
    Missions {
        one_time: bool,
    },
    Gifts,
    Exchanges,
    ExchangesLimits,
    ExchangeCode {
        id: String,
    },
    ReferralStatus,
    ReferralRedeem {
        code: String,
        flags: MutationFlags,
    },
    Notifications {
        limit: Option<u32>,
        before: Option<String>,
    },
    NotificationsRead {
        id: Option<String>,
        ids: Option<Vec<String>>,
        flags: MutationFlags,
    },
    Offerwall {
        provider: String,
    },
    Hakone,
    BetPlace {
        question_id: String,
        outcome_index: u32,
        amount: u64,
        key: Option<String>,
        flags: MutationFlags,
    },
    BetIncrease {
        prediction_id: String,
        amount: u64,
        key: Option<String>,
        flags: MutationFlags,
    },
    BetCancel {
        prediction_id: String,
        flags: MutationFlags,
    },
    Claim {
        prediction_id: String,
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
        channel: String,
        enabled: bool,
        flags: MutationFlags,
    },
    AuthStatus {
        verify: bool,
    },
    AuthImport {
        cookie: Option<String>,
        from_stdin: bool,
        dry_run: bool,
    },
    AuthLogout(MutationFlags),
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
        "question-history" => parse_question_history(tail)?,
        "home-tabs" => {
            expect_no_args(tail, "home-tabs")?;
            Command::HomeTabs
        }
        "open-subcategories" => {
            expect_no_args(tail, "open-subcategories")?;
            Command::OpenSubcategories
        }
        "featured-questions" => {
            expect_no_args(tail, "featured-questions")?;
            Command::FeaturedQuestions
        }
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
        "exchanges" | "redemptions" => {
            expect_no_args(tail, head)?;
            Command::Exchanges
        }
        "exchanges-limits" | "redemptions-cap" | "exchanges-cap" => {
            expect_no_args(tail, head)?;
            Command::ExchangesLimits
        }
        "exchange-code" | "redemption-code" => parse_single_positional(tail, head, "exchange_id")
            .map(|id| Command::ExchangeCode { id })?,
        "referral" => parse_referral(tail)?,
        "notifications" => parse_notifications(tail)?,
        "notifications-read" => parse_notifications_read(tail)?,
        "offerwall" => parse_offerwall(tail)?,
        "hakone" => {
            expect_no_args(tail, "hakone")?;
            Command::Hakone
        }
        "onboarding" => {
            return Err(AppError::Validation(
                "onboarding は現行アプリ (1.0.20) で廃止されました".to_string(),
            ));
        }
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
    let mut tab = None;
    let mut subcategory = None;
    let mut sort = None;
    let mut cursor = None;
    let mut limit = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tab" => tab = Some(next_val(args, &mut i, "--tab")?),
            "--subcategory" => subcategory = Some(next_val(args, &mut i, "--subcategory")?),
            "--sort" => sort = Some(next_val(args, &mut i, "--sort")?),
            "--cursor" => cursor = Some(next_val(args, &mut i, "--cursor")?),
            "--limit" => {
                let raw = next_val(args, &mut i, "--limit")?;
                limit = Some(raw.parse::<u32>().map_err(|_| {
                    AppError::Validation(format!("--limit は整数で指定してください: {raw}"))
                })?);
            }
            other => {
                return Err(AppError::Validation(format!(
                    "questions で未対応の引数です: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(Command::Questions {
        tab,
        subcategory,
        sort,
        cursor,
        limit,
    })
}

fn parse_question_history(args: &[String]) -> AppResult<Command> {
    let mut id = None;
    let mut range = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--range" => range = Some(next_val(args, &mut i, "--range")?),
            other if other.starts_with('-') => {
                return Err(AppError::Validation(format!(
                    "question-history で未対応の引数です: {other}"
                )));
            }
            other => {
                if id.is_some() {
                    return Err(AppError::Validation(format!(
                        "question-history に余剰な引数が指定されました: {other}"
                    )));
                }
                id = Some(other.to_string());
            }
        }
        i += 1;
    }
    Ok(Command::QuestionHistory {
        id: id.ok_or_else(|| {
            AppError::Validation("question-history には <QUESTION_UUID> が必要です".to_string())
        })?,
        range,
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
        "redeem" | "apply" => {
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
                            "referral {sub} で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            let code = code.ok_or_else(|| {
                AppError::Validation(format!("referral {sub} には --code <CODE> が必要です"))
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
    let mut before = None;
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
            "--before" => before = Some(next_val(args, &mut i, "--before")?),
            other => {
                return Err(AppError::Validation(format!(
                    "notifications で未対応の引数です: {other}"
                )));
            }
        }
        i += 1;
    }
    Ok(Command::Notifications { limit, before })
}

fn parse_notifications_read(args: &[String]) -> AppResult<Command> {
    let mut id = None;
    let mut ids: Option<Vec<String>> = None;
    let mut flags = MutationFlags {
        dry_run: false,
        yes: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--id" => id = Some(next_val(args, &mut i, "--id")?),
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
    if id.is_some() && ids.is_some() {
        return Err(AppError::Validation(
            "--id と --ids は同時に指定できません".to_string(),
        ));
    }
    if id.is_none() && ids.is_none() {
        return Err(AppError::Validation(
            "notifications-read には --id または --ids のいずれかが必要です".to_string(),
        ));
    }
    Ok(Command::NotificationsRead { id, ids, flags })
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
            "bet にはサブコマンド (place | increase | cancel) が必要です".to_string(),
        ));
    };
    let tail = &args[1..];
    match sub {
        "place" => {
            let mut question_id = None;
            let mut outcome_index = None;
            let mut amount = None;
            let mut key = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--question-id" => question_id = Some(next_val(tail, &mut i, "--question-id")?),
                    "--outcome" | "--option" => {
                        let raw = next_val(tail, &mut i, "--outcome")?;
                        outcome_index = Some(raw.parse::<u32>().map_err(|_| {
                            AppError::Validation(format!(
                                "--outcome は非負整数で指定してください: {raw}"
                            ))
                        })?);
                    }
                    "--amount" | "--stake" => {
                        let raw = next_val(tail, &mut i, "--amount")?;
                        amount = Some(raw.parse::<u64>().map_err(|_| {
                            AppError::Validation(format!(
                                "--amount は正の整数で指定してください: {raw}"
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
                outcome_index: outcome_index.ok_or_else(|| {
                    AppError::Validation("bet place には --outcome が必要です".to_string())
                })?,
                amount: amount.ok_or_else(|| {
                    AppError::Validation("bet place には --amount が必要です".to_string())
                })?,
                key,
                flags,
            })
        }
        "increase" => {
            if tail.is_empty() || tail[0].starts_with('-') {
                return Err(AppError::Validation(
                    "bet increase には先頭引数 <PREDICTION_ID> が必要です".to_string(),
                ));
            }
            let prediction_id = tail[0].clone();
            let mut amount = None;
            let mut key = None;
            let mut flags = MutationFlags {
                dry_run: false,
                yes: false,
            };
            let mut i = 1;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--amount" | "--stake" => {
                        let raw = next_val(tail, &mut i, "--amount")?;
                        amount = Some(raw.parse::<u64>().map_err(|_| {
                            AppError::Validation(format!(
                                "--amount は正の整数で指定してください: {raw}"
                            ))
                        })?);
                    }
                    "--key" => key = Some(next_val(tail, &mut i, "--key")?),
                    "--dry-run" => flags.dry_run = true,
                    "--yes" => flags.yes = true,
                    other => {
                        return Err(AppError::Validation(format!(
                            "bet increase で未対応の引数です: {other}"
                        )));
                    }
                }
                i += 1;
            }
            Ok(Command::BetIncrease {
                prediction_id,
                amount: amount.ok_or_else(|| {
                    AppError::Validation("bet increase には --amount が必要です".to_string())
                })?,
                key,
                flags,
            })
        }
        "update" => Err(AppError::Validation(
            "bet update は現行 API で廃止されました。`bet increase <PREDICTION_ID> --amount <INT>` を使用してください".to_string(),
        )),
        "cancel" => {
            if tail.is_empty() || tail[0].starts_with('-') {
                return Err(AppError::Validation(
                    "bet cancel には先頭引数 <PREDICTION_ID> が必要です".to_string(),
                ));
            }
            let prediction_id = tail[0].clone();
            let flags = parse_mutation_only(&tail[1..], "bet cancel")?;
            Ok(Command::BetCancel {
                prediction_id,
                flags,
            })
        }
        other => Err(AppError::Validation(format!(
            "bet の不明なサブコマンドです: {other}"
        ))),
    }
}

fn parse_claim(args: &[String]) -> AppResult<Command> {
    let mut prediction_id = None;
    let mut receive_as = None;
    let mut flags = MutationFlags {
        dry_run: false,
        yes: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--prediction-id" | "--position-id" => {
                prediction_id = Some(next_val(args, &mut i, "--prediction-id")?)
            }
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
        prediction_id: prediction_id.ok_or_else(|| {
            AppError::Validation("claim には --prediction-id が必要です".to_string())
        })?,
        receive_as: receive_as.ok_or_else(|| {
            AppError::Validation("claim には --receive-as (coins|points) が必要です".to_string())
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
            AppError::Validation(
                "claim-all には --receive-as (coins|points) が必要です".to_string(),
            )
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
            "profile にはサブコマンド (update-name) が必要です".to_string(),
        ));
    };
    let tail = &args[1..];
    match sub {
        "update" => Err(AppError::Validation(
            "profile update は現行アプリ (1.0.20) で廃止されました。表示名は `profile update-name` を使用してください".to_string(),
        )),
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
    let mut channel = None;
    let mut enabled = None;
    let mut flags = MutationFlags {
        dry_run: false,
        yes: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--channel" => channel = Some(next_val(args, &mut i, "--channel")?),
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
        channel: channel.ok_or_else(|| {
            AppError::Validation(
                "push-enabled には --channel results|offers が必要です".to_string(),
            )
        })?,
        enabled: enabled.ok_or_else(|| {
            AppError::Validation("push-enabled には --enabled true|false が必要です".to_string())
        })?,
        flags,
    })
}

fn parse_auth(args: &[String]) -> AppResult<Command> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(AppError::Validation(
            "auth にはサブコマンド (status | import | logout) が必要です".to_string(),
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
        "login-start" | "login-verify" | "email-change-start" | "email-change-verify" => {
            Err(AppError::Validation(format!(
                "auth {sub} は現行アプリ (1.0.20) で廃止されました。Google/Apple ログイン後のセッション Cookie を `auth import --stdin` で取り込んでください"
            )))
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
  API 版数             config.toml の api_version または MIRAPOI_API_VERSION（既定: 6）
  --json               JSON 出力（既定）
  --table              CJK 幅対応・切り詰め無しの表出力

診断・基本:
  version              バージョンを表示
  help                 このヘルプを表示
  doctor               設定・状態・公開到達性・認証境界を診断
  mcp                  MCP over stdio JSON-RPC サーバーを起動

認証管理:
  auth status [--verify]
  auth import (--stdin | --cookie <RAW>) [--dry-run]
  auth logout [--dry-run] [--yes]

読み取り系:
  config
  how-to-play
  me
  questions [--tab recommended|new|trending|<CATEGORY>] [--subcategory <SUB>]
            [--sort recommended|volume|published|closes|contested]
            [--cursor <CUR>] [--limit 1..100]
  question <QUESTION_UUID>
  question-history <QUESTION_UUID> [--range 1h|6h|1d|1w|all]
  home-tabs
  open-subcategories
  featured-questions
  predictions
  history
  bonus status
  missions [--one-time true|false]
  gifts
  exchanges
  exchanges-limits
  exchange-code <EXCHANGE_ID>
  referral status
  notifications [--limit 1..100] [--before <UUID>]
  offerwall [--provider default|skyflag]
  hakone

獲得・操作系（すべて --dry-run および yes 完全一致確認 / --yes に対応）:
  bonus claim
  bet place --question-id <UUID> --outcome <INT> --amount <INT> [--key <UUID>]
  bet increase <PREDICTION_UUID> --amount <INT> [--key <UUID>]
  bet cancel <PREDICTION_UUID>
  claim --prediction-id <UUID> --receive-as coins|points
  claim-all --receive-as coins|points
  redeem --gift-id <ID> [--key <UUID>]
  referral redeem --code <CODE>
  profile update-name --name <表示名>
  phone start --phone <070/080/090...>
  phone check --phone <070/080/090...> --code <6桁>
  notifications-read (--id <UUID> | --ids <UUID,UUID,...>)
  push-enabled --channel results|offers --enabled true|false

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
