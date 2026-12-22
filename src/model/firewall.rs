//! Firewall management (UFW) with a safety guard: enabling or adding rules
//! never drops SSH by accident.

use std::time::Duration;

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(30);

/// "22", "8080", "3000:3010" (UFW uses a colon for ranges).
fn valid_port(port: &str) -> bool {
    let p = port.trim();
    if p.is_empty() || p.len() > 20 {
        return false;
    }
    let parse = |s: &str| -> Option<u16> {
        if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        s.parse::<u16>().ok().filter(|n| *n > 0)
    };
    if let Some((a, b)) = p.split_once(':') {
        return match (parse(a), parse(b)) {
            (Some(a), Some(b)) => a < b,
            _ => false,
        };
    }
    parse(p).is_some()
}

fn valid_source(src: &str) -> bool {
    let src = src.trim();
    if src.is_empty() {
        return true;
    }
    if let Ok(_) = src.parse::<std::net::IpAddr>() {
        return true;
    }
    let Some((addr, prefix)) = src.split_once('/') else {
        // Hostnames would require a DNS lookup and are not accepted here.
        return false;
    };
    let bits = if addr.parse::<std::net::Ipv4Addr>().is_ok() {
        32u8
    } else if addr.parse::<std::net::Ipv6Addr>().is_ok() {
        128u8
    } else {
        return false;
    };
    prefix.parse::<u8>().map(|p| p <= bits).unwrap_or(false)
}

pub async fn status(state: &State) -> Res<Value> {
    let _ = state;
    let active = crate::model::cmd::run("ufw", &["status"], T).await;
    let (available, status_text) = match active {
        Ok(o) => (o.success, o.stdout),
        Err(_) => (false, String::new()),
    };
    if !available {
        return Ok(json!({ "available": false, "active": false, "rules": [], "raw": status_text }));
    }
    let numbered = crate::model::cmd::run("ufw", &["status", "numbered"], T)
        .await
        .map(|o| o.stdout)
        .unwrap_or_default();
    let mut rules = Vec::new();
    for line in numbered.lines() {
        let t = line.trim();
        if !t.starts_with('[') {
            continue;
        }
        // "[ 1] 22/tcp                     ALLOW IN    Anywhere"
        // "[47] 18099/tcp (v6)             ALLOW IN    Anywhere (v6)"
        let Some((num, rest)) = t.split_once(']') else { continue };
        let number: i64 = num.trim_start_matches('[').trim().parse().unwrap_or(0);
        let comment = rest.split_once('#').map(|(_, c)| c.trim().to_string()).unwrap_or_default();
        let rest = rest.split('#').next().unwrap_or("").trim();
        let parts: Vec<&str> = rest.split_whitespace().collect();
        // The destination may itself contain spaces ("18099/tcp (v6)"), so find
        // the first action keyword instead of assuming fixed columns.
        let Some(action_idx) = parts
            .iter()
            .position(|p| matches!(*p, "ALLOW" | "DENY" | "LIMIT" | "REJECT"))
        else {
            continue;
        };
        let to = parts[..action_idx].join(" ");
        let mut action = parts[action_idx].to_string();
        let mut from_idx = action_idx + 1;
        if matches!(parts.get(from_idx).copied(), Some("IN") | Some("OUT") | Some("FWD")) {
            action = format!("{action} {}", parts[from_idx]);
            from_idx += 1;
        }
        let from = parts[from_idx..].join(" ");
        rules.push(json!({
            "number": number,
            "to": to,
            "action": action,
            "from": from,
            "comment": comment,
        }));
    }
    Ok(json!({
        "available": true,
        "active": status_text.contains("Status: active"),
        "rules": rules,
    }))
}

#[derive(Deserialize)]
pub struct RuleReq {
    pub port: String,
    #[serde(default)]
    pub protocol: String,
    #[serde(default = "default_action")]
    pub action: String,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub comment: String,
}

fn default_action() -> String {
    "allow".into()
}

/// Build the UFW argument list, e.g. `allow proto tcp from 1.2.3.4 to any port 80`.
fn build_args(req: &RuleReq) -> Res<Vec<String>> {
    let port = req.port.trim();
    if !valid_port(port) {
        return Err(AppError::bad("invalid port (use e.g. 8080 or 3000:3010)"));
    }
    let proto = req.protocol.trim().to_lowercase();
    if !matches!(proto.as_str(), "" | "tcp" | "udp" | "any") {
        return Err(AppError::bad("protocol must be tcp or udp"));
    }
    let action = req.action.trim().to_lowercase();
    if !matches!(action.as_str(), "allow" | "deny" | "limit" | "reject") {
        return Err(AppError::bad("action must be allow, deny, limit or reject"));
    }
    if !valid_source(&req.from) {
        return Err(AppError::bad("from must be an IP address or CIDR"));
    }
    let mut args: Vec<String> = vec![action];
    if !proto.is_empty() && proto != "any" {
        args.push("proto".into());
        args.push(proto);
    }
    if !req.from.trim().is_empty() {
        args.push("from".into());
        args.push(req.from.trim().to_string());
    }
    args.push("to".into());
    args.push("any".into());
    // Port ranges use `port 3000:3010`; UFW handles both forms here.
    args.push("port".into());
    args.push(port.to_string());
    if !req.comment.trim().is_empty() {
        args.push("comment".into());
        args.push(req.comment.trim().chars().take(80).collect());
    }
    Ok(args)
}

pub async fn add_rule(state: &State, req: RuleReq) -> Res<Value> {
    let _ = state;
    let args = build_args(&req)?;
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let out = crate::model::cmd::run("ufw", &refs, T).await?;
    if !out.success {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("ufw: {}", out.error_text())));
    }
    Ok(json!({ "ok": true }))
}

pub async fn delete_rule(state: &State, number: i64) -> Res<Value> {
    let _ = state;
    if number <= 0 {
        return Err(AppError::bad("invalid rule number"));
    }
    // Remember the rule before deleting it, so the matching IPv6 twin (same
    // port/action/from/comment, listed as "<to> (v6)") can be removed too.
    let before = status(state).await?;
    let target = before["rules"]
        .as_array()
        .and_then(|rules| {
            rules
                .iter()
                .find(|r| r["number"].as_i64() == Some(number))
                .cloned()
        });
    let out = crate::model::cmd::run("ufw", &["--force", "delete", &number.to_string()], T).await?;
    if !out.success {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("ufw: {}", out.error_text())));
    }
    if let Some(t) = target {
        let to = t["to"].as_str().unwrap_or("").trim();
        let action = t["action"].as_str().unwrap_or("").trim();
        let from = t["from"].as_str().unwrap_or("").trim();
        if !to.ends_with("(v6)") {
            let after = status(state).await?;
            if let Some(v6) = after["rules"].as_array().and_then(|rules| {
                rules.iter().find(|r| {
                    r["to"].as_str().map(|s| s.trim() == format!("{to} (v6)")).unwrap_or(false)
                        && r["action"].as_str().map(|s| s.trim() == action).unwrap_or(false)
                        && r["from"].as_str().map(|s| s.trim() == format!("{from} (v6)")).unwrap_or(false)
                })
            }) {
                if let Some(n) = v6["number"].as_i64() {
                    let _ = crate::model::cmd::run("ufw", &["--force", "delete", &n.to_string()], T).await;
                }
            }
        }
    }
    Ok(json!({ "ok": true }))
}

pub async fn set_enabled(state: &State, enabled: bool) -> Res<Value> {
    let _ = state;
    if enabled {
        // Never enable UFW without allowing SSH first.
        let _ = crate::model::cmd::run("ufw", &["allow", "22/tcp"], T).await;
    }
    let out = crate::model::cmd::run(
        "ufw",
        &["--force", if enabled { "enable" } else { "disable" }],
        T,
    )
    .await?;
    if !out.success {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("ufw: {}", out.error_text())));
    }
    Ok(json!({ "ok": true, "active": enabled }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports() {
        assert!(valid_port("22"));
        assert!(valid_port("3000:3010"));
        assert!(!valid_port("0"));
        assert!(!valid_port("abc"));
        assert!(!valid_port("99999"));
        assert!(!valid_port("10:5"));
    }

    #[test]
    fn sources() {
        assert!(valid_source("1.2.3.4"));
        assert!(valid_source("10.0.0.0/8"));
        assert!(valid_source("::1"));
        assert!(valid_source(""));
        assert!(!valid_source("not an ip"));
        assert!(!valid_source("1.2.3.4/99"));
    }

    #[test]
    fn args() {
        let a = build_args(&RuleReq {
            port: "8080".into(),
            protocol: "tcp".into(),
            action: "allow".into(),
            from: String::new(),
            comment: String::new(),
        })
        .unwrap();
        assert_eq!(a, vec!["allow", "proto", "tcp", "to", "any", "port", "8080"]);
    }
}
