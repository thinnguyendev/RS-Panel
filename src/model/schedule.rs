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
    /// Runs per day, evenly spread from `hour:minute`.
    #[serde(default = "one")]
    pub per_day: u32,
    /// Copy to the owner's Google Drive, into this folder.
    #[serde(default)]
    pub drive: bool,
    #[serde(default)]
    pub folder: String,
    /// Copies to keep in Google Drive.
    #[serde(default = "thirty")]
    pub keep_remote: usize,
    /// Delete the local file once a copy has arrived elsewhere.
    #[serde(default)]
    pub remote_only: bool,
    /// Sub account the schedule belongs to; 0 = administrators.
    #[serde(default)]
    pub owner: i64,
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

fn one() -> u32 {
    1
}
fn thirty() -> usize {
    30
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
    let step = 24 * 60 / p.per_day.max(1);
    let mut times: Vec<u32> = (0..p.per_day.max(1)).map(|i| (p.hour * 60 + p.minute + i * step) % (24 * 60)).collect();
    times.sort();
    (0..=62).find_map(|d| {
        let day = after.date() + chrono::Duration::days(d);
        let matches = match p.frequency.as_str() {
            "daily" => true,
            "weekly" => day.weekday().num_days_from_sunday() == p.weekday,
            "monthly" => day.day() == p.monthday,
            _ => false,
        };
        if !matches {
            return None;
        }
        times.iter().filter_map(|t| day.and_hms_opt(t / 60, t % 60, 0)).find(|at| *at > after)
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

/// Schedules the current actor may see.
pub fn list(state: &State) -> Vec<Plan> {
    load(state).into_iter().filter(|p| crate::model::access::id_visible(state, p.owner)).collect()
}

pub fn find(state: &State, id: &str) -> Res<Plan> {
    list(state).into_iter().find(|p| p.id == id).ok_or_else(|| AppError::new(axum::http::StatusCode::NOT_FOUND, "backup plan not found"))
}

/// Drop the schedules of a resource that is gone or changed hands.
pub async fn forget(state: &State, gone: impl Fn(&Plan) -> bool) -> Res<()> {
    let _g = LOCK.lock().await;
    let mut plans = load(state);
    plans.retain(|p| !gone(p));
    store(state, &plans)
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
    use crate::model::access;
    if !plan.id.is_empty() {
        plan.owner = find(state, &plan.id)?.owner;
    } else {
        plan.owner = access::sub().map_or(0, |a| a.id);
    }
    if plan.owner != 0 && access::sub().is_none() {
        return Err(AppError::bad("this schedule belongs to a sub account"));
    }
    if access::sub().is_some() {
        if plan.kind == "panel" || !plan.remote.is_empty() {
            return Err(AppError::bad("this kind of backup is only for administrators"));
        }
        plan.keep = plan.keep.min(30);
    }
    match plan.kind.as_str() {
        "panel" => plan.target.clear(),
        "site" => {
            crate::model::hosting::get_site(state, &plan.target)?;
        }
        "mysql" | "postgres" => {
            if !crate::model::databases::valid_db_name(&plan.target) {
                return Err(AppError::bad("invalid database name"));
            }
            access::require(state, &plan.kind, &plan.target)?;
        }
        _ => return Err(AppError::bad("unknown backup type")),
    }
    let ok = plan.hour < 24
        && plan.minute < 60
        && (1..=24).contains(&plan.per_day)
        && 24 % plan.per_day == 0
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
    crate::model::gdrive::check_template(&plan.folder)?;
    if plan.drive && !crate::model::gdrive::view(state, plan.owner)["connected"].as_bool().unwrap_or(false) {
        return Err(AppError::bad("connect Google Drive first"));
    }
    if plan.drive && !(1..=1000).contains(&plan.keep_remote) {
        return Err(AppError::bad("keep between 1 and 1000 copies in Google Drive"));
    }
    if plan.remote_only && !plan.drive && plan.remote.is_empty() {
        return Err(AppError::bad("choose where the copy goes before you delete the local file"));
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
    find(state, id)?;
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
    let out = match crate::model::access::owner(state, "site", &site.name) {
        // Read as the account's own Linux user, so a link in the folder cannot
        // pull in files that are not its own.
        Some((id, _)) => {
            let (uid, gid) = crate::model::isolate::ensure_user(state, id).await?;
            let script = "exec setpriv --reuid=\"$1\" --regid=\"$2\" --clear-groups tar -czf - -C \"$3\" . > \"$4\"";
            cmd::run("sh", &["-c", script, "sh", &uid.to_string(), &gid.to_string(), &site.root, &tmp.to_string_lossy()], LONG).await
        }
        None => cmd::run("tar", &["-czf", &tmp.to_string_lossy(), "-C", &site.root, "."], LONG).await,
    };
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
    if let Some((id, _)) = crate::model::access::owner(state, "site", &site.name) {
        state.db.set_owner("backup", &file, Some(id))?;
    }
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
    // The name may have been given up and taken by someone else since the
    // schedule was made; an account only ever gets copies of what it owns.
    if p.owner != 0 && crate::model::access::owner(state, &p.kind, &p.target).map(|o| o.0) != Some(p.owner) {
        return Err(AppError::bad(format!("{} no longer belongs to this account", p.target)));
    }
    let result = match p.kind.as_str() {
        "site" => backup_site(state, &p.target).await?,
        "mysql" => crate::model::databases::backup(state, &p.target).await?,
        "postgres" => crate::model::databases::backup_pg(state, &p.target).await?,
        _ => crate::model::backup::create(state, true).await?,
    };
    let mut sent = Vec::new();
    let file = result["name"].as_str().or(result["file"].as_str()).unwrap_or_default().to_string();
    let dir = state.cfg.data_path("backups");
    if !p.remote.is_empty() {
        let dest = format!("{}/{file}", p.remote);
        cmd::run_ok("rclone", &["copyto", &dir.join(&file).to_string_lossy(), &dest], LONG)
            .await
            .map_err(|e| AppError::bad(format!("{file} was saved locally, but the off-site copy failed: {}", e.msg)))?;
        sent.push("rclone");
    }
    if p.drive {
        let host = sysinfo::System::host_name().unwrap_or_else(|| "server".into());
        let kind = match p.kind.as_str() { "site" => "website", "panel" => "panel", k => k };
        let folder = crate::model::gdrive::folder(&p.folder, kind, &p.target, &host, Local::now().naive_local());
        crate::model::gdrive::upload(state, p.owner, &dir.join(&file), &folder, &p.id)
            .await
            .map_err(|e| AppError::bad(format!("{file} was saved locally, but not in Google Drive: {}", e.msg)))?;
        crate::model::gdrive::prune(state, p.owner, &p.id, p.keep_remote).await?;
        sent.push("Google Drive");
    }
    if p.remote_only && !sent.is_empty() {
        crate::model::backup::remove_file(state, &file).await?;
        return Ok(format!("{file} (only in {})", sent.join(" and ")));
    }
    let (prefix, suffix) = match p.kind.as_str() {
        "site" => (format!("site-{}-", p.target), ".tar.gz"),
        "panel" => ("panel-".to_string(), ".tar.gz"),
        _ => (format!("{}-", crate::model::databases::dump_stem(&p.target)), ".sql"),
    };
    let mine = crate::model::access::owner(state, "backup", &file).map(|o| o.0);
    let mut copies: Vec<String> = crate::model::backup::list(state)
        .await?
        .into_iter()
        .map(|b| b.name)
        // Another account may have something with the same name.
        .filter(|n| is_copy_of(n, &prefix, suffix) && crate::model::access::owner(state, "backup", n).map(|o| o.0) == mine)
        .collect();
    copies.sort_by(|a, b| b.cmp(a));
    for old in copies.into_iter().skip(p.keep) {
        let _ = crate::model::backup::remove_file(state, &old).await;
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
        let mut p = Plan { frequency: "daily".into(), hour: 2, minute: 30, per_day: 1, ..Default::default() };
        assert_eq!(next_after(&p, at("2026-12-26 01:00")), Some(at("2026-12-26 02:30")));
        assert_eq!(next_after(&p, at("2026-12-26 02:30")), Some(at("2026-12-27 02:30")));
        p.frequency = "weekly".into(); // 2026-12-27 is a Sunday
        assert_eq!(next_after(&p, at("2026-12-26 12:00")), Some(at("2026-12-27 02:30")));
        p.frequency = "monthly".into();
        p.monthday = 1;
        assert_eq!(next_after(&p, at("2026-12-26 12:00")), Some(at("2027-01-01 02:30")));
        p.frequency = "daily".into();
        p.per_day = 4; // 02:30, 08:30, 14:30, 20:30
        assert_eq!(next_after(&p, at("2026-12-26 08:30")), Some(at("2026-12-26 14:30")));
        assert_eq!(next_after(&p, at("2026-12-26 21:00")), Some(at("2026-12-27 02:30")));
        p.hour = 22; // 22:30, 04:30, 10:30, 16:30
        assert_eq!(next_after(&p, at("2026-12-26 23:00")), Some(at("2026-12-27 04:30")));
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
