//! Node.js versions per login account, managed with nvm from its own release.

use std::path::Path;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::jobs::{self, sq, Job};
use crate::model::software::feed;

fn valid_tag(v: &str) -> bool {
    v.len() <= 20 && v.strip_prefix('v').is_some_and(|r| r.split('.').count() == 3 && r.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())))
}
fn key(v: &str) -> Vec<u32> {
    v.trim_start_matches('v').split('.').filter_map(|p| p.parse().ok()).collect()
}

fn installed(home: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(format!("{home}/.nvm/versions/node")).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| valid_tag(n))
        .collect();
    v.sort_by_key(|x| std::cmp::Reverse(key(x)));
    v
}

/// The default alias may name a version, a prefix ("22"), or "lts/…"/"node".
fn default_of(home: &str, have: &[String]) -> Option<String> {
    let mut a = std::fs::read_to_string(format!("{home}/.nvm/alias/default")).ok()?.trim().to_string();
    for _ in 0..3 {
        if a == "node" || a == "stable" {
            return have.first().cloned();
        }
        let Some(l) = a.strip_prefix("lts/").filter(|l| l.chars().all(|c| c.is_ascii_alphanumeric() || c == '*')) else { break };
        a = std::fs::read_to_string(format!("{home}/.nvm/alias/lts/{l}")).ok()?.trim().to_string();
    }
    let want = key(&a);
    have.iter().find(|h| !want.is_empty() && key(h).starts_with(&want)).cloned()
}

pub async fn list(state: &State) -> Res<Value> {
    let index = feed(state, "https://nodejs.org/dist/index.json").await;
    // Newest release of each major version that still matters.
    let mut releases: Vec<Value> = Vec::new();
    let mut all: Vec<&str> = Vec::new();
    for r in index.as_array().into_iter().flatten() {
        let Some(v) = r["version"].as_str().filter(|v| valid_tag(v)) else { continue };
        all.push(v);
        let major = key(v)[0];
        if major >= 16 && !releases.iter().any(|x| x["major"] == major) {
            releases.push(json!({ "version": v, "major": major, "date": r["date"], "lts": r["lts"] }));
        }
    }
    let nvm = feed(state, "https://api.github.com/repos/nvm-sh/nvm/releases/latest").await;
    // Service accounts with a shell (postgres, …) do not run Node.js programs.
    let accounts = crate::model::sshkeys::login_accounts().await?.into_iter().filter(|(_, h)| h == "/root" || h.starts_with("/home/"));
    let users: Vec<Value> = accounts.map(|(user, home)| {
        let nvm = std::fs::read_to_string(format!("{home}/.nvm/package.json")).ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v["version"].as_str().map(str::to_string));
        let have = installed(&home);
        json!({ "user": user, "home": home, "nvm": nvm, "default": default_of(&home, &have), "versions": have })
    }).collect();
    Ok(json!({ "users": users, "releases": releases, "all": all.into_iter().take(400).collect::<Vec<_>>(), "nvm_latest": nvm["tag_name"].as_str().filter(|t| valid_tag(t)) }))
}

#[derive(Deserialize)]
pub struct NodeReq {
    pub user: String,
    /// nvm, install, default or remove
    pub action: String,
    #[serde(default)]
    pub version: String,
    /// Copy global npm packages from the current default version.
    #[serde(default)]
    pub copy_packages: bool,
}

pub async fn change(state: &State, admin: &str, r: &NodeReq) -> Res<Job> {
    let (user, home) = crate::model::sshkeys::login_accounts().await?.into_iter()
        .find(|(u, _)| *u == r.user)
        .ok_or_else(|| AppError::bad("unknown account"))?;
    let v = r.version.trim();
    if r.action != "nvm" && !valid_tag(v) {
        return Err(AppError::bad("invalid Node.js version"));
    }
    let have = installed(&home);
    let default = default_of(&home, &have);
    let load = "export NVM_DIR=\"$HOME/.nvm\"\n[ -s \"$NVM_DIR/nvm.sh\" ] || { echo 'nvm is not installed for this account'; exit 1; }\n. \"$NVM_DIR/nvm.sh\" --no-use\n";
    let get_nvm = async {
        let latest = feed(state, "https://api.github.com/repos/nvm-sh/nvm/releases/latest").await;
        let tag = latest["tag_name"].as_str().filter(|t| valid_tag(t)).unwrap_or("v0.42.0").to_string();
        format!("export PROFILE=\"$HOME/.bashrc\"; touch \"$PROFILE\"\nunset NVM_DIR\ncurl -fsSL --retry 3 https://raw.githubusercontent.com/nvm-sh/nvm/{tag}/install.sh -o \"$t\"\nbash \"$t\"\n")
    };
    let (title, body) = match r.action.as_str() {
        "nvm" => (format!("Install nvm for {user}"), get_nvm.await),
        "install" => {
            let first = if Path::new(&format!("{home}/.nvm/nvm.sh")).exists() { String::new() } else { get_nvm.await };
            let copy = default.as_ref().filter(|d| r.copy_packages && d.as_str() != v).map(|d| format!(" --reinstall-packages-from={d}")).unwrap_or_default();
            (format!("Install Node.js {v} for {user}"), format!("{first}{load}nvm install {v}{copy}\nnvm alias default {v}\nnvm use {v} >/dev/null\nnode --version\nnpm --version\n"))
        }
        "default" => (format!("Use Node.js {v} for {user}"), format!("{load}nvm alias default {v}\n")),
        "remove" => {
            if default.as_deref() == Some(v) && have.len() > 1 {
                return Err(AppError::bad("make another version the default first"));
            }
            (format!("Remove Node.js {v} for {user}"), format!("{load}nvm deactivate >/dev/null 2>&1 || true\nnvm uninstall {v}\n"))
        }
        _ => return Err(AppError::bad("unknown action")),
    };
    // nvm runs as the account itself; only missing system tools need root.
    let inner = format!("set -e\ncd \"$HOME\"\nt=$(mktemp)\ntrap 'rm -f \"$t\"' EXIT\n{body}");
    let script = format!(
        "{}set -e\nif ! command -v curl >/dev/null || ! command -v xz >/dev/null || ! ldconfig -p | grep -q libatomic.so.1; then apt_get update; apt_get install -y curl ca-certificates xz-utils libatomic1; fi\n\
         runuser -u {u} -- env -i HOME={h} USER={u} LOGNAME={u} SHELL=/bin/bash TERM=dumb PATH=/usr/local/bin:/usr/bin:/bin bash -c {inner}",
        crate::model::host::APT, u = sq(&user), h = sq(&home), inner = sq(&inner),
    );
    jobs::start(state, "node", &title, admin, &script).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags() {
        assert!(valid_tag("v22.11.0"));
        for bad in ["22.11.0", "v22", "v22.1.x", "v1.2.3;id", "v1..3", ""] {
            assert!(!valid_tag(bad), "{bad}");
        }
    }
}
