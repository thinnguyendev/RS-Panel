//! Cron job management through the root crontab.

use std::time::Duration;

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(20);
const MARKER: &str = "# RSPanel";

#[derive(Debug, Clone, serde::Serialize)]
pub struct CronJob {
    pub line: String,
    pub schedule: String,
    pub command: String,
    pub comment: String,
    pub managed: bool,
}

fn parse_crontab(text: &str) -> Vec<CronJob> {
    let mut out = Vec::new();
    let mut last_comment = String::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.starts_with('#') {
            last_comment = t.trim_start_matches('#').trim().to_string();
            continue;
        }
        // Lines managed by RSPanel carry a trailing marker: " <cmd> # RSPanel[: note]"
        let (body, managed, marker_comment) = match t.find(MARKER) {
            Some(pos) => {
                let suffix = t[pos + MARKER.len()..].trim().trim_start_matches(':').trim();
                (t[..pos].trim_end(), true, suffix.to_string())
            }
            None => (t, false, String::new()),
        };
        let parts: Vec<&str> = body.splitn(6, char::is_whitespace).filter(|s| !s.is_empty()).collect();
        if parts.len() < 6 {
            continue;
        }
        let schedule = parts[..5].join(" ");
        let comment = if managed { marker_comment } else { last_comment.clone() };
        out.push(CronJob {
            line: t.to_string(),
            schedule,
            command: parts[5].to_string(),
            comment,
            managed,
        });
        last_comment.clear();
    }
    out
}

async fn read_crontab() -> Res<String> {
    let out = crate::model::cmd::run("crontab", &["-l"], T).await?;
    // `crontab -l` exits 1 with "no crontab" on a fresh account.
    if out.success {
        Ok(out.stdout)
    } else if out.stderr.contains("no crontab") {
        Ok(String::new())
    } else {
        Err(AppError::new(StatusCode::BAD_GATEWAY, format!("crontab: {}", out.error_text())))
    }
}

async fn write_crontab(text: &str) -> Res<()> {
    let out = crate::model::cmd::run_input("crontab", &["-"], text, T).await?;
    if out.success {
        Ok(())
    } else {
        Err(AppError::new(StatusCode::BAD_GATEWAY, format!("crontab: {}", out.error_text())))
    }
}

fn validate_field(f: &str, min: u32, max: u32) -> bool {
    if f == "*" || f.starts_with("*/") {
        return f == "*" || f[2..].parse::<u32>().map(|n| n >= 1 && n <= max).unwrap_or(false);
    }
    for part in f.split(',') {
        let (base, step) = part.split_once('/').unwrap_or((part, "1"));
        // Ranges (e.g. 1-5) and lists are allowed.
        for item in base.split('-') {
            match item {
                "*" => {}
                v => match v.parse::<u32>() {
                    Ok(n) if n >= min && n <= max => {}
                    _ => return false,
                },
            }
        }
        if step.parse::<u32>().map(|n| n == 0).unwrap_or(true) {
            return false;
        }
    }
    true
}

fn validate_schedule(schedule: &str) -> Res<Vec<String>> {
    let fields: Vec<String> = schedule.split_whitespace().map(|s| s.to_string()).collect();
    if fields.len() != 5 {
        return Err(AppError::bad("schedule must have 5 fields (minute hour day month weekday)"));
    }
    let ranges: [(u32, u32); 5] = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 7)];
    for (f, (min, max)) in fields.iter().zip(ranges) {
        // Month and weekday names are valid cron syntax.
        if f.chars().any(|c| c.is_ascii_alphabetic()) {
            let allowed = matches!(f.as_str(), "JAN" | "FEB" | "MAR" | "APR" | "MAY" | "JUN" | "JUL" | "AUG" | "SEP" | "OCT" | "NOV" | "DEC" | "SUN" | "MON" | "TUE" | "WED" | "THU" | "FRI" | "SAT" | "MON-FRI" | "SAT,SUN" | "MON,WED,FRI");
            if !allowed {
                return Err(AppError::bad("invalid cron field"));
            }
        } else if !validate_field(f, min, max) {
            return Err(AppError::bad(format!("invalid cron field: {f}")));
        }
    }
    Ok(fields)
}

pub async fn list(state: &State) -> Res<Vec<CronJob>> {
    let _ = state;
    let text = read_crontab().await?;
    Ok(parse_crontab(&text))
}

#[derive(Deserialize)]
pub struct CronReq {
    pub schedule: String,
    pub command: String,
    #[serde(default)]
    pub comment: String,
}

pub async fn add(state: &State, req: CronReq) -> Res<Value> {
    let _ = state;
    validate_schedule(&req.schedule)?;
    if req.command.trim().is_empty() {
        return Err(AppError::bad("command is required"));
    }
    if req.command.contains('\n') || req.command.contains('\r') {
        return Err(AppError::bad("command must be a single line"));
    }
    // Never let the command smuggle in the marker or a second job.
    let command = req.command.trim();
    if command.contains(MARKER) {
        return Err(AppError::bad("command may not contain the RSPanel marker"));
    }
    let comment = req.comment.trim().replace('\n', " ");
    let marker = if comment.is_empty() {
        MARKER.to_string()
    } else {
        format!("{MARKER}: {comment}")
    };
    let mut text = read_crontab().await?;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let schedule = req.schedule.split_whitespace().collect::<Vec<_>>().join(" ");
    text.push_str(&format!("{schedule} {command} {marker}\n"));
    write_crontab(&text).await?;
    Ok(json!({ "ok": true }))
}

pub async fn delete(state: &State, line: &str) -> Res<Value> {
    let _ = state;
    let text = read_crontab().await?;
    let target = line.trim();
    let kept: Vec<&str> = text.lines().filter(|l| l.trim() != target).collect();
    if kept.len() == text.lines().count() {
        return Err(AppError::new(StatusCode::NOT_FOUND, "cron job not found"));
    }
    let mut new = kept.join("\n");
    if !new.is_empty() {
        new.push('\n');
    }
    write_crontab(&new).await?;
    Ok(json!({ "ok": true }))
}

/// Canonical schedules offered by the UI.
pub fn presets() -> Vec<Value> {
    vec![
        json!({ "label": "Every minute", "schedule": "* * * * *" }),
        json!({ "label": "Every 5 minutes", "schedule": "*/5 * * * *" }),
        json!({ "label": "Every hour", "schedule": "0 * * * *" }),
        json!({ "label": "Daily at 02:00", "schedule": "0 2 * * *" }),
        json!({ "label": "Daily at 03:30", "schedule": "30 3 * * *" }),
        json!({ "label": "Weekly (Sunday 03:00)", "schedule": "0 3 * * 0" }),
        json!({ "label": "Monthly (1st, 04:00)", "schedule": "0 4 1 * *" }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_validate() {
        let jobs = parse_crontab("# backup\n0 2 * * * /usr/bin/backup # RSPanel: backup\n5 4 * * * /bin/true\n");
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].command, "/usr/bin/backup");
        assert_eq!(jobs[0].comment, "backup");
        assert!(jobs[0].managed);
        assert!(!jobs[1].managed);
        assert_eq!(jobs[1].comment, "");
        assert!(validate_schedule("0 2 * * *").is_ok());
        assert!(validate_schedule("99 * * * *").is_err());
        assert!(validate_schedule("* * *").is_err());
        assert!(validate_schedule("*/5 * * * *").is_ok());
    }
}
