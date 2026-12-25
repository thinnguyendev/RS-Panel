//! DNS tools for the panel: record lookups, propagation checks across public
//! resolvers, per-site DNS health for hosted domains (A/AAAA, MX, NS, SPF,
//! DMARC) and the host's own `/etc/hosts` and resolver configuration.
//! All lookups shell out to `dig` so they do not depend on the resolver
//! library and return the same answers an operator sees in a terminal.

use std::time::Duration;

use serde_json::{json, Value};

use crate::model::cmd;
use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(15);

/// Record types we allow through the lookup endpoint. Anything else is
/// refused so the type cannot inject extra `dig` arguments.
const TYPES: &[&str] = &[
    "A", "AAAA", "CNAME", "MX", "NS", "TXT", "SOA", "PTR", "SRV", "CAA", "ANY",
];

pub fn valid_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && n.len() <= 253
        && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !n.starts_with('-')
        && !n.starts_with('.')
        && !n.contains("..")
}

pub fn valid_type(ty: &str) -> bool {
    let t = ty.trim().to_ascii_uppercase();
    TYPES.contains(&t.as_str())
}

/// Look up `name` `ty` against an optional resolver. Returns the answer rows
/// as plain text plus the TTL/type/value split out for the UI.
pub async fn lookup(state: &State, name: &str, ty: &str, server: Option<&str>) -> Res<Value> {
    let _ = state;
    if !valid_name(name) {
        return Err(AppError::bad("invalid domain name"));
    }
    let ty = ty.trim().to_ascii_uppercase();
    if !valid_type(&ty) {
        return Err(AppError::bad("unsupported record type"));
    }
    let mut args: Vec<String> = vec!["+noall".into(), "+answer".into(), "+authority".into()];
    if let Some(s) = server.map(str::trim).filter(|s| !s.is_empty()) {
        // A resolver is an IP address; refusing names avoids any ambiguity.
        if s.parse::<std::net::IpAddr>().is_err() {
            return Err(AppError::bad("resolver must be an IP address"));
        }
        args.push(format!("@{s}"));
    }
    args.push(name.trim().to_string());
    args.push(ty.clone());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = cmd::run("dig", &refs, T).await?;
    let mut records = Vec::new();
    for line in out.stdout.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        // "example.com.  300  IN  A  93.184.216.34"
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 5 {
            records.push(json!({
                "name": parts[0],
                "ttl": parts[1].parse::<u64>().ok(),
                "class": parts[2],
                "type": parts[3],
                "value": parts[4..].join(" "),
            }));
        }
    }
    let short = cmd::run("dig", &["+short", name.trim(), ty.as_str()], T).await
        .map(|o| o.stdout.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect::<Vec<_>>())
        .unwrap_or_default();
    Ok(json!({
        "name": name.trim(),
        "type": ty,
        "server": server.unwrap_or("system"),
        "records": records,
        "short": short,
        "status": if short.is_empty() { "empty" } else { "found" },
    }))
}

/// Resolve a record against several public resolvers to show propagation.
pub async fn propagate(name: &str, ty: &str) -> Res<Value> {
    if !valid_name(name) {
        return Err(AppError::bad("invalid domain name"));
    }
    let ty = ty.trim().to_ascii_uppercase();
    if !valid_type(&ty) {
        return Err(AppError::bad("unsupported record type"));
    }
    let resolvers = [
        ("Cloudflare", "1.1.1.1"),
        ("Google", "8.8.8.8"),
        ("Quad9", "9.9.9.9"),
        ("OpenDNS", "208.67.222.222"),
    ];
    let mut out = Vec::new();
    for (label, ip) in resolvers {
        let r = cmd::run("dig", &["+short", &format!("@{ip}"), name.trim(), &ty], T).await;
        let values = r
            .as_ref()
            .map(|o| o.stdout.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect::<Vec<_>>())
            .unwrap_or_default();
        out.push(json!({
            "resolver": label,
            "ip": ip,
            "values": values,
            "ok": !values.is_empty(),
            "error": r.err().map(|e| e.msg),
        }));
    }
    let baseline = out.first().and_then(|r| r["values"].as_array().cloned()).unwrap_or_default();
    for row in out.iter_mut() {
        let same = row["values"].as_array().map(|v| *v == baseline).unwrap_or(false);
        row["consistent"] = json!(same);
    }
    Ok(json!({ "name": name.trim(), "type": ty, "resolvers": out }))
}

/// DNS health for every given domain: the key records the web/mail stack
/// needs, shown as compact checks.
pub async fn check_domains(domains: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    for d in domains {
        if !valid_name(d) {
            continue;
        }
        let mut checks = Vec::new();
        let a = cmd::run("dig", &["+short", d, "A"], T).await.map(|o| o.stdout.trim().to_string()).unwrap_or_default();
        let aaaa = cmd::run("dig", &["+short", d, "AAAA"], T).await.map(|o| o.stdout.trim().to_string()).unwrap_or_default();
        checks.push(json!({
            "key": "a", "label": "A record",
            "ok": !a.is_empty(), "value": if a.is_empty() { "missing".to_string() } else { a.lines().map(str::trim).collect::<Vec<_>>().join(", ") },
        }));
        checks.push(json!({ "key": "aaaa", "label": "AAAA record", "ok": true, "value": if aaaa.is_empty() { "none".to_string() } else { aaaa.lines().map(str::trim).collect::<Vec<_>>().join(", ") } }));
        let mx = cmd::run("dig", &["+short", d, "MX"], T).await.map(|o| o.stdout.trim().to_string()).unwrap_or_default();
        checks.push(json!({ "key": "mx", "label": "MX record", "ok": !mx.is_empty(), "value": if mx.is_empty() { "none".to_string() } else { mx.lines().map(str::trim).collect::<Vec<_>>().join(", ") } }));
        let ns = cmd::run("dig", &["+short", d, "NS"], T).await.map(|o| o.stdout.trim().to_string()).unwrap_or_default();
        checks.push(json!({ "key": "ns", "label": "NS record", "ok": !ns.is_empty(), "value": if ns.is_empty() { "missing".to_string() } else { ns.lines().map(str::trim).collect::<Vec<_>>().join(", ") } }));
        let txt = cmd::run("dig", &["+short", d, "TXT"], T).await.map(|o| o.stdout.to_string()).unwrap_or_default();
        let has_spf = txt.to_lowercase().contains("v=spf1");
        checks.push(json!({ "key": "spf", "label": "SPF", "ok": has_spf, "value": if has_spf { "present" } else { "missing" } }));
        let dmarc = cmd::run("dig", &["+short", &format!("_dmarc.{d}"), "TXT"], T).await.map(|o| o.stdout.to_string()).unwrap_or_default();
        let has_dmarc = dmarc.to_lowercase().contains("v=dmarc1");
        checks.push(json!({ "key": "dmarc", "label": "DMARC", "ok": has_dmarc, "value": if has_dmarc { "present" } else { "missing" } }));
        let hostname = sysinfo::System::host_name().unwrap_or_default();
        out.push(json!({
            "domain": d,
            "hostname": hostname,
            "checks": checks,
        }));
    }
    out
}

/// The host's `/etc/hosts` entries and resolver configuration.
pub async fn host_config(state: &State) -> Res<Value> {
    let hosts = tokio::fs::read_to_string("/etc/hosts").await.unwrap_or_default();
    let mut entries = Vec::new();
    for line in hosts.lines() {
        let l = line.split('#').next().unwrap_or("").trim();
        if l.is_empty() {
            continue;
        }
        let parts: Vec<&str> = l.split_whitespace().collect();
        if parts.len() >= 2 {
            entries.push(json!({ "ip": parts[0], "names": parts[1..] }));
        }
    }
    let resolv = tokio::fs::read_to_string("/etc/resolv.conf").await.unwrap_or_default();
    let nameservers: Vec<String> = resolv
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
        .filter(|l| l.contains('.'))
        .collect();
    let hosts_path = "/etc/hosts";
    let _ = state;
    Ok(json!({
        "hosts": entries,
        "hosts_path": hosts_path,
        "resolv": resolv,
        "nameservers": nameservers,
        "hostname": sysinfo::System::host_name().unwrap_or_default(),
    }))
}

/// Append `/etc/hosts` entries through the privileged helper (the panel's
/// `/etc` is read-only under systemd). Only `ip name [name...]` lines.
pub async fn hosts_add(state: &State, ip: &str, names: &str) -> Res<Value> {
    if ip.trim().parse::<std::net::IpAddr>().is_err() {
        return Err(AppError::bad("invalid IP address"));
    }
    let names: Vec<&str> = names.split_whitespace().collect();
    if names.is_empty() {
        return Err(AppError::bad("give at least one hostname"));
    }
    if names.iter().any(|n| !valid_name(n)) {
        return Err(AppError::bad("invalid hostname"));
    }
    let original = tokio::fs::read_to_string("/etc/hosts").await.unwrap_or_default();
    let line = format!("{} {}", ip.trim(), names.join(" "));
    if original.lines().any(|l| l.trim() == line) {
        return Ok(json!({ "ok": true, "added": false }));
    }
    let mut content = original;
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(&line);
    content.push('\n');
    crate::model::mail::write_system_file(state, "hosts", &content, "/etc/hosts", 0o644, false).await?;
    Ok(json!({ "ok": true, "added": true, "line": line }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_types_validate() {
        assert!(valid_name("example.com"));
        assert!(valid_name("_dmarc.example.com"));
        assert!(valid_name("sub-1.example.co.uk"));
        assert!(!valid_name(""));
        assert!(!valid_name("a b"));
        assert!(!valid_name("a..b"));
        assert!(!valid_name("../etc"));
        assert!(!valid_name("-bad.example"));
        assert!(valid_type("a"));
        assert!(valid_type("TXT"));
        assert!(!valid_type("ANY; rm -rf"));
        assert!(!valid_type("AXFR"));
    }
}
