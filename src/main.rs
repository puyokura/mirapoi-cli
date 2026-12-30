mod cli;
mod client;
mod config;
mod doctor;
mod http;
mod mcp;
mod proxy;
mod table;
mod wire;

use cli::{confirm_mutation, help_text, parse_args, read_stdin_trimmed, Command, OutputMode};
use client::MirapoiClient;
use config::resolve_runtime_config;
use doctor::run_doctor;
use serde_json::{json, Value};
use std::process;
use table::format_value_as_table;
use wire::{AppResult, EXIT_OK};

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    match run(&raw_args) {
        Ok(()) => process::exit(EXIT_OK),
        Err(err) => {
            let code = err.exit_code();
            let payload = err.to_error_json();
            if let Ok(text) = serde_json::to_string_pretty(&payload) {
                eprintln!("{text}");
            } else {
                eprintln!("{err}");
            }
            process::exit(code);
        }
    }
}

fn run(raw_args: &[String]) -> AppResult<()> {
    let parsed = parse_args(raw_args)?;
    let output_mode = parsed.global.output;

    match parsed.command {
        Command::Version => {
            let val = json!({
                "name": "mirapoi",
                "version": env!("CARGO_PKG_VERSION"),
            });
            print_output(output_mode, "version", &val);
            return Ok(());
        }
        Command::Help => {
            print!("{}", help_text());
            return Ok(());
        }
        _ => {}
    }

    let rt_cfg = resolve_runtime_config(
        parsed.global.config_path.as_deref(),
        parsed.global.state_path.as_deref(),
        parsed.global.base_url.as_deref(),
    )?;
    let client = MirapoiClient::new(rt_cfg);

    let (view, value) = match parsed.command {
        Command::Mcp => {
            mcp::run_mcp_stdio(client)?;
            return Ok(());
        }
        Command::Doctor => ("doctor", run_doctor(&client)?),
        Command::Config => ("config", client.get_config()?),
        Command::HowToPlay => ("how-to-play", client.get_how_to_play()?),
        Command::Me => ("me", client.get_me()?),
        Command::Questions {
            tab,
            subcategory,
            sort,
            cursor,
            limit,
        } => (
            "questions",
            client.get_questions(
                tab.as_deref(),
                subcategory.as_deref(),
                sort.as_deref(),
                cursor.as_deref(),
                limit,
            )?,
        ),
        Command::Question { id } => ("question", client.get_question(&id)?),
        Command::QuestionHistory { id, range } => (
            "question-history",
            client.get_question_history(&id, range.as_deref())?,
        ),
        Command::HomeTabs => ("home-tabs", client.get_home_tabs()?),
        Command::OpenSubcategories => ("open-subcategories", client.get_open_subcategories()?),
        Command::FeaturedQuestions => ("featured-questions", client.get_featured_questions()?),
        Command::Predictions => ("predictions", client.get_predictions()?),
        Command::History => ("history", client.get_ledger_history()?),
        Command::BonusStatus => ("bonus", client.get_daily_bonus_status()?),
        Command::BonusClaim(flags) => {
            confirm_mutation(
                &flags,
                "デイリーログインボーナス受取 (POST /api/bonus/daily)",
            )?;
            ("bonus-claim", client.claim_daily_bonus(flags.dry_run)?)
        }
        Command::Missions { one_time } => ("missions", client.get_daily_missions(one_time)?),
        Command::Gifts => ("gifts", client.get_gifts()?),
        Command::Exchanges => ("exchanges", client.get_exchanges()?),
        Command::ExchangesLimits => ("exchanges-limits", client.get_exchanges_limits()?),
        Command::ExchangeCode { id } => ("exchange-code", client.get_exchange_gift_code(&id)?),
        Command::ReferralStatus => ("referral", client.get_referral()?),
        Command::ReferralRedeem { code, flags } => {
            confirm_mutation(
                &flags,
                &format!("紹介コード適用 (POST /api/referral/apply, code={code})"),
            )?;
            (
                "referral-redeem",
                client.redeem_referral(&code, flags.dry_run)?,
            )
        }
        Command::Notifications { limit, before } => (
            "notifications",
            client.get_notifications(limit, before.as_deref())?,
        ),
        Command::NotificationsRead { id, ids, flags } => {
            confirm_mutation(&flags, "通知既読化 (POST /api/notifications/read)")?;
            (
                "notifications-read",
                client.mark_notifications_read(id.as_deref(), ids, flags.dry_run)?,
            )
        }
        Command::Offerwall { provider } => ("offerwall", client.get_offerwall_link(&provider)?),
        Command::Hakone => ("hakone", client.get_hakone()?),
        Command::BetPlace {
            question_id,
            outcome_index,
            amount,
            key,
            flags,
        } => {
            confirm_mutation(
                &flags,
                &format!(
                    "予想送信 (POST /api/predictions, questionId={question_id}, outcomeIndex={outcome_index}, amount={amount})"
                ),
            )?;
            (
                "bet-place",
                client.place_prediction(
                    &question_id,
                    outcome_index,
                    amount,
                    key.as_deref(),
                    flags.dry_run,
                )?,
            )
        }
        Command::BetIncrease {
            prediction_id,
            amount,
            key,
            flags,
        } => {
            confirm_mutation(
                &flags,
                &format!(
                    "予想増額 (POST /api/predictions/{prediction_id}/increase, amount={amount})"
                ),
            )?;
            (
                "bet-increase",
                client.increase_prediction(
                    &prediction_id,
                    amount,
                    key.as_deref(),
                    flags.dry_run,
                )?,
            )
        }
        Command::BetCancel {
            prediction_id,
            flags,
        } => {
            confirm_mutation(
                &flags,
                &format!("予想取消 (DELETE /api/predictions/{prediction_id})"),
            )?;
            (
                "bet-cancel",
                client.cancel_prediction(&prediction_id, flags.dry_run)?,
            )
        }
        Command::Claim {
            prediction_id,
            receive_as,
            flags,
        } => {
            confirm_mutation(
                &flags,
                &format!(
                    "配当受取 (POST /api/claims, predictionId={prediction_id}, receiveAs={receive_as})"
                ),
            )?;
            (
                "claim",
                client.claim(&prediction_id, &receive_as, flags.dry_run)?,
            )
        }
        Command::ClaimAll { receive_as, flags } => {
            confirm_mutation(
                &flags,
                &format!("未受取配当一括受取 (POST /api/claims/all, receiveAs={receive_as})"),
            )?;
            ("claim-all", client.claim_all(&receive_as, flags.dry_run)?)
        }
        Command::Redeem {
            gift_id,
            key,
            flags,
        } => {
            confirm_mutation(
                &flags,
                &format!("ギフト交換・コイン消費 (POST /api/exchanges, giftItemId={gift_id})"),
            )?;
            (
                "redeem",
                client.redeem_gift(&gift_id, key.as_deref(), flags.dry_run)?,
            )
        }
        Command::ProfileUpdateName { name, flags } => {
            confirm_mutation(
                &flags,
                &format!("表示名更新 (POST /api/auth/update-user, name={name})"),
            )?;
            (
                "profile-update-name",
                client.update_display_name(&name, flags.dry_run)?,
            )
        }
        Command::PhoneStart { phone, flags } => {
            confirm_mutation(&flags, "SMS 認証コード送信 (POST /api/me/phone/start)")?;
            ("phone-start", client.phone_start(&phone, flags.dry_run)?)
        }
        Command::PhoneCheck { phone, code, flags } => {
            confirm_mutation(&flags, "SMS 認証コード検証 (POST /api/me/phone/check)")?;
            (
                "phone-check",
                client.phone_check(&phone, &code, flags.dry_run)?,
            )
        }
        Command::PushEnabled {
            channel,
            enabled,
            flags,
        } => {
            confirm_mutation(
                &flags,
                &format!(
                    "プッシュ通知設定変更 (PATCH /api/push-tokens, channel={channel}, enabled={enabled})"
                ),
            )?;
            (
                "push-enabled",
                client.set_push_enabled(enabled, &channel, flags.dry_run)?,
            )
        }
        Command::AuthStatus { verify } => ("auth-status", client.auth_status(verify)?),
        Command::AuthImport {
            cookie,
            from_stdin,
            dry_run,
        } => {
            let raw = if from_stdin {
                read_stdin_trimmed()?
            } else {
                cookie.unwrap_or_default()
            };
            ("auth-import", client.auth_import_cookie(&raw, dry_run)?)
        }
        Command::AuthLogout(flags) => {
            confirm_mutation(
                &flags,
                "サインアウトおよびローカル状態削除 (POST /api/auth/sign-out)",
            )?;
            ("auth-logout", client.auth_logout(flags.dry_run)?)
        }
        Command::Version | Command::Help => unreachable!(),
    };

    print_output(output_mode, view, &value);
    Ok(())
}

fn print_output(mode: OutputMode, view: &str, value: &Value) {
    match mode {
        OutputMode::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".to_string())
            );
        }
        OutputMode::Table => {
            print!("{}", format_value_as_table(view, value));
        }
    }
}
