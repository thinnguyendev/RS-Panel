//! `authorized_keys` management for local login accounts. Changes run as the
//! target user, so a hostile symlink in a home directory gains nothing.

use std::time::Duration;

use serde_json::{json, Value};

use crate::model::cmd;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(20);
const TYPES: &[&str] = &[
    "ssh-ed25519", "ssh-rsa", "ecdsa-sha2-nistp256", "ecdsa-sha2-nistp384", "ecdsa-sha2-nistp521",
    "sk-ssh-ed25519@openssh.com", "sk-ecdsa-sha2-nistp256@openssh.com",
];

pub async fn login_accounts() -> Res<Vec<(String, String)>> {
    let v = crate::model::security::accounts().await?;
    Ok(v["accounts"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|u| Some((u["username"].as_str()?.to_string(), u["home"].as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default())
}

/// Split an authorized_keys line into (type, base64, comment), skipping any
/// leading options.
fn parse_key(line: &str) -> Option<(String, String, String)> {
    let f: Vec<&str> = line.split_whitespace().collect();
    let i = f.iter().position(|w| TYPES.contains(w))?;
    let blob = f.get(i + 1)?;
    let raw = data_encoding::BASE64.decode(blob.as_bytes()).ok()?;
    // The blob starts with a length-prefixed copy of the key type.
    let n = u32::from_be_bytes(raw.get(..4)?.try_into().ok()?) as usize;
    (raw.get(4..4 + n)? == f[i].as_bytes()).then(|| (f[i].into(), blob.to_string(), f[i + 2..].join(" ")))
}

async fn fingerprint(kind: &str, blob: &str) -> Option<String> {
    let out = cmd::run_input("ssh-keygen", &["-lf", "-"], &format!("{kind} {blob}\n"), T).await.ok()?;
    out.stdout.split_whitespace().nth(1).map(str::to_string)
}

pub async fn list() -> Res<Value> {
    let mut accounts = Vec::new();
    for (user, home) in login_accounts().await? {
        let text = tokio::fs::read_to_string(format!("{home}/.ssh/authorized_keys")).await.unwrap_or_default();
        let mut keys = Vec::new();
        for line in text.lines() {
            if let Some((kind, blob, comment)) = parse_key(line) {
                keys.push(json!({
                    "type": kind, "comment": comment, "blob": blob,
                    "fingerprint": fingerprint(&kind, &blob).await,
                }));
            }
        }
        accounts.push(json!({ "user": user, "home": home, "keys": keys }));
    }
    Ok(json!({ "accounts": accounts }))
}

async fn run_as(user: &str, script: &str, arg: &str) -> Res<()> {
    if !login_accounts().await?.iter().any(|(u, _)| u == user) {
        return Err(AppError::new(axum::http::StatusCode::NOT_FOUND, "account not found"));
    }
    let uid = format!("User={user}");
    cmd::run_ok(
        "systemd-run",
        &["--wait", "--collect", "--pipe", "--quiet", "-p", "Type=oneshot", "-p", &uid, "/bin/sh", "-c", script, "sh", arg],
        T,
    )
    .await?;
    Ok(())
}

pub async fn add(user: &str, key: &str) -> Res<()> {
    let key = key.trim();
    if key.contains(['\n', '\r']) {
        return Err(AppError::bad("add one key at a time"));
    }
    let (kind, blob, comment) = parse_key(key)
        .filter(|(k, _, _)| key.starts_with(k.as_str()))
        .ok_or_else(|| AppError::bad("not a valid OpenSSH public key (paste the contents of a .pub file)"))?;
    let comment: String = comment
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '-' | '_' | ' '))
        .take(100)
        .collect();
    run_as(
        user,
        "set -e; umask 077; mkdir -p ~/.ssh; f=~/.ssh/authorized_keys; touch \"$f\"; b=$(printf %s \"$1\" | cut -d' ' -f2); if grep -qF -- \"$b\" \"$f\"; then echo 'this key is already authorized' >&2; exit 1; fi; if [ -s \"$f\" ] && [ -n \"$(tail -c1 \"$f\")\" ]; then echo >> \"$f\"; fi; printf '%s\\n' \"$1\" >> \"$f\"",
        format!("{kind} {blob} {comment}").trim(),
    )
    .await
}

pub async fn remove(user: &str, blob: &str) -> Res<()> {
    if blob.len() < 40 || !blob.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')) {
        return Err(AppError::bad("invalid key"));
    }
    run_as(
        user,
        "f=~/.ssh/authorized_keys; t=\"$f.rspanel\"; umask 077; grep -vF -- \"$1\" \"$f\" > \"$t\"; [ $? -le 1 ] || exit 1; cat \"$t\" > \"$f\" && rm -f \"$t\"",
        blob,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const ED: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    #[test]
    fn key_parsing() {
        let k = parse_key(&format!("ssh-ed25519 {ED} me@laptop")).unwrap();
        assert_eq!((k.0.as_str(), k.2.as_str()), ("ssh-ed25519", "me@laptop"));
        assert!(parse_key(&format!("command=\"x\" ssh-ed25519 {ED}")).is_some());
        assert!(parse_key(&format!("ssh-rsa {ED}")).is_none());
        assert!(parse_key("ssh-ed25519 notbase64").is_none());
        assert!(parse_key("# comment").is_none());
    }
}
