//! Plugin ("software component") inventory for the stack RSPanel manages:
//! Nginx, PHP-FPM, MariaDB, PostgreSQL, Pure-FTPd, Docker, OpenSSH, Fail2Ban,
//! UFW and the panel itself. Reports versions, config paths, whether a config
//! test is available, and supports config test, start/stop/restart/reload,
//! boot enablement and editing the primary config file through the managed
//! root (the same sandbox the file manager uses when it falls inside it).

use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(30);

/// A component is a known piece of the VPS stack with a version source, a
/// systemd unit (or sysv service name) and one or more config paths.
#[derive(Debug, Clone, Copy)]
pub struct Component {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: &'static str,
    /// Systemd unit name (`None` for components with no unit).
    pub unit: Option<&'static str>,
    /// Command + args used to print the version, if any.
    pub version_cmd: &'static str,
    pub version_args: &'static [&'static str],
    /// Optional config-test command (e.g. `nginx -t`).
    pub test_cmd: Option<(&'static str, &'static [&'static str])>,
    /// Primary config file shown in the edit panel, if known.
    pub config: Option<&'static str>,
}

/// PHP-FPM from a package.
macro_rules! php {
    ($v:literal) => {
        Component {
            id: concat!("php", $v, "-fpm"),
            name: concat!("PHP ", $v),
            kind: "runtime",
            unit: Some(concat!("php", $v, "-fpm")),
            version_cmd: concat!("/usr/bin/php", $v),
            version_args: &["-v"],
            test_cmd: Some((concat!("/usr/sbin/php-fpm", $v), &["-t"])),
            config: Some(concat!("/etc/php/", $v, "/fpm/php.ini")),
        }
    };
}

/// The fixed catalogue. Anything outside this list is never touched.
pub const COMPONENTS: &[Component] = &[
    Component {
        id: "nginx",
        name: "Nginx",
        kind: "web-server",
        unit: Some("nginx"),
        version_cmd: "/www/server/nginx/sbin/nginx",
        version_args: &["-v"],
        test_cmd: Some(("/www/server/nginx/sbin/nginx", &["-t"])),
        config: Some("/www/server/nginx/conf/nginx.conf"),
    },
    Component {
        id: "nginx",
        name: "Nginx",
        kind: "web-server",
        unit: Some("nginx"),
        version_cmd: "/usr/sbin/nginx",
        version_args: &["-v"],
        test_cmd: Some(("/usr/sbin/nginx", &["-t"])),
        config: Some("/etc/nginx/nginx.conf"),
    },
    Component {
        id: "php-fpm-84",
        name: "PHP 8.4",
        kind: "runtime",
        unit: Some("php-fpm-84"),
        version_cmd: "/www/server/php/84/bin/php",
        version_args: &["-v"],
        test_cmd: Some(("/www/server/php/84/sbin/php-fpm", &["-t"])),
        config: Some("/www/server/php/84/etc/php.ini"),
    },
    php!("8.1"),
    php!("8.2"),
    php!("8.3"),
    php!("8.4"),
    php!("8.5"),
    Component {
        id: "mariadb",
        name: "MariaDB",
        kind: "database",
        unit: Some("mariadb"),
        version_cmd: "mariadb",
        version_args: &["--version"],
        test_cmd: None,
        config: Some("/etc/mysql/mariadb.conf.d/50-server.cnf"),
    },
    Component {
        id: "postgresql",
        name: "PostgreSQL",
        kind: "database",
        unit: Some("postgresql@16-main"),
        version_cmd: "psql",
        version_args: &["--version"],
        test_cmd: None,
        config: Some("/etc/postgresql/16/main/postgresql.conf"),
    },
    Component {
        id: "pure-ftpd",
        name: "Pure-FTPd",
        kind: "ftp",
        unit: Some("pure-ftpd"),
        version_cmd: "/www/server/pure-ftpd/sbin/pure-ftpd",
        version_args: &["--help"],
        test_cmd: None,
        config: Some("/www/server/pure-ftpd/etc/pure-ftpd.conf"),
    },
    Component {
        id: "pure-ftpd",
        name: "Pure-FTPd",
        kind: "ftp",
        unit: Some("pure-ftpd"),
        version_cmd: "/usr/sbin/pure-ftpd",
        version_args: &["--help"],
        test_cmd: None,
        // The package keeps one small file per option next to this one.
        config: Some("/etc/pure-ftpd/pure-ftpd.conf"),
    },
    Component {
        id: "docker",
        name: "Docker",
        kind: "container",
        unit: Some("docker"),
        version_cmd: "docker",
        version_args: &["--version"],
        test_cmd: None,
        config: Some("/etc/docker/daemon.json"),
    },
    Component {
        id: "ssh",
        name: "OpenSSH",
        kind: "security",
        unit: Some("ssh"),
        version_cmd: "ssh",
        version_args: &["-V"],
        test_cmd: Some(("sshd", &["-t"])),
        config: Some("/etc/ssh/sshd_config"),
    },
    Component {
        id: "fail2ban",
        name: "Fail2Ban",
        kind: "security",
        unit: Some("fail2ban"),
        version_cmd: "fail2ban-client",
        version_args: &["--version"],
        test_cmd: Some(("fail2ban-client", &["-t"])),
        config: Some("/etc/fail2ban/jail.d/nginx-hardening.local"),
    },
    Component {
        id: "ufw",
        name: "UFW",
        kind: "security",
        unit: None,
        version_cmd: "ufw",
        version_args: &["--version"],
        test_cmd: None,
        config: Some("/etc/ufw/ufw.conf"),
    },
    Component {
        id: "rspanel",
        name: "RSPanel",
        kind: "panel",
        unit: Some("rspanel"),
        version_cmd: "rspanel",
        version_args: &["version"],
        test_cmd: None,
        config: Some("/etc/rspanel/rspanel.toml"),
    },
];

pub fn component(id: &str) -> Option<&'static Component> {
    components().into_iter().find(|c| c.id == id)
}

/// One entry per component. Nginx and Pure-FTPd are listed for aaPanel's build
/// and for the package: the one that is installed counts. Runtimes and builds
/// of aaPanel that are not there are left out.
fn components() -> Vec<&'static Component> {
    pick(|p| std::path::Path::new(p).exists())
}

fn pick(exists: impl Fn(&str) -> bool) -> Vec<&'static Component> {
    let mut out: Vec<&'static Component> = Vec::new();
    for c in COMPONENTS {
        let there = !c.version_cmd.starts_with('/') || exists(c.version_cmd);
        if !there && (c.kind == "runtime" || c.version_cmd.starts_with("/www/")) || out.iter().any(|o| o.id == c.id) {
            continue;
        }
        out.push(c);
    }
    out
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
}

async fn run_component(c: &Component) -> Option<String> {
    let out = crate::model::cmd::run(c.version_cmd, c.version_args, T).await.ok()?;
    if !out.success && out.stdout.trim().is_empty() && out.stderr.trim().is_empty() {
        return None;
    }
    let text = if out.stdout.trim().is_empty() { &out.stderr } else { &out.stdout };
    let line = first_line(text);
    if line.is_empty() {
        None
    } else {
        Some(short_version(&line))
    }
}

/// The version page shows one compact number, not the whole build banner.
/// "nginx version: nginx/1.30.4" -> "1.30.4", "OpenSSH_9.6p1 Ubuntu..." ->
/// "9.6p1", "Docker version 29.1.3, build ..." -> "29.1.3",
/// "PHP 8.4.27 (cli) ..." -> "8.4.27", "mariadb Ver 15.1 Distrib 10.11.14-..." ->
/// "10.11.14-MariaDB", "psql (PostgreSQL) 16.16 (...)" -> "16.16".
fn short_version(line: &str) -> String {
    let line = line.trim();
    let nums = |s: &str| -> Option<String> {
        s.split(|c: char| c.is_whitespace() || c == ',' || c == ';')
            .find(|t| t.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false))
            .map(|t| t.trim_matches(|c: char| c == '(' || c == ')').to_string())
    };
    if line.starts_with("mariadb") {
        // "mariadb  Ver 15.1 Distrib 10.11.14-MariaDB, for ..."
        if let Some(idx) = line.find("Distrib ") {
            let rest = &line[idx + "Distrib ".len()..];
            if let Some(v) = rest.split_whitespace().next() {
                return v.trim_end_matches(',').to_string();
            }
        }
    }
    if let Some(rest) = line.strip_prefix("nginx version: ") {
        // "nginx/1.30.4" -> "nginx 1.30.4"
        return rest.replacen('/', " ", 1);
    }
    if let Some(rest) = line.strip_prefix("PHP ") {
        if let Some(v) = rest.split_whitespace().next() {
            return v.to_string();
        }
    }
    if let Some(rest) = line.strip_prefix("psql ") {
        if let Some(v) = nums(rest) {
            return v;
        }
    }
    if let Some(rest) = line.strip_prefix("OpenSSH_") {
        if let Some(v) = rest.split_whitespace().next() {
            return v.to_string();
        }
    }
    if let Some(rest) = line.strip_prefix("Docker version ") {
        if let Some(v) = nums(rest) {
            return v;
        }
    }
    if let Some(rest) = line.strip_prefix("docker ") {
        // "--version" prints "Docker version ...", fall through otherwise
        return nums(rest).unwrap_or_else(|| line.to_string());
    }
    if let Some(rest) = line.strip_prefix("Fail2Ban ") {
        if let Some(v) = rest.split_whitespace().next() {
            return v.to_string();
        }
    }
    if let Some(rest) = line.strip_prefix("ufw ") {
        if let Some(v) = rest.split_whitespace().next() {
            return v.to_string();
        }
    }
    if let Some(rest) = line.strip_prefix("pure-ftpd ") {
        if let Some(v) = rest.split_whitespace().next() {
            return v.trim_start_matches('v').to_string();
        }
    }
    if let Some(rest) = line.strip_prefix("rspanel ") {
        if let Some(v) = rest.split_whitespace().next() {
            return v.to_string();
        }
    }
    line.chars().take(48).collect()
}

async fn unit_state(unit: &str) -> Value {
    let out = crate::model::cmd::run(
        "systemctl",
        &[
            "show",
            unit,
            "--no-pager",
            "--timestamp=unix",
            "--property=ActiveState,SubState,UnitFileState,ActiveEnterTimestamp,MemoryCurrent,CanReload,TriggeredBy,Description",
        ],
        T,
    )
    .await;
    let Ok(o) = out else {
        return json!({ "exists": false });
    };
    if !o.success {
        return json!({ "exists": false });
    }
    let mut active = String::new();
    let mut sub = String::new();
    let mut file_state = String::new();
    let mut since: Option<i64> = None;
    let mut memory: Option<u64> = None;
    let mut can_reload = false;
    let mut triggered_by = String::new();
    let mut description = String::new();
    for line in o.stdout.lines() {
        if let Some(v) = line.strip_prefix("ActiveState=") {
            active = v.into();
        } else if let Some(v) = line.strip_prefix("SubState=") {
            sub = v.into();
        } else if let Some(v) = line.strip_prefix("UnitFileState=") {
            file_state = v.into();
        } else if let Some(v) = line.strip_prefix("ActiveEnterTimestamp=") {
            since = v.trim().strip_prefix('@').and_then(|n| n.parse::<i64>().ok());
        } else if let Some(v) = line.strip_prefix("MemoryCurrent=") {
            memory = v.parse::<u64>().ok();
        } else if let Some(v) = line.strip_prefix("CanReload=") {
            can_reload = v.trim() == "yes";
        } else if let Some(v) = line.strip_prefix("TriggeredBy=") {
            triggered_by = v.trim().into();
        } else if let Some(v) = line.strip_prefix("Description=") {
            description = v.into();
        }
    }
    let mut is_active = active == "active";
    // Socket-activated units (sshd on Ubuntu 24.04) report the service unit as
    // inactive while the socket is listening.
    if !is_active && !triggered_by.is_empty() {
        for trigger in triggered_by.split_whitespace() {
            if let Ok(r) =
                crate::model::cmd::run("systemctl", &["is-active", trigger], T).await
            {
                if r.stdout.trim() == "active" {
                    is_active = true;
                    break;
                }
            }
        }
    }
    let enabled = crate::model::cmd::run("systemctl", &["is-enabled", unit], T)
        .await
        .map(|r| r.stdout.trim() == "enabled")
        .unwrap_or(false);
    json!({
        "exists": true,
        "active": is_active,
        "state": format!("{active} ({sub})"),
        "enabled": enabled || file_state == "enabled",
        "since": since,
        "memory_bytes": memory,
        "can_reload": can_reload,
        "description": description,
    })
}

pub async fn list(state: &State) -> Res<Vec<Value>> {
    let _ = state;
    let mut out = Vec::new();
    for c in components() {
        let installed = run_component(c).await.is_some();
        let mut entry = json!({
            "id": c.id,
            "name": c.name,
            "kind": c.kind,
            "installed": installed,
            "unit": c.unit,
            "version": Value::Null,
            "config": c.config,
            "has_test": c.test_cmd.is_some(),
            "service": Value::Null,
        });
        if installed {
            entry["version"] = json!(run_component(c).await);
        }
        if let Some(unit) = c.unit {
            entry["service"] = unit_state(unit).await;
        } else if c.id == "ufw" {
            let (exists, active) = crate::model::firewall::active().await;
            entry["service"] = json!({ "exists": exists, "active": active, "state": if active { "active (ufw)" } else { "inactive (ufw)" } });
        }
        out.push(entry);
    }
    Ok(out)
}

pub async fn detail(state: &State, id: &str) -> Res<Value> {
    let c = component(id)
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "unknown component"))?;
    let version = run_component(c).await;
    let service = match c.unit {
        Some(u) => unit_state(u).await,
        None => json!({ "exists": false }),
    };
    // Readable config file metadata (without exposing the content here).
    let config_info = match c.config {
        Some(path) => {
            let meta = tokio::fs::metadata(path).await.ok();
            json!({
                "path": path,
                "exists": meta.is_some(),
                "size": meta.as_ref().map(|m| m.len()),
            })
        }
        None => Value::Null,
    };
    let _ = state;
    Ok(json!({
        "id": c.id,
        "name": c.name,
        "kind": c.kind,
        "installed": version.is_some(),
        "version": version,
        "unit": c.unit,
        "service": service,
        "config": config_info,
        "has_test": c.test_cmd.is_some(),
    }))
}

/// Run `nginx -t` / `php-fpm -t` / `sshd -t` / `fail2ban-client -t` and return
/// the combined output plus a boolean. Components without a test report
/// `supported: false`.
pub async fn test_config(id: &str) -> Res<Value> {
    let c = component(id)
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "unknown component"))?;
    let Some((cmd, args)) = c.test_cmd else {
        return Ok(json!({ "supported": false, "ok": false, "output": "No config test for this component." }));
    };
    let out = crate::model::cmd::run(cmd, args, T).await?;
    let combined = format!("{}{}", out.stdout, out.stderr);
    Ok(json!({
        "supported": true,
        "ok": out.success,
        "output": combined.trim(),
    }))
}

/// Whitelist of actions per component: systemd verbs plus enable/disable.
/// UFW has no unit; its "reload"/"enable"/"disable" map to `ufw` commands.
pub async fn action(state: &State, id: &str, action: &str) -> Res<Value> {
    let c = component(id)
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "unknown component"))?;
    let act = action.trim().to_lowercase();
    if !matches!(
        act.as_str(),
        "start" | "stop" | "restart" | "reload" | "enable" | "disable"
    ) {
        return Err(AppError::bad("unsupported action"));
    }
    if id == "ufw" {
        let (sub, args): (&str, Vec<&str>) = match act.as_str() {
            "enable" => ("enable", vec!["--force", "enable"]),
            "disable" => ("disable", vec!["--force", "disable"]),
            "reload" => ("reload", vec!["reload"]),
            "start" => ("enable", vec!["--force", "enable"]),
            "stop" => ("disable", vec!["--force", "disable"]),
            _ => return Err(AppError::bad("action not supported for UFW")),
        };
        let out = crate::model::cmd::run("ufw", &args, T).await?;
        if !out.success {
            return Err(AppError::new(
                StatusCode::BAD_GATEWAY,
                format!("ufw {sub}: {}", out.error_text()),
            ));
        }
        let _ = state;
        return Ok(json!({ "ok": true, "component": id, "action": sub }));
    }
    let Some(unit) = c.unit else {
        return Err(AppError::bad("component has no service unit"));
    };
    match act.as_str() {
        "enable" | "disable" => {
            let verb = act.as_str();
            let out = crate::model::cmd::run("systemctl", &[verb, unit], T).await?;
            if !out.success {
                return Err(AppError::new(
                    StatusCode::BAD_GATEWAY,
                    format!("systemctl {verb} {unit}: {}", out.error_text()),
                ));
            }
            return Ok(json!({ "ok": true, "component": id, "action": verb }));
        }
        "reload" => {
            // Fall back to restart when the unit has no reload verb.
            let out = crate::model::cmd::run("systemctl", &["reload", unit], T).await;
            let (verb, ok) = match out {
                Ok(o) if o.success => ("reload", true),
                _ => {
                    let o = crate::model::cmd::run("systemctl", &["restart", unit], T).await?;
                    if !o.success {
                        return Err(AppError::new(
                            StatusCode::BAD_GATEWAY,
                            format!("systemctl restart {unit}: {}", o.error_text()),
                        ));
                    }
                    ("restart", false)
                }
            };
            return Ok(json!({ "ok": true, "component": id, "action": if ok { verb } else { "reload->restart" } }));
        }
        _ => {}
    }
    let out = crate::model::cmd::run("systemctl", &[act.as_str(), unit], T).await?;
    if !out.success {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("systemctl {act} {unit}: {}", out.error_text()),
        ));
    }
    Ok(json!({ "ok": true, "component": id, "action": act }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_follow_what_is_installed() {
        let conf = |v: &[&'static Component], id: &str| v.iter().find(|c| c.id == id).and_then(|c| c.config);
        let old = pick(|p| p.starts_with("/www/"));
        assert_eq!(conf(&old, "nginx"), Some("/www/server/nginx/conf/nginx.conf"));
        assert!(conf(&old, "php-fpm-84").is_some() && conf(&old, "php8.4-fpm").is_none());
        let new = pick(|p| p.starts_with("/usr/") && !p.contains("php8.3"));
        assert_eq!(conf(&new, "nginx"), Some("/etc/nginx/nginx.conf"));
        assert_eq!(conf(&new, "pure-ftpd"), Some("/etc/pure-ftpd/pure-ftpd.conf"));
        assert!(conf(&new, "php-fpm-84").is_none() && conf(&new, "php8.4-fpm").is_some() && conf(&new, "php8.3-fpm").is_none());
        assert_eq!(new.iter().filter(|c| c.id == "nginx").count(), 1);
    }


    #[test]
    fn catalogue_is_unique_and_complete() {
        let shown = pick(|_| true);
        let mut ids: Vec<&str> = shown.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), shown.len());
        for c in COMPONENTS {
            assert!(!c.name.is_empty());
            assert!(!c.kind.is_empty());
            if c.unit.is_none() {
                assert_eq!(c.id, "ufw");
            }
        }
        assert!(component("nginx").is_some());
        assert!(component("does-not-exist").is_none());
    }

    #[test]
    fn first_line_picks_non_empty() {
        assert_eq!(first_line("\n\nhello\nworld"), "hello");
        assert_eq!(first_line("   "), "");
    }

    #[test]
    fn short_version_formats() {
        assert_eq!(short_version("nginx version: nginx/1.30.4"), "nginx 1.30.4");
        assert_eq!(short_version("PHP 8.4.27 (cli) (built: Oct 22 2026) (NTS)"), "8.4.27");
        assert_eq!(short_version("mariadb  Ver 15.1 Distrib 10.11.14-MariaDB, for debian-linux-gnu"), "10.11.14-MariaDB");
        assert_eq!(short_version("psql (PostgreSQL) 16.16 (Ubuntu 16.16-0ubuntu0.24.04.1)"), "16.16");
        assert_eq!(short_version("OpenSSH_9.6p1 Ubuntu-3ubuntu13.20, OpenSSL 3.0.13"), "9.6p1");
        assert_eq!(short_version("Docker version 29.1.3, build 29.1.3-0ubuntu3~24.04.2"), "29.1.3");
        assert_eq!(short_version("Fail2Ban v1.0.2"), "v1.0.2");
        assert_eq!(short_version("ufw 0.36.2"), "0.36.2");
        assert_eq!(short_version("rspanel 0.2.0"), "0.2.0");
        assert_eq!(short_version("pure-ftpd v1.0.49 [privsep]"), "1.0.49");
    }
}
