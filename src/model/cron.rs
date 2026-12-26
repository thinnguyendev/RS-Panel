//! Cron job management through the root crontab.

use std::time::Duration;

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(20);
const MARKER: &str = "# RSPanel";
/// Prefix of a job switched off from the panel; cron sees a comment.
const OFF: &str = "#RSPanel-off# ";
const MACROS: &[&str] = &["@reboot", "@hourly", "@daily", "@midnight", "@weekly", "@monthly", "@yearly", "@annually"];

#[derive(Debug, Clone, serde::Serialize)]
pub struct CronJob {
    pub line: String,
    pub schedule: String,
    pub command: String,
    pub comment: String,
    pub managed: bool,
    pub enabled: bool,
}

/// Split "schedule command", accepting any run of whitespace between fields.
/// Environment assignments (`PATH=...`) are not jobs.
fn split_job(body: &str) -> Option<(String, String)> {
    let n = if body.starts_with('@') { 1 } else { 5 };
    let mut rest = body;
    let mut fields = Vec::new();
    for _ in 0..n {
        let (f, r) = rest.split_once(char::is_whitespace)?;
        fields.push(f);
        rest = r.trim_start();
    }
    if rest.is_empty() || fields[0].contains('=') {
        return None;
    }
    Some((fields.join(" "), rest.to_string()))
}

fn parse_crontab(text: &str) -> Vec<CronJob> {
    let mut out = Vec::new();
    let mut last_comment = String::new();
    for line in text.lines() {
        let raw = line.trim();
        if raw.is_empty() {
            continue;
        }
        let (t, enabled) = match raw.strip_prefix(OFF) {
            Some(rest) => (rest.trim(), false),
            None => (raw, true),
        };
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
        let Some((schedule, command)) = split_job(body) else {
            continue;
        };
        let comment = if managed { marker_comment } else { last_comment.clone() };
        out.push(CronJob {
            line: raw.to_string(),
            schedule,
            command,
            comment,
            managed,
            enabled,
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
    if f == "*" || (f.starts_with("*/") && !f.contains(',')) {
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
    if MACROS.contains(&schedule.trim()) {
        return Ok(vec![schedule.trim().to_string()]);
    }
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

/// Validate a request and render it as one crontab line.
fn render(req: &CronReq) -> Res<String> {
    validate_schedule(&req.schedule)?;
    let command = req.command.trim();
    if command.is_empty() {
        return Err(AppError::bad("command is required"));
    }
    if command.contains(['\n', '\r']) {
        return Err(AppError::bad("command must be a single line"));
    }
    // Never let the command smuggle in the marker or a second job.
    if command.contains(MARKER) {
        return Err(AppError::bad("command may not contain the RSPanel marker"));
    }
    let comment = req.comment.trim().replace(['\n', '\r'], " ");
    let marker = if comment.is_empty() { MARKER.to_string() } else { format!("{MARKER}: {comment}") };
    let schedule = req.schedule.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok(format!("{schedule} {command} {marker}"))
}

pub async fn add(state: &State, req: CronReq) -> Res<Value> {
    let _ = state;
    let line = render(&req)?;
    let mut text = read_crontab().await?;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&line);
    text.push('\n');
    write_crontab(&text).await?;
    Ok(json!({ "ok": true }))
}

/// Replace the first line equal to `old`, leaving everything else untouched.
fn replace_line(text: &str, old: &str, new: &str) -> Res<String> {
    let mut done = false;
    let mut out = String::with_capacity(text.len() + new.len());
    for l in text.lines() {
        if !done && l.trim() == old.trim() {
            done = true;
            out.push_str(new);
        } else {
            out.push_str(l);
        }
        out.push('\n');
    }
    if done {
        Ok(out)
    } else {
        Err(AppError::new(StatusCode::NOT_FOUND, "cron job not found; reload the list"))
    }
}

async fn find(line: &str) -> Res<(String, CronJob)> {
    let text = read_crontab().await?;
    let job = parse_crontab(&text)
        .into_iter()
        .find(|j| j.line == line.trim())
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "cron job not found; reload the list"))?;
    Ok((text, job))
}

pub async fn update(line: &str, req: CronReq) -> Res<()> {
    let (text, job) = find(line).await?;
    let new = render(&req)?;
    let new = if job.enabled { new } else { format!("{OFF}{new}") };
    write_crontab(&replace_line(&text, line, &new)?).await
}

pub async fn set_enabled(line: &str, enabled: bool) -> Res<()> {
    let (text, job) = find(line).await?;
    if job.enabled == enabled {
        return Ok(());
    }
    let new = if enabled {
        job.line.trim_start_matches(OFF).to_string()
    } else {
        format!("{OFF}{}", job.line)
    };
    write_crontab(&replace_line(&text, line, &new)?).await
}

/// Run a job's command once, now, as a background job.
pub async fn run_now(state: &State, user: &str, line: &str) -> Res<crate::model::jobs::Job> {
    let (_, job) = find(line).await?;
    // In a crontab "\%" is a literal percent sign.
    let command = job.command.replace("\\%", "%");
    let label: String = if job.comment.is_empty() { command.clone() } else { job.comment.clone() };
    let title = format!("Cron: {}", label.chars().take(80).collect::<String>());
    crate::model::jobs::start(state, "cron", &title, user, &command).await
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
        assert!(validate_schedule("@daily").is_ok());
        assert!(validate_schedule("@nope").is_err());
    }

    #[test]
    fn disabled_macros_and_env() {
        let jobs = parse_crontab("PATH=/bin:/usr/bin a b c d e\n@daily /bin/x\n#RSPanel-off# 0  2 * * *   /bin/y # RSPanel: note\n");
        assert_eq!(jobs.len(), 2);
        assert_eq!((jobs[0].schedule.as_str(), jobs[0].command.as_str()), ("@daily", "/bin/x"));
        assert!(!jobs[1].enabled && jobs[1].managed);
        assert_eq!((jobs[1].schedule.as_str(), jobs[1].command.as_str()), ("0 2 * * *", "/bin/y"));
    }

    #[test]
    fn replaces_only_the_first_match() {
        assert_eq!(replace_line("# c\na\na\n", "a", "b").unwrap(), "# c\nb\na\n");
        assert!(replace_line("a\n", "x", "b").is_err());
    }
}
