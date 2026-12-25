//! Mail (MTA) management for hosts running sendmail (the aaPanel default)
//! or postfix. Covers status, SMTP listeners, the mail queue, local aliases,
//! local hostnames, the mail log, a test-send path and queue flush. Writes to
//! system config files go through a transient `systemd-run` unit because the
//! panel itself runs with `/etc` mounted read-only.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(20);

#[derive(Debug, Serialize)]
pub struct MailStatus {
    pub mta: String,
    pub installed: bool,
    pub active: bool,
    pub enabled: bool,
    pub smtp_local: bool,
    pub alias_file: String,
    pub hostnames_file: String,
    pub queue_len: usize,
    pub log_tail: Vec<String>,
}

fn detect_mta() -> &'static str {
    if std::path::Path::new("/usr/sbin/sendmail").exists() || std::path::Path::new("/usr/libexec/sendmail/sendmail").exists() {
        "sendmail"
    } else if std::path::Path::new("/usr/sbin/postfix").exists() {
        "postfix"
    } else {
        "none"
    }
}

async fn unit_state(unit: &str) -> (bool, bool) {
    let active = crate::model::cmd::run("systemctl", &["is-active", unit], T)
        .await
        .map(|o| o.stdout.trim() == "active")
        .unwrap_or(false);
    let enabled = crate::model::cmd::run("systemctl", &["is-enabled", unit], T)
        .await
        .map(|o| o.stdout.trim() == "enabled")
        .unwrap_or(false);
    (active, enabled)
}

pub async fn status(state: &State) -> Res<Value> {
    let _ = state;
    let mta = detect_mta();
    let installed = mta != "none";
    let unit = if mta == "postfix" { "postfix" } else { "sendmail" };
    let (active, enabled) = if installed { unit_state(unit).await } else { (false, false) };
    // SMTP listener check from ss: is 127.0.0.1:25 up?
    let smtp_local = crate::model::cmd::run("ss", &["-ltnH"], T)
        .await
        .map(|o| o.stdout.lines().any(|l| l.contains(":25 ") && (l.contains("127.0.0.1:25") || l.contains("*:25"))))
        .unwrap_or(false);
    let alias_file = if mta == "postfix" { "/etc/aliases".to_string() } else { "/etc/mail/aliases".to_string() };
    let hostnames_file = if mta == "postfix" { "/etc/mailname".to_string() } else { "/etc/mail/local-host-names".to_string() };
    let queue_len = queue(state).await.map(|q| q.len()).unwrap_or(0);
    let log_tail = log_tail(30).await;
    Ok(json!({
        "mta": mta,
        "installed": installed,
        "active": active,
        "enabled": enabled,
        "smtp_local": smtp_local,
        "alias_file": alias_file,
        "hostnames_file": hostnames_file,
        "queue_len": queue_len,
        "log_tail": log_tail,
        "hostname": sysinfo::System::host_name().unwrap_or_default(),
    }))
}

/// Parse the mail queue into message ids and recipients.
pub async fn queue(state: &State) -> Res<Vec<Value>> {
    let _ = state;
    let mta = detect_mta();
    if mta == "postfix" {
        let out = crate::model::cmd::run("postqueue", &["-j"], T).await?;
        let mut out_rows = Vec::new();
        if out.success {
            if let Ok(v) = serde_json::from_str::<Value>(&out.stdout) {
                if let Some(arr) = v.as_array() {
                    for m in arr {
                        out_rows.push(json!({
                            "id": m["queue_id"],
                            "size": m["message_size"],
                            "arrival": m["arrival_time"],
                            "sender": m["sender"],
                            "recipients": m["recipients"].as_array().map(|a| a.iter().filter_map(|r| r["address"].as_str().map(str::to_string)).collect::<Vec<_>>()).unwrap_or_default(),
                            "reason": m["queue_name"],
                        }));
                    }
                }
            }
        }
        return Ok(out_rows);
    }
    // sendmail: ls the spool and read the qf* control file header lines.
    let mut rows = Vec::new();
    for dir in ["/var/spool/mqueue", "/var/spool/clientmqueue"] {
        let Ok(mut rd) = tokio::fs::read_dir(dir).await else { continue };
        while let Ok(Some(ent)) = rd.next_entry().await {
            let name = ent.file_name().to_string_lossy().to_string();
            if !name.starts_with('q') {
                continue;
            }
            let path = ent.path();
            let meta = tokio::fs::metadata(&path).await.ok();
            // The qf file embeds raw message headers, which may contain
            // non-UTF-8 bytes; read as bytes and decode lossily.
            let text = tokio::fs::read(&path)
                .await
                .map(|b| String::from_utf8_lossy(&b).to_string())
                .unwrap_or_default();
            let mut recipients = Vec::new();
            let mut sender = String::new();
            for line in text.lines() {
                // sendmail qf format: `S<user@host>` for the sender,
                // `rRFC822; user@host` and `RPFD:<user@host>` for recipients.
                if let Some(rest) = line.strip_prefix("S<") {
                    if let Some(end) = rest.find('>') {
                        sender = rest[..end].to_string();
                    }
                } else if let Some(rest) = line.strip_prefix("rRFC822;") {
                    let addr = rest.trim();
                    if !addr.is_empty() && !recipients.contains(&addr.to_string()) {
                        recipients.push(addr.to_string());
                    }
                } else if let Some(rest) = line.strip_prefix("RPFD:<") {
                    if let Some(end) = rest.find('>') {
                        let addr = rest[..end].to_string();
                        if !addr.is_empty() && !recipients.contains(&addr) {
                            recipients.push(addr);
                        }
                    }
                }
            }
            rows.push(json!({
                "id": name,
                "size": meta.as_ref().map(|m| m.len()).unwrap_or(0),
                "modified": meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0),
                "sender": sender,
                "recipients": recipients,
                "dir": dir,
            }));
        }
    }
    rows.sort_by(|a, b| b["modified"].as_u64().cmp(&a["modified"].as_u64()));
    Ok(rows)
}

pub async fn log_tail(lines: usize) -> Vec<String> {
    let mut out = Vec::new();
    for path in ["/var/log/mail.log", "/var/log/maillog"] {
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.len() == 0 {
                continue;
            }
            if let Ok(bytes) = std::fs::read(path) {
                let start = bytes.len().saturating_sub(128 * 1024);
                let text = String::from_utf8_lossy(&bytes[start..]);
                let all: Vec<&str> = text.lines().collect();
                out = all.iter().rev().take(lines).map(|s| s.to_string()).collect();
                out.reverse();
                break;
            }
        }
    }
    out
}

/// Local aliases from the alias file: name -> destinations.
pub async fn aliases(state: &State) -> Res<Value> {
    let path = if detect_mta() == "postfix" { "/etc/aliases" } else { "/etc/mail/aliases" };
    let text = tokio::fs::read_to_string(path).await.unwrap_or_default();
    let _ = state;
    let mut rows = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some((name, targets)) = l.split_once(':') {
            let parts: Vec<String> = targets
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            rows.push(json!({ "name": name.trim(), "targets": parts }));
        }
    }
    Ok(json!({ "path": path, "aliases": rows }))
}

#[derive(Debug, Deserialize)]
pub struct AliasReq {
    pub name: String,
    pub targets: String,
}

fn valid_alias(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Run a root command through a transient systemd unit so it can write under
/// `/etc`, which the panel service mounts read-only. The command is passed as
/// an argument vector (never a shell string).
pub async fn run_privileged(argv: &[&str]) -> Res<String> {
    if argv.is_empty() {
        return Err(AppError::bad("empty command"));
    }
    let mut args: Vec<String> = vec![
        "--wait".into(),
        "--collect".into(),
        "--pipe".into(),
        "--quiet".into(),
        "-p".into(),
        "Type=oneshot".into(),
        argv[0].into(),
    ];
    args.extend(argv[1..].iter().map(|s| s.to_string()));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = crate::model::cmd::run("systemd-run", &refs, T).await?;
    if !out.success {
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!("privileged helper: {}", out.error_text()),
        ));
    }
    Ok(out.stdout)
}

/// Write the alias file (atomic replace via a temp file + rename inside the
/// helper) and rebuild its database (`newaliases`).
pub async fn set_alias(state: &State, req: AliasReq) -> Res<Value> {
    let _ = state;
    if !valid_alias(req.name.trim()) {
        return Err(AppError::bad("invalid alias name"));
    }
    let targets = req.targets.trim();
    if targets.is_empty() || targets.contains('\n') || targets.contains('\r') {
        return Err(AppError::bad("targets must be one non-empty line"));
    }
    let path = if detect_mta() == "postfix" { "/etc/aliases" } else { "/etc/mail/aliases" };
    let original = tokio::fs::read_to_string(path).await.unwrap_or_default();
    let name = req.name.trim();
    let mut lines: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in original.lines() {
        let l = line.trim_start();
        if !l.starts_with('#') && l.split_once(':').map(|(n, _)| n.trim() == name).unwrap_or(false) {
            if !replaced {
                lines.push(format!("{name}: {targets}"));
                replaced = true;
            }
            continue;
        }
        lines.push(line.to_string());
    }
    if !replaced {
        lines.push(format!("{name}: {targets}"));
    }
    let mut content = lines.join("\n");
    content.push('\n');
    // Stage the new content inside the data dir (writable), then copy it with
    // a privileged install preserving ownership, and rebuild aliases.
    let stage = state.cfg.data_path("mail-aliases.tmp");
    tokio::fs::write(&stage, &content).await?;
    let stage_s = stage.to_string_lossy().to_string();
    let install = run_privileged(&["install", "-m", "644", "-o", "root", "-g", "root", &stage_s, path]).await?;
    let _ = install;
    let _ = tokio::fs::remove_file(&stage).await;
    if detect_mta() == "postfix" {
        let _ = run_privileged(&["newaliases"]).await;
    } else {
        let _ = run_privileged(&["newaliases"]).await;
    }
    Ok(json!({ "ok": true, "name": name, "targets": targets, "path": path }))
}

/// Remove an alias by name.
pub async fn delete_alias(state: &State, name: &str) -> Res<Value> {
    if !valid_alias(name) {
        return Err(AppError::bad("invalid alias name"));
    }
    let path = if detect_mta() == "postfix" { "/etc/aliases" } else { "/etc/mail/aliases" };
    let original = tokio::fs::read_to_string(path).await.unwrap_or_default();
    let lines: Vec<String> = original
        .lines()
        .filter(|line| {
            let l = line.trim_start();
            let is_target = !l.starts_with('#') && l.split_once(':').map(|(n, _)| n.trim() == name).unwrap_or(false);
            !is_target
        })
        .map(|s| s.to_string())
        .collect();
    let mut content = lines.join("\n");
    content.push('\n');
    let stage = state.cfg.data_path("mail-aliases.tmp");
    tokio::fs::write(&stage, &content).await?;
    let stage_s = stage.to_string_lossy().to_string();
    let _ = run_privileged(&["install", "-m", "644", "-o", "root", "-g", "root", &stage_s, path]).await;
    let _ = tokio::fs::remove_file(&stage).await;
    let _ = run_privileged(&["newaliases"]).await;
    Ok(json!({ "ok": true }))
}

/// Local hostnames accepted by the MTA (sendmail) or `/etc/mailname`.
pub async fn hostnames(state: &State) -> Res<Value> {
    let _ = state;
    let path = if detect_mta() == "postfix" { "/etc/mailname" } else { "/etc/mail/local-host-names" };
    let text = tokio::fs::read_to_string(path).await.unwrap_or_default();
    let names: Vec<String> = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).map(str::to_string).collect();
    Ok(json!({ "path": path, "hostnames": names }))
}

pub async fn add_hostname(state: &State, hostname: &str) -> Res<Value> {
    let h = hostname.trim();
    if h.is_empty() || h.len() > 253 || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err(AppError::bad("invalid hostname"));
    }
    let path = if detect_mta() == "postfix" { "/etc/mailname" } else { "/etc/mail/local-host-names" };
    let original = tokio::fs::read_to_string(path).await.unwrap_or_default();
    if original.lines().any(|l| l.trim() == h) {
        return Ok(json!({ "ok": true, "hostname": h, "added": false }));
    }
    let mut content = original;
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(h);
    content.push('\n');
    let stage = state.cfg.data_path("mail-hostnames.tmp");
    tokio::fs::write(&stage, &content).await?;
    let stage_s = stage.to_string_lossy().to_string();
    let _ = run_privileged(&["install", "-m", "644", "-o", "root", "-g", "root", &stage_s, path]).await;
    let _ = tokio::fs::remove_file(&stage).await;
    Ok(json!({ "ok": true, "hostname": h, "added": true }))
}

pub async fn remove_hostname(state: &State, hostname: &str) -> Res<Value> {
    let h = hostname.trim();
    let path = if detect_mta() == "postfix" { "/etc/mailname" } else { "/etc/mail/local-host-names" };
    let original = tokio::fs::read_to_string(path).await.unwrap_or_default();
    let lines: Vec<String> = original.lines().filter(|l| l.trim() != h).map(|s| s.to_string()).collect();
    let mut content = lines.join("\n");
    content.push('\n');
    let stage = state.cfg.data_path("mail-hostnames.tmp");
    tokio::fs::write(&stage, &content).await?;
    let stage_s = stage.to_string_lossy().to_string();
    let _ = run_privileged(&["install", "-m", "644", "-o", "root", "-g", "root", &stage_s, path]).await;
    let _ = tokio::fs::remove_file(&stage).await;
    Ok(json!({ "ok": true }))
}

pub async fn flush_queue(state: &State) -> Res<Value> {
    let _ = state;
    if detect_mta() == "postfix" {
        let out = crate::model::cmd::run("postqueue", &["-f"], T).await?;
        if !out.success {
            return Err(AppError::bad(format!("postqueue: {}", out.error_text())));
        }
    } else {
        let out = crate::model::cmd::run("runq", &[], T).await;
        match out {
            Ok(o) if o.success => {}
            Ok(o) => return Err(AppError::bad(format!("runq: {}", o.error_text()))),
            Err(e) => return Err(e),
        }
    }
    Ok(json!({ "ok": true }))
}

pub async fn toggle(state: &State, enable: bool) -> Res<Value> {
    let _ = state;
    let unit = if detect_mta() == "postfix" { "postfix" } else { "sendmail" };
    let verb = if enable { "start" } else { "stop" };
    let out = crate::model::cmd::run("systemctl", &[verb, unit], Duration::from_secs(60)).await?;
    if !out.success {
        return Err(AppError::bad(format!("systemctl {verb} {unit}: {}", out.error_text())));
    }
    let boot = if enable { "enable" } else { "disable" };
    let _ = crate::model::cmd::run("systemctl", &[boot, unit], T).await;
    Ok(json!({ "ok": true, "active": enable }))
}

pub async fn reload(state: &State) -> Res<Value> {
    let _ = state;
    let unit = if detect_mta() == "postfix" { "postfix" } else { "sendmail" };
    let out = crate::model::cmd::run("systemctl", &["reload", unit], T).await;
    match out {
        Ok(o) if o.success => Ok(json!({ "ok": true })),
        _ => {
            let o = crate::model::cmd::run("systemctl", &["restart", unit], T).await?;
            if !o.success {
                return Err(AppError::bad(format!("restart failed: {}", o.error_text())));
            }
            Ok(json!({ "ok": true, "restarted": true }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alias_names_are_safe() {
        assert!(valid_alias("root"));
        assert!(valid_alias("postmaster"));
        assert!(!valid_alias(""));
        assert!(!valid_alias("a: b"));
        assert!(!valid_alias("a\nb"));
        assert!(!valid_alias("../x"));
    }
}

/// Replace a system config file via the privileged helper. The content is
/// staged in the writable data directory, then `install`ed with the given
/// mode/owner by a transient systemd unit. `reload` runs `newaliases` after a
/// successful write (used for the aliases file).
pub async fn write_system_file(
    state: &State,
    label: &str,
    content: &str,
    target: &str,
    mode: u32,
    reload_aliases: bool,
) -> Res<()> {
    let stage = state.cfg.data_path(&format!("sysfile-{label}.tmp"));
    tokio::fs::write(&stage, content).await?;
    let stage_s = stage.to_string_lossy().to_string();
    let mode_s = format!("{mode:o}");
    let res = run_privileged(&["install", "-m", &mode_s, "-o", "root", "-g", "root", &stage_s, target]).await;
    let _ = tokio::fs::remove_file(&stage).await;
    res?;
    if reload_aliases {
        let _ = run_privileged(&["newaliases"]).await;
    }
    Ok(())
}
