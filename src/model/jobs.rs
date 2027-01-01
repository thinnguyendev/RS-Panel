//! Long-running administrative jobs (package upgrades, image pulls, restores).
//!
//! Each job runs as its own transient systemd unit, so it is not confined by
//! the panel's read-only sandbox and survives a panel restart (a package
//! upgrade may restart us). All state lives in `<data_dir>/jobs`:
//! `ID.json` (metadata), `ID.log` (output) and `ID.exit` (exit status).

use std::path::PathBuf;
use std::time::Duration;

use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::model::cmd;
use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(20);
const KEEP: usize = 60;
const LOG_TAIL: u64 = 200 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub user: String,
    pub started: i64,
    #[serde(default)]
    pub finished: Option<i64>,
    /// "running", "success", "failed" or "interrupted".
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub exit_code: Option<i32>,
}

fn dir(state: &State) -> PathBuf {
    state.cfg.data_path("jobs")
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn unit(id: &str) -> String {
    format!("rspanel-job-{id}")
}

/// Quote a value for a POSIX shell script.
pub fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Start a shell script as a background job. Values that come from a request
/// must be validated and embedded with [`sq`].
pub async fn start(state: &State, kind: &str, title: &str, user: &str, script: &str) -> Res<Job> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let dir = dir(state);
    tokio::fs::create_dir_all(&dir).await?;
    tokio::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).await?;
    let dir = tokio::fs::canonicalize(&dir).await?;
    prune(state).await;

    let mut raw = [0u8; 4];
    rand::thread_rng().fill_bytes(&mut raw);
    let id = format!("{}-{}", chrono::Utc::now().format("%Y%m%d%H%M%S"), hex::encode(raw));
    let job = Job {
        id: id.clone(),
        kind: kind.into(),
        title: title.into(),
        user: user.into(),
        started: chrono::Utc::now().timestamp(),
        finished: None,
        status: "running".into(),
        exit_code: None,
    };
    let exit = dir.join(format!("{id}.exit"));
    let log = dir.join(format!("{id}.log"));
    let script_path = dir.join(format!("{id}.sh"));
    // The script may embed a database password: owner-only, and it removes
    // itself as its first step.
    let body = format!(
        "rm -f -- \"$0\"\ncd /\n(\n{script}\n)\ncode=$?\nprintf '%s' \"$code\" > {tmp} && mv {tmp} {exit}\nexit $code\n",
        tmp = sq(&format!("{}.tmp", exit.display())),
        exit = sq(&exit.to_string_lossy()),
    );
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&script_path)?;
        f.write_all(body.as_bytes())?;
    }
    tokio::fs::write(dir.join(format!("{id}.json")), serde_json::to_vec(&job)?).await?;

    let out_prop = format!("StandardOutput=append:{}", log.display());
    let err_prop = format!("StandardError=append:{}", log.display());
    let unit_arg = format!("--unit={}", unit(&id));
    let script_s = script_path.to_string_lossy().to_string();
    let started = cmd::run(
        "systemd-run",
        &[
            &unit_arg, "--collect", "--quiet", "-p", &out_prop, "-p", &err_prop,
            "--setenv=HOME=/root", "--setenv=LC_ALL=C.UTF-8", "/bin/sh", &script_s,
        ],
        T,
    )
    .await;
    let error = match started {
        Ok(o) if o.success => None,
        Ok(o) => Some(o.error_text()),
        Err(e) => Some(e.msg),
    };
    if let Some(msg) = error {
        remove_files(&dir, &id).await;
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!("cannot start job: {msg}"),
        ));
    }
    Ok(job)
}

async fn remove_files(dir: &std::path::Path, id: &str) {
    for ext in ["json", "log", "exit", "sh"] {
        let _ = tokio::fs::remove_file(dir.join(format!("{id}.{ext}"))).await;
    }
}

async fn load(state: &State, id: &str) -> Res<Job> {
    if !valid_id(id) {
        return Err(AppError::bad("invalid job id"));
    }
    let dir = dir(state);
    let raw = tokio::fs::read(dir.join(format!("{id}.json")))
        .await
        .map_err(|_| AppError::new(axum::http::StatusCode::NOT_FOUND, "job not found"))?;
    let mut job: Job = serde_json::from_slice(&raw)?;
    let exit = dir.join(format!("{id}.exit"));
    let read_exit = || {
        let code = std::fs::read_to_string(&exit).ok()?.trim().parse::<i32>().ok()?;
        let at = std::fs::metadata(&exit).ok()?.modified().ok()?;
        let at = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
        Some((code, at))
    };
    let mut done = read_exit();
    if done.is_none() {
        let active = cmd::run("systemctl", &["is-active", &unit(id)], T)
            .await
            .map(|o| matches!(o.stdout.trim(), "active" | "activating" | "deactivating"))
            .unwrap_or(false);
        if active {
            job.status = "running".into();
            return Ok(job);
        }
        // It may have finished between the two checks.
        done = read_exit();
    }
    match done {
        Some((code, at)) => {
            job.status = if code == 0 { "success" } else { "failed" }.into();
            job.exit_code = Some(code);
            job.finished = Some(at);
        }
        None => job.status = "interrupted".into(),
    }
    Ok(job)
}

fn ids(state: &State) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(dir(state))
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".json").map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    // IDs start with a UTC timestamp, so this is newest first.
    ids.sort_by(|a, b| b.cmp(a));
    ids
}

/// Jobs are shown to the account with this name, so they follow a new name and
/// do not stay behind for the next account that gets the old one.
pub fn relabel(state: &State, old: &str, new: &str) {
    for id in ids(state) {
        let file = dir(state).join(format!("{id}.json"));
        let job = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Job>(&b).ok());
        if let Some(mut j) = job.filter(|j| j.user == old) {
            j.user = new.into();
            let _ = serde_json::to_vec(&j).map(|b| std::fs::write(&file, b));
        }
    }
}

async fn prune(state: &State) {
    let dir = dir(state);
    for id in ids(state).into_iter().skip(KEEP) {
        if load(state, &id).await.map(|j| j.status != "running").unwrap_or(true) {
            remove_files(&dir, &id).await;
        }
    }
}

pub async fn list(state: &State, limit: usize) -> Res<Vec<Job>> {
    let see = crate::model::access::user_scope(state)?;
    let mut out = Vec::new();
    for id in ids(state) {
        if out.len() >= limit {
            break;
        }
        if let Some(j) = load(state, &id).await.ok().filter(|j| see(&j.user)) {
            out.push(j);
        }
    }
    Ok(out)
}

pub async fn get(state: &State, id: &str) -> Res<(Job, String)> {
    let job = load(state, id).await?;
    if !crate::model::access::user_scope(state)?(&job.user) {
        return Err(AppError::new(axum::http::StatusCode::NOT_FOUND, "job not found"));
    }
    let log = crate::model::logs::tail_text(&dir(state).join(format!("{id}.log")), LOG_TAIL)
        .await
        .unwrap_or_default();
    Ok((job, log))
}

pub async fn cancel(state: &State, id: &str) -> Res<()> {
    let job = get(state, id).await?.0;
    if job.status != "running" {
        return Err(AppError::bad("job is not running"));
    }
    cmd::run_ok("systemctl", &["stop", &unit(id)], Duration::from_secs(100)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quoting_is_safe() {
        assert_eq!(sq("abc"), "'abc'");
        assert_eq!(sq("a'; rm -rf / '"), "'a'\\''; rm -rf / '\\'''");
        assert_eq!(sq("$(id) `id` ${X}"), "'$(id) `id` ${X}'");
    }

    #[test]
    fn job_ids() {
        assert!(valid_id("20261226101010-deadbeef"));
        assert!(!valid_id("../x"));
        assert!(!valid_id(""));
    }
}
