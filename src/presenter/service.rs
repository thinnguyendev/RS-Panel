//! Service control use-cases for the panel and the hosting stack. The CLI
//! drives systemd directly; the HTTP API goes through `model::services`
//! (which keeps an allow-list). This module centralises the CLI behaviour.

use crate::model::cmd;
use crate::model::err::{AppError, Res};

pub async fn unit_active() -> bool {
    cmd::run("systemctl", &["is-active", "--quiet", "rspanel"], cmd::T)
        .await
        .map(|o| o.success)
        .unwrap_or(false)
}

/// Start/stop/restart the panel unit.
pub async fn panel_action(verb: &str) -> Res<()> {
    if !matches!(verb, "start" | "stop" | "restart") {
        return Err(AppError::bad("unsupported action"));
    }
    let out = cmd::run("systemctl", &[verb, "rspanel"], cmd::T).await?;
    if !out.success {
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!("systemctl {verb} rspanel: {}", out.error_text()),
        ));
    }
    Ok(())
}

/// Recent journal entries for the panel unit.
pub async fn panel_logs(lines: u32) -> Res<String> {
    let n = format!("-n{lines}");
    let out = cmd::run("journalctl", &["-u", "rspanel", &n, "--no-pager"], cmd::T).await?;
    Ok(format!("{}{}", out.stdout, out.stderr))
}
