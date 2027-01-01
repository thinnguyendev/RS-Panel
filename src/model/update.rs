//! New versions of the panel itself: looks for releases on GitHub, says what
//! changed, and runs the installer's "update" as a job. The installer checks
//! the SHA-256, keeps the old version and goes back to it when the new one
//! does not start. Nothing is installed without being asked for.

use std::time::Duration;

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::jobs;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "thinnguyendev/RS-Panel";
const FOUND: &str = "update.found";
const CHECK: &str = "update.check";
const KIND: &str = "panel_update";
const EVERY: Duration = Duration::from_secs(12 * 3600);
/// The history that is part of this program; newer entries come from GitHub.
const CHANGELOG: &str = include_str!("../../CHANGELOG.md");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    pub date: String,
    pub notes: String,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Found {
    at: i64,
    error: String,
    /// Only versions above the one that runs, newest first.
    newer: Vec<Release>,
}

/// Same variable as the installer, for forks.
fn repo() -> String {
    std::env::var("RSPANEL_REPO").ok().filter(|r| r.split('/').count() == 2 && r.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))).unwrap_or_else(|| REPO.into())
}

fn numbers(v: &str) -> Option<[u32; 3]> {
    let mut p = v.split('.').map(|n| if n.bytes().all(|b| b.is_ascii_digit()) { n.parse().ok() } else { None });
    let out = [p.next()??, p.next()??, p.next()??];
    p.next().is_none().then_some(out)
}
fn above(a: &str, b: &str) -> bool {
    matches!((numbers(a), numbers(b)), (Some(a), Some(b)) if a > b)
}

/// Releases from GitHub's list that are newer and have files for this server.
fn parse(list: &Value, current: &str, arch: &str) -> Vec<Release> {
    let mut out: Vec<Release> = list.as_array().into_iter().flatten().filter_map(|r| {
        if r["draft"] == true || r["prerelease"] == true {
            return None;
        }
        let version = r["tag_name"].as_str()?.strip_prefix('v')?.to_string();
        let has = |n: &str| r["assets"].as_array().is_some_and(|a| a.iter().any(|a| a["name"] == n));
        if !above(&version, current) || !has("SHA256SUMS") || !has(&format!("rspanel-{version}-linux-{arch}.tar.gz")) {
            return None;
        }
        // How to install is not news for somebody who has it.
        let body = r["body"].as_str().unwrap_or("").replace('\r', "");
        let notes: String = body.split("\n## Install").next().unwrap_or("").trim().chars().take(20_000).collect();
        Some(Release { version, date: r["published_at"].as_str().unwrap_or("").chars().take(10).collect(), notes })
    }).collect();
    out.sort_by_key(|r| std::cmp::Reverse(numbers(&r.version)));
    out
}

/// The entries of CHANGELOG.md, with the headings GitHub's notes use.
fn history() -> Vec<Release> {
    CHANGELOG.split("\n## ").skip(1).filter_map(|e| {
        let (head, body) = e.split_once('\n')?;
        let (version, date) = head.split_once(" (")?;
        Some(Release { version: version.into(), date: date.trim_end_matches(')').into(), notes: body.trim().replace("### ", "## ") })
    }).collect()
}

fn found(state: &State) -> Found {
    let mut f: Found = state.db.get_setting(FOUND).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    f.newer.retain(|r| above(&r.version, CURRENT));
    f
}
fn wanted(state: &State) -> bool {
    state.db.get_setting(CHECK).ok().flatten().as_deref() != Some("off")
}

pub async fn refresh(state: &State) -> Res<()> {
    let mut f = found(state);
    let got = async {
        let r = state.http.get(format!("https://api.github.com/repos/{}/releases?per_page=30", repo())).header("User-Agent", "rspanel").header("Accept", "application/vnd.github+json").timeout(Duration::from_secs(20)).send().await.map_err(|_| "GitHub cannot be reached from this server".to_string())?;
        if !r.status().is_success() {
            return Err(format!("GitHub answered {}; it will be asked again later", r.status()));
        }
        r.json::<Value>().await.map_err(|_| "GitHub's answer could not be read".to_string())
    };
    match got.await {
        Ok(v) => f = Found { at: chrono::Utc::now().timestamp(), error: String::new(), newer: parse(&v, CURRENT, std::env::consts::ARCH) },
        Err(e) => f.error = e,
    }
    state.db.set_setting(FOUND, &serde_json::to_string(&f)?)?;
    Ok(())
}

pub async fn run(state: State) {
    tokio::time::sleep(Duration::from_secs(45)).await;
    loop {
        if wanted(&state) {
            if let Err(e) = refresh(&state).await {
                eprintln!("update: {}", e.msg);
            }
        }
        // After an error, sooner.
        tokio::time::sleep(if found(&state).error.is_empty() { EVERY } else { Duration::from_secs(3600) }).await;
    }
}

/// The version to offer, for the top bar.
pub fn offered(state: &State) -> Option<String> {
    wanted(state).then(|| found(state).newer.first().map(|r| r.version.clone())).flatten()
}

/// Why this panel cannot replace itself, if so.
fn obstacle() -> Option<&'static str> {
    if !std::path::Path::new("/etc/systemd/system/rspanel.service").exists() || std::env::current_exe().ok().is_none_or(|p| p != std::path::Path::new("/usr/local/bin/rspanel")) {
        return Some("This panel was not installed with the installer, so it cannot replace itself. Update it the way it was installed.");
    }
    None
}

pub async fn view(state: &State) -> Value {
    let f = found(state);
    let last = jobs::list(state, 100).await.unwrap_or_default().into_iter().find(|j| j.kind == KIND);
    json!({ "current": CURRENT, "check": wanted(state), "checked_at": f.at, "error": f.error, "newer": f.newer, "history": history(), "obstacle": obstacle(), "job": last })
}

pub fn set_check(state: &State, on: bool) -> Res<()> {
    state.db.set_setting(CHECK, if on { "on" } else { "off" })
}

/// Start the update to the newest release that was found.
pub async fn start(state: &State, version: &str, user: &str) -> Res<jobs::Job> {
    if let Some(o) = obstacle() {
        return Err(AppError::bad(o));
    }
    // One at a time: two installers would replace each other's files.
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _g = ONE.lock().await;
    let running: Vec<jobs::Job> = jobs::list(state, 100).await?.into_iter().filter(|j| j.status == "running").collect();
    if let Some(j) = running.first() {
        return Err(AppError::new(StatusCode::CONFLICT, format!("wait until this job is finished: {}", j.title)));
    }
    if !found(state).newer.iter().any(|r| r.version == version) {
        return Err(AppError::bad("this version is not on the list any more; look for updates again"));
    }
    jobs::start(state, KIND, &format!("Update RS Panel to {version}"), user, &script(&repo(), version)).await
}

/// The installer of the new version does the work, so that it can bring
/// changes of its own. `version` is three numbers, see [`parse`].
fn script(repo: &str, version: &str) -> String {
    format!(
        "set -e\nt=$(mktemp -d)\ntrap 'rm -rf \"$t\"' EXIT\n\
         echo 'Getting the installer of version {version}'\n\
         curl -fsSL --proto '=https' --tlsv1.2 --retry 3 --connect-timeout 20 -o \"$t/install.sh\" {url}\n\
         RSPANEL_REPO={repo} bash \"$t/install.sh\" update --version {version}",
        url = jobs::sq(&format!("https://raw.githubusercontent.com/{repo}/v{version}/install.sh")),
        repo = jobs::sq(repo),
    )
}

/// Told once per version, through the bell and the channels.
pub fn alert(state: &State) -> Option<(String, String, String)> {
    let v = offered(state)?;
    Some((format!("panel-update:{v}"), format!("RS Panel {v} is available"), format!("This server runs {CURRENT}. See what changed and update under Settings, Updates.")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_complete_releases_are_offered() {
        let r = |tag: &str, pre: bool, files: &[&str]| json!({ "tag_name": tag, "draft": false, "prerelease": pre, "published_at": "2027-01-02T03:04:05Z", "body": "Text\r\n\r\n## New\r\n- a\r\n\r\n## Install\r\ncurl", "assets": files.iter().map(|n| json!({ "name": n })).collect::<Vec<_>>() });
        let list = json!([
            r("v0.9.9", false, &["SHA256SUMS", "rspanel-0.9.9-linux-x86_64.tar.gz"]),
            r("v0.10.0", false, &["SHA256SUMS", "rspanel-0.10.0-linux-x86_64.tar.gz"]),
            r("v0.12.0", true, &["SHA256SUMS", "rspanel-0.12.0-linux-x86_64.tar.gz"]),
            r("v0.11.0", false, &["SHA256SUMS"]),
            r("v0.13.0;id", false, &["SHA256SUMS", "rspanel-0.13.0;id-linux-x86_64.tar.gz"]),
            r("v0.9.8", false, &["SHA256SUMS", "rspanel-0.9.8-linux-x86_64.tar.gz"]),
        ]);
        let got = parse(&list, "0.9.8", "x86_64");
        assert_eq!(got.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(), ["0.10.0", "0.9.9"]);
        assert_eq!((got[0].notes.as_str(), got[0].date.as_str()), ("Text\n\n## New\n- a", "2027-01-02"));
    }

    #[test]
    fn the_changelog_has_every_version_in_one_style() {
        let all = history();
        assert_eq!(all[0].version, CURRENT, "CHANGELOG.md starts with the version in Cargo.toml");
        assert!(all.windows(2).all(|w| above(&w[0].version, &w[1].version)));
        let order = ["## New", "## Improved", "## Fixed", "## Security", "## Good to know"];
        for r in &all {
            assert!(r.date.len() == 10 && !r.notes.starts_with('#'), "{}", r.version);
            let at: Vec<usize> = r.notes.lines().filter(|l| l.starts_with("## ")).map(|l| order.iter().position(|o| *o == l).unwrap_or_else(|| panic!("{}: {l}", r.version))).collect();
            assert!(!at.is_empty() && at.windows(2).all(|w| w[0] < w[1]), "{}", r.version);
        }
    }
}
