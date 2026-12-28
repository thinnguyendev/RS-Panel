//! Service management (systemd units) for the hosting stack.

use std::time::Duration;

use axum::http::StatusCode;
use serde::Serialize;
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(60);

/// Services RSPanel knows how to manage. Anything outside this list is refused
/// so the API can never be used to poke arbitrary units.
const MANAGED: &[(&str, &str, &str)] = &[
    ("nginx", "Nginx", "web"),
    ("apache2", "Apache", "web"),
    ("php-fpm-84", "PHP-FPM 8.4 (aaPanel)", "php"),
    ("php8.5-fpm", "PHP-FPM 8.5", "php"),
    ("php8.4-fpm", "PHP-FPM 8.4", "php"),
    ("php8.3-fpm", "PHP-FPM 8.3", "php"),
    ("php8.2-fpm", "PHP-FPM 8.2", "php"),
    ("php8.1-fpm", "PHP-FPM 8.1", "php"),
    ("mariadb", "MariaDB", "database"),
    ("postgresql", "PostgreSQL", "database"),
    ("postgresql@16-main", "PostgreSQL 16", "database"),
    ("pure-ftpd", "Pure-FTPd", "ftp"),
    ("docker", "Docker", "container"),
    ("fail2ban", "Fail2Ban", "security"),
    ("redis-server", "Redis", "cache"),
    ("cron", "Cron", "system"),
    ("ssh", "OpenSSH", "system"),
    ("postfix", "Postfix", "mail"),
    ("dovecot", "Dovecot", "mail"),
    ("memcached", "Memcached", "cache"),
    ("rspanel", "RSPanel", "panel"),
];

#[derive(Debug, Serialize)]
pub struct ServiceInfo {
    pub name: String,
    pub label: String,
    pub category: String,
    pub active: bool,
    pub state: String,
    pub enabled: bool,
    pub description: String,
    pub memory: Option<String>,
    pub since: Option<i64>,
    pub can_reload: bool,
}

fn known(name: &str) -> Option<(&'static str, &'static str)> {
    MANAGED
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, label, cat)| (*label, *cat))
}

async fn unit_exists(name: &str) -> bool {
    crate::model::cmd::run(
        "systemctl",
        &["list-unit-files", &format!("{name}.service"), "--no-legend"],
        Duration::from_secs(10),
    )
    .await
    .map(|o| !o.stdout.trim().is_empty())
    .unwrap_or(false)
}

pub async fn list(state: &State) -> Res<Vec<ServiceInfo>> {
    let mut out = Vec::new();
    for (name, label, category) in MANAGED {
        if *name != "rspanel" && !unit_exists(name).await {
            continue;
        }
        let r = crate::model::cmd::run(
            "systemctl",
            &[
                "show",
                name,
                "--no-pager",
                "--timestamp=unix",
                "--property=ActiveState,SubState,UnitFileState,MemoryCurrent,ActiveEnterTimestamp,Description,CanReload,TriggeredBy",
            ],
            Duration::from_secs(10),
        )
        .await;
        let props = r.as_ref().map(|o| o.stdout.clone()).unwrap_or_default();
        let mut active_state = String::from("inactive");
        let mut sub_state = String::new();
        let mut file_state = String::new();
        let mut memory_current: Option<u64> = None;
        let mut since: Option<i64> = None;
        let mut description = String::new();
        let mut can_reload = false;
        let mut triggered_by = String::new();
        for line in props.lines() {
            if let Some(v) = line.strip_prefix("ActiveState=") {
                active_state = v.to_string();
            } else if let Some(v) = line.strip_prefix("SubState=") {
                sub_state = v.to_string();
            } else if let Some(v) = line.strip_prefix("UnitFileState=") {
                file_state = v.to_string();
            } else if let Some(v) = line.strip_prefix("MemoryCurrent=") {
                // "[N/A]" when the unit has no memory accounting.
                memory_current = v.parse::<u64>().ok();
            } else if let Some(v) = line.strip_prefix("ActiveEnterTimestamp=") {
                // --timestamp=unix prints "@<unix seconds>".
                since = v
                    .trim()
                    .strip_prefix('@')
                    .and_then(|n| n.parse::<i64>().ok());
            } else if let Some(v) = line.strip_prefix("Description=") {
                description = v.to_string();
            } else if let Some(v) = line.strip_prefix("CanReload=") {
                can_reload = v.trim() == "yes";
            } else if let Some(v) = line.strip_prefix("TriggeredBy=") {
                triggered_by = v.trim().to_string();
            }
        }
        // Socket-activated units (sshd on Ubuntu 24.04) report the service as
        // inactive while its .socket is active and listening. Treat the
        // service as running if the socket that triggers it is active.
        let mut is_active = active_state == "active";
        if !is_active && !triggered_by.is_empty() {
            for trigger in triggered_by.split_whitespace() {
                // TriggeredBy is space separated unit names, e.g. "ssh.socket".
                let socket_unit = trigger.trim();
                if socket_unit.is_empty() {
                    continue;
                }
                if let Ok(o) = crate::model::cmd::run(
                    "systemctl",
                    &["is-active", socket_unit],
                    Duration::from_secs(10),
                )
                .await
                {
                    if o.stdout.trim() == "active" {
                        is_active = true;
                        if sub_state.is_empty() || sub_state == "dead" {
                            sub_state = "socket-activated".into();
                        }
                        break;
                    }
                }
            }
        }
        // `systemctl show` reports "generated" for sysv-wrapped units such as
        // this Nginx build; is-enabled answers the boot question correctly.
        let enabled_state = crate::model::cmd::run(
            "systemctl",
            &["is-enabled", name],
            Duration::from_secs(10),
        )
        .await
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default();
        let _ = state;
        out.push(ServiceInfo {
            name: name.to_string(),
            label: label.to_string(),
            category: category.to_string(),
            active: is_active,
            state: format!("{active_state} ({sub_state})"),
            enabled: enabled_state == "enabled" || file_state == "enabled",
            description,
            memory: memory_current.map(human_bytes),
            since,
            can_reload,
        });
    }
    Ok(out)
}

pub async fn action(state: &State, name: &str, action: &str) -> Res<Value> {
    if known(name).is_none() {
        return Err(AppError::new(StatusCode::NOT_FOUND, "unknown service"));
    }
    // start/stop/restart/reload control the running process; enable/disable
    // choose whether the unit starts at boot and are handled below.
    let verb = match action {
        "start" | "stop" | "restart" | "reload" | "enable" | "disable" => action,
        _ => return Err(AppError::bad("unsupported action")),
    };
    let out = crate::model::cmd::run("systemctl", &[verb, name], T).await?;
    if !out.success {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("systemctl {verb} {name}: {}", out.error_text()),
        ));
    }
    // Give the unit a moment so the returned state is accurate.
    if matches!(verb, "start" | "stop" | "restart") {
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    let _ = state;
    Ok(json!({ "ok": true, "action": verb, "service": name }))
}

pub fn human_bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut i = 0usize;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} {}", U[0])
    } else {
        format!("{v:.1} {}", U[i])
    }
}

pub async fn logs(state: &State, name: &str, lines: usize) -> Res<Value> {
    if known(name).is_none() {
        return Err(AppError::new(StatusCode::NOT_FOUND, "unknown service"));
    }
    let n = lines.clamp(1, 1000).to_string();
    let out = crate::model::cmd::run(
        "journalctl",
        &["-u", name, "-n", &n, "--no-pager", "--output=short-iso"],
        T,
    )
    .await;
    let _ = state;
    match out {
        Ok(o) if o.success => Ok(json!({
            "name": name,
            "lines": o.stdout.lines().map(|l| l.to_string()).collect::<Vec<_>>(),
            "error": Value::Null,
        })),
        Ok(o) => Ok(json!({
            "name": name,
            "lines": o.stdout.lines().map(|l| l.to_string()).collect::<Vec<_>>(),
            "error": json!(o.error_text()),
        })),
        Err(e) => Ok(json!({ "name": name, "lines": Vec::<String>::new(), "error": json!(e.msg) })),
    }
}

pub async fn status(_state: &State, name: &str) -> Res<Value> {
    if known(name).is_none() {
        return Err(AppError::new(StatusCode::NOT_FOUND, "unknown service"));
    }
    let out = crate::model::cmd::run("systemctl", &["status", name, "--no-pager", "-n", "15"], T).await?;
    Ok(json!({
        "name": name,
        "active": out.success,
        "output": format!("{}{}", out.stdout, out.stderr),
    }))
}

pub async fn unit_files() -> Vec<String> {
    crate::model::cmd::run(
        "systemctl",
        &["list-units", "--type=service", "--all", "--no-legend", "--no-pager", "--plain"],
        Duration::from_secs(10),
    )
    .await
    .map(|o| {
        o.stdout
            .lines()
            .filter_map(|l| l.split_whitespace().next())
            .filter(|n| n.ends_with(".service") && !n.starts_with("systemd-"))
            .map(|n| n.to_string())
            .collect()
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_bytes_formats_units() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(999), "999 B");
        assert_eq!(human_bytes(1024), "1.0 KiB");
        assert_eq!(human_bytes(1024 * 1024), "1.0 MiB");
        assert_eq!(human_bytes(1536), "1.5 KiB");
    }
}
