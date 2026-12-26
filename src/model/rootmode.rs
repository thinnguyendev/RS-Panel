//! How much of the server the panel may use. By default the service runs in a
//! systemd sandbox, the file manager stays inside `files_root` and the terminal
//! follows `terminal_user`. An administrator can lift each limit.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::cmd;
use crate::model::config::State;
use crate::model::err::{AppError, Res};

const KEY: &str = "root.access";
const DROPIN: &str = "/etc/systemd/system/rspanel.service.d/50-root-access.conf";

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RootMode {
    /// File manager opens "/" instead of `files_root`.
    pub files: bool,
    /// Terminal is a full root shell outside the sandbox.
    pub terminal: bool,
    /// The panel service itself runs without the sandbox.
    pub service: bool,
}

pub fn load(state: &State) -> RootMode {
    state.db.get_setting(KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn view(state: &State) -> Value {
    json!({ "mode": load(state), "files_root": state.cfg.files_root, "terminal_user": state.terminal_user, "sandboxed": sandboxed(), "service": std::path::Path::new("/etc/systemd/system/rspanel.service").exists() })
}

/// Whether this process runs with NoNewPrivileges, as the shipped unit does.
fn sandboxed() -> bool {
    std::fs::read_to_string("/proc/self/status").is_ok_and(|s| s.lines().any(|l| l.split_whitespace().eq(["NoNewPrivs:", "1"])))
}

fn dropin() -> &'static str {
    "# Written by RS Panel (Settings > Root access). Remove this file to restore the limits.\n[Service]\nNoNewPrivileges=no\nProtectSystem=no\nProtectHome=no\nReadWritePaths=\nProtectKernelTunables=no\nProtectKernelModules=no\nProtectControlGroups=no\n"
}

/// Returns whether the service must restart for the change to take effect.
pub async fn save(state: &State, m: RootMode) -> Res<bool> {
    let old = load(state);
    if old.service != m.service {
        if m.service && !std::path::Path::new("/etc/systemd/system/rspanel.service").exists() {
            return Err(AppError::bad("the panel does not run as the rspanel service here, so there is no sandbox to lift"));
        }
        cmd::write_system_file(DROPIN, m.service.then(dropin)).await?;
        cmd::run_ok("systemctl", &["daemon-reload"], cmd::T).await?;
    }
    state.db.set_setting(KEY, &serde_json::to_string(&m)?)?;
    Ok(old.service != m.service)
}
