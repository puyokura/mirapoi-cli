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
            status,
            category,
            cursor,
        } => (
            "questions",
            client.get_questions(&status, category.as_deref(), cursor.as_deref())?,
        ),
        Command::Question { id } => ("question", client.get_question(&id)?),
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
        Command::Redemptions => ("redemptions", client.get_redemptions()?),
        Command::RedemptionsCap => ("redemptions-cap", client.get_redemptions_monthly_cap()?),
        Command::RedemptionCode { id } => {
            ("redemption-code", client.get_redemption_gift_code(&id)?)
        }
        Command::ReferralStatus => ("referral", client.get_referral()?),
        Command::ReferralRedeem { code, flags } => {
            confirm_mutation(
                &flags,
                &format!("紹介コード適用 (POST /api/referral/redeem, code={code})"),
            )?;
            (
                "referral-redeem",
                client.redeem_referral(&code, flags.dry_run)?,
            )
        }
        Command::Notifications { limit } => ("notifications", client.get_notifications(limit)?),
        Command::NotificationsRead { all, ids, flags } => {
            confirm_mutation(&flags, "通知既読化 (POST /api/notifications/read)")?;
            (
                "notifications-read",
                client.mark_notifications_read(all, ids, flags.dry_run)?,
            )
        }
        Command::OnboardingStatus => ("onboarding", client.get_onboarding_first_bet()?),
        Command::OnboardingComplete(flags) => {
            confirm_mutation(
                &flags,
                "オンボーディング完了 (POST /api/me/onboarding/complete)",
            )?;
            (
                "onboarding-complete",
                client.complete_onboarding(flags.dry_run)?,
            )
        }
        Command::Offerwall { provider } => ("offerwall", client.get_offerwall_link(&provider)?),
        Command::BetPlace {
            question_id,
            option_index,
            stake,
            key,
            flags,
        } => {
            confirm_mutation(
                &flags,
                &format!(
                    "予想ベット送信 (POST /api/bets, questionId={question_id}, optionIndex={option_index}, stake={stake})"
                ),
            )?;
            (
                "bet-place",
                client.place_bet(
                    &question_id,
                    option_index,
                    stake,
                    key.as_deref(),
                    flags.dry_run,
                )?,
            )
        }
        Command::BetUpdate {
            bet_id,
            option_index,
            stake,
            key,
            flags,
        } => {
            confirm_mutation(
                &flags,
                &format!(
                    "予想ベット変更 (PATCH /api/bets/{bet_id}, optionIndex={option_index}, stake={stake})"
                ),
            )?;
            (
                "bet-update",
                client.update_bet(&bet_id, option_index, stake, key.as_deref(), flags.dry_run)?,
            )
        }
        Command::BetCancel { bet_id, flags } => {
            confirm_mutation(
                &flags,
                &format!("予想ベット取消 (DELETE /api/bets/{bet_id})"),
            )?;
            ("bet-cancel", client.cancel_bet(&bet_id, flags.dry_run)?)
        }
        Command::Claim {
            position_id,
            receive_as,
            flags,
        } => {
            confirm_mutation(
                &flags,
                &format!(
                    "配当受取 (POST /api/claims, positionId={position_id}, receiveAs={receive_as})"
                ),
            )?;
            (
                "claim",
                client.claim(&position_id, &receive_as, flags.dry_run)?,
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
                &format!("ギフト交換・ポイント消費 (POST /api/redemptions, giftItemId={gift_id})"),
            )?;
            (
                "redeem",
                client.redeem_gift(&gift_id, key.as_deref(), flags.dry_run)?,
            )
        }
        Command::ProfileUpdate { req, flags } => {
            confirm_mutation(&flags, "プロフィール更新 (PATCH /api/me/profile)")?;
            ("profile-update", client.update_profile(req, flags.dry_run)?)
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
        Command::PushEnabled { enabled, flags } => {
            confirm_mutation(
                &flags,
                &format!("プッシュ通知設定変更 (PATCH /api/push-tokens, enabled={enabled})"),
            )?;
            (
                "push-enabled",
                client.set_push_enabled(enabled, flags.dry_run)?,
            )
        }
        Command::AuthStatus { verify } => ("auth-status", client.auth_status(verify)?),
        Command::AuthLoginStart { email, flags } => {
            confirm_mutation(
                &flags,
                &format!("メール OTP 送信 (POST /api/auth/email-otp/send-verification-otp, email={email})"),
            )?;
            (
                "auth-login-start",
                client.auth_login_start(&email, flags.dry_run)?,
            )
        }
        Command::AuthLoginVerify {
            email,
            otp,
            name,
            flags,
        } => {
            confirm_mutation(
                &flags,
                &format!("メール OTP ログイン検証・状態保存 (POST /api/auth/sign-in/email-otp, email={email})"),
            )?;
            (
                "auth-login-verify",
                client.auth_login_verify(&email, &otp, name.as_deref(), flags.dry_run)?,
            )
        }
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
        Command::AuthEmailChangeStart { new_email, flags } => {
            confirm_mutation(
                &flags,
                &format!("メールアドレス変更 OTP 送信 (newEmail={new_email})"),
            )?;
            (
                "auth-email-change-start",
                client.auth_email_change_start(&new_email, flags.dry_run)?,
            )
        }
        Command::AuthEmailChangeVerify {
            new_email,
            otp,
            flags,
        } => {
            confirm_mutation(
                &flags,
                &format!("メールアドレス変更確定 (newEmail={new_email})"),
            )?;
            (
                "auth-email-change-verify",
                client.auth_email_change_verify(&new_email, &otp, flags.dry_run)?,
            )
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
