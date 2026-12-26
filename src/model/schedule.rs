//! Scheduled backups of websites, databases and the panel itself, with
//! retention and an optional off-site copy through rclone.

use std::time::Duration;

use chrono::{Datelike, Local, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::cmd;
use crate::model::config::State;
use crate::model::err::{AppError, Res};

const KEY: &str = "backup.plans";
const LONG: Duration = Duration::from_secs(4 * 3600);

/// Serialises load-modify-save of the plan list between requests and the runner.
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Only one backup runs at a time.
static RUN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Plan {
    #[serde(default)]
    pub id: String,
    /// "site", "mysql", "postgres" or "panel".
    pub kind: String,
    #[serde(default)]
    pub target: String,
    /// "daily", "weekly" or "monthly", in the host time zone.
    pub frequency: String,
    #[serde(default)]
    pub hour: u32,
    #[serde(default)]
    pub minute: u32,
    /// 0 = Sunday.
    #[serde(default)]
    pub weekday: u32,
    #[serde(default)]
    pub monthday: u32,
    pub keep: usize,
    pub enabled: bool,
    /// rclone destination such as "r2:bucket/server1"; empty = local only.
    #[serde(default)]
    pub remote: String,
    #[serde(default)]
    pub next_run: Option<i64>,
    #[serde(default)]
    pub last_run: Option<i64>,
    /// "", "running", "success" or "failed".
    #[serde(default)]
    pub last_status: String,
    #[serde(default)]
    pub last_message: String,
}

fn valid_remote(r: &str) -> bool {
    r.is_empty()
        || (r.len() <= 200
            && !r.starts_with('-')
            && !r.contains("..")
            && r.split_once(':').is_some_and(|(n, _)| {
                !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            })
            && r.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '.' | '-' | '_')))
}

fn next_after(p: &Plan, after: NaiveDateTime) -> Option<NaiveDateTime> {
    (0..=62).find_map(|d| {
        let day = after.date() + chrono::Duration::days(d);
        let at = day.and_hms_opt(p.hour, p.minute, 0)?;
        let matches = match p.frequency.as_str() {
            "daily" => true,
            "weekly" => day.weekday().num_days_from_sunday() == p.weekday,
            "monthly" => day.day() == p.monthday,
            _ => false,
        };
        (matches && at > after).then_some(at)
    })
}

fn next_ts(p: &Plan) -> Option<i64> {
    if !p.enabled {
        return None;
    }
    let mut after = Local::now().naive_local();
    // A local time skipped by a DST change does not exist: take the next one.
    for _ in 0..3 {
        let n = next_after(p, after)?;
        if let Some(t) = Local.from_local_datetime(&n).earliest() {
            return Some(t.timestamp());
        }
        after = n;
    }
    None
}

pub fn load(state: &State) -> Vec<Plan> {
    state
        .db
        .get_setting(KEY)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn store(state: &State, plans: &[Plan]) -> Res<()> {
    state.db.set_setting(KEY, &serde_json::to_string(plans)?)
}

pub async fn save(state: &State, mut plan: Plan) -> Res<Plan> {
    match plan.kind.as_str() {
        "panel" => plan.target.clear(),
        "site" => {
            crate::model::hosting::get_site(state, &plan.target)?;
        }
        "mysql" | "postgres" => {
            if !crate::model::databases::valid_db_name(&plan.target) {
                return Err(AppError::bad("invalid database name"));
            }
        }
        _ => return Err(AppError::bad("unknown backup type")),
    }
    let ok = plan.hour < 24
        && plan.minute < 60
        && match plan.frequency.as_str() {
            "daily" => true,
            "weekly" => plan.weekday < 7,
            "monthly" => (1..=28).contains(&plan.monthday),
            _ => false,
        };
    if !ok {
        return Err(AppError::bad("invalid schedule"));
    }
    if !(1..=365).contains(&plan.keep) {
        return Err(AppError::bad("keep between 1 and 365 copies"));
    }
    plan.remote = plan.remote.trim().trim_end_matches('/').to_string();
    if !valid_remote(&plan.remote) {
        return Err(AppError::bad("invalid rclone destination (use remote:path)"));
    }
    let _g = LOCK.lock().await;
    let mut plans = load(state);
    plan.next_run = next_ts(&plan);
    if plan.id.is_empty() {
        plan.id = crate::model::config::random_entrance().trim_start_matches('/').to_string();
        (plan.last_run, plan.last_status, plan.last_message) = (None, String::new(), String::new());
        plans.push(plan.clone());
    } else {
        let old = plans
            .iter_mut()
            .find(|p| p.id == plan.id)
            .ok_or_else(|| AppError::new(axum::http::StatusCode::NOT_FOUND, "backup plan not found"))?;
        (plan.last_run, plan.last_status, plan.last_message) =
            (old.last_run, old.last_status.clone(), old.last_message.clone());
        *old = plan.clone();
    }
    store(state, &plans)?;
    Ok(plan)
}

pub async fn remove(state: &State, id: &str) -> Res<()> {
    let _g = LOCK.lock().await;
    let mut plans = load(state);
    let n = plans.len();
    plans.retain(|p| p.id != id);
    if plans.len() == n {
        return Err(AppError::new(axum::http::StatusCode::NOT_FOUND, "backup plan not found"));
    }
    store(state, &plans)
}

async fn update(state: &State, id: &str, f: impl FnOnce(&mut Plan)) {
    let _g = LOCK.lock().await;
    let mut plans = load(state);
    if let Some(p) = plans.iter_mut().find(|p| p.id == id) {
        f(p);
        let _ = store(state, &plans);
    }
}

/// Archive a website's document root.
pub async fn backup_site(state: &State, name: &str) -> Res<Value> {
    let site = crate::model::hosting::get_site(state, name)?;
    if !std::path::Path::new(&site.root).is_dir() {
        return Err(AppError::bad("the document root does not exist"));
    }
    let dir = state.cfg.data_path("backups");
    tokio::fs::create_dir_all(&dir).await?;
    let file = format!("site-{}-{}.tar.gz", site.name, chrono::Utc::now().format("%Y%m%d-%H%M%S"));
    let path = dir.join(&file);
    let tmp = dir.join(format!(".{file}.tmp"));
    let out = cmd::run("tar", &["-czf", &tmp.to_string_lossy(), "-C", &site.root, "."], LONG).await;
    // Exit 1 only means that a file changed while it was being read.
    let error = match out {
        Ok(o) if o.success || o.code == Some(1) => None,
        Ok(o) => Some(AppError::bad(format!("tar: {}", o.error_text()))),
        Err(e) => Some(e),
    };
    if let Some(e) = error {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    tokio::fs::rename(&tmp, &path).await?;
    let size = tokio::fs::metadata(&path).await.map(|m| m.len()).unwrap_or(0);
    Ok(json!({ "ok": true, "name": file, "size": size }))
}

/// True for `<prefix>YYYYmmdd-HHMMSS<suffix>`, so that retention for "blog"
/// never deletes the backups of "blog-old".
fn is_copy_of(file: &str, prefix: &str, suffix: &str) -> bool {
    file.strip_prefix(prefix)
        .and_then(|r| r.strip_suffix(suffix))
        .is_some_and(|s| s.len() == 15 && s.bytes().enumerate().all(|(i, b)| if i == 8 { b == b'-' } else { b.is_ascii_digit() }))
}

async fn execute(state: &State, p: &Plan) -> Res<String> {
    let result = match p.kind.as_str() {
        "site" => backup_site(state, &p.target).await?,
        "mysql" => crate::model::databases::backup(state, &p.target).await?,
        "postgres" => crate::model::databases::backup_pg(state, &p.target).await?,
        _ => crate::model::backup::create(state, true).await?,
    };
    let file = result["name"].as_str().or(result["file"].as_str()).unwrap_or_default().to_string();
    let dir = state.cfg.data_path("backups");
    if !p.remote.is_empty() {
        let dest = format!("{}/{file}", p.remote);
        cmd::run_ok("rclone", &["copyto", &dir.join(&file).to_string_lossy(), &dest], LONG)
            .await
            .map_err(|e| AppError::bad(format!("{file} was saved locally, but the off-site copy failed: {}", e.msg)))?;
    }
    let (prefix, suffix) = match p.kind.as_str() {
        "site" => (format!("site-{}-", p.target), ".tar.gz"),
        "panel" => ("panel-".to_string(), ".tar.gz"),
        _ => (format!("{}-", crate::model::databases::dump_stem(&p.target)), ".sql"),
    };
    let mut copies: Vec<String> = crate::model::backup::list(state)
        .await?
        .into_iter()
        .map(|b| b.name)
        .filter(|n| is_copy_of(n, &prefix, suffix))
        .collect();
    copies.sort_by(|a, b| b.cmp(a));
    for old in copies.into_iter().skip(p.keep) {
        let _ = tokio::fs::remove_file(dir.join(old)).await;
    }
    Ok(file)
}

pub async fn run_plan(state: &State, id: &str) -> Res<()> {
    let _one = RUN.lock().await;
    let plan = load(state)
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| AppError::new(axum::http::StatusCode::NOT_FOUND, "backup plan not found"))?;
    update(state, id, |p| {
        p.last_status = "running".into();
        p.next_run = next_ts(p);
    })
    .await;
    let result = execute(state, &plan).await;
    update(state, id, |p| {
        p.last_run = Some(chrono::Utc::now().timestamp());
        (p.last_status, p.last_message) = match &result {
            Ok(file) => ("success".into(), file.clone()),
            Err(e) => ("failed".into(), e.msg.clone()),
        };
    })
    .await;
    result.map(|_| ())
}

pub async fn run(state: State) {
    // A run interrupted by a restart must not look active forever.
    {
        let _g = LOCK.lock().await;
        let mut plans = load(&state);
        let mut dirty = false;
        for p in plans.iter_mut().filter(|p| p.last_status == "running") {
            p.last_status = "failed".into();
            p.last_message = "interrupted by a panel restart".into();
            dirty = true;
        }
        if dirty {
            let _ = store(&state, &plans);
        }
    }
    let mut tick = tokio::time::interval(Duration::from_secs(30));
    loop {
        tick.tick().await;
        let now = chrono::Utc::now().timestamp();
        for p in load(&state) {
            if p.enabled && p.next_run.is_some_and(|t| t <= now) {
                let _ = run_plan(&state, &p.id).await;
            }
        }
    }
}

pub async fn remotes() -> Value {
    match cmd::run("rclone", &["listremotes"], Duration::from_secs(10)).await {
        Ok(o) if o.success => json!({ "installed": true, "remotes": o.stdout.lines().map(str::trim).collect::<Vec<_>>() }),
        _ => json!({ "installed": false, "remotes": [] }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn next_runs() {
        let mut p = Plan { frequency: "daily".into(), hour: 2, minute: 30, ..Default::default() };
        assert_eq!(next_after(&p, at("2026-12-26 01:00")), Some(at("2026-12-26 02:30")));
        assert_eq!(next_after(&p, at("2026-12-26 02:30")), Some(at("2026-12-27 02:30")));
        p.frequency = "weekly".into(); // 2026-12-27 is a Sunday
        assert_eq!(next_after(&p, at("2026-12-26 12:00")), Some(at("2026-12-27 02:30")));
        p.frequency = "monthly".into();
        p.monthday = 1;
        assert_eq!(next_after(&p, at("2026-12-26 12:00")), Some(at("2027-01-01 02:30")));
        p.frequency = "never".into();
        assert_eq!(next_after(&p, at("2026-12-26 12:00")), None);
    }

    #[test]
    fn retention_matches_only_its_own_copies() {
        assert!(is_copy_of("blog-20261226-010203.sql", "blog-", ".sql"));
        assert!(!is_copy_of("blog-old-20261226-010203.sql", "blog-", ".sql"));
        assert!(!is_copy_of("blog-20261226-010203.tar.gz", "blog-", ".sql"));
    }

    #[test]
    fn remote_names() {
        assert!(valid_remote("") && valid_remote("r2:bucket/dir"));
        assert!(!valid_remote("/etc") && !valid_remote("-x:y") && !valid_remote("a:../b") && !valid_remote("a:b;c"));
    }
}
