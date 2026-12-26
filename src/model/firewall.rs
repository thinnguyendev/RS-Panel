//! Firewall management (UFW). Turning it on or changing what happens to
//! unlisted ports never closes SSH, the panel or the websites by accident.

use std::net::IpAddr;
use std::time::Duration;

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::{net, security};

const T: Duration = Duration::from_secs(30);
/// Rules are numbered, so two changes at once could hit the wrong one.
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// "22", "3000:3010" or a list such as "80,443" (UFW's own notation).
fn valid_port(port: &str) -> bool {
    let num = |s: &str| s.chars().all(|c| c.is_ascii_digit()).then(|| s.parse::<u16>().ok()).flatten().filter(|n| *n > 0);
    let parts: Vec<&str> = port.trim().split(',').collect();
    parts.len() <= 15 && parts.iter().all(|p| match p.split_once(':') {
        Some((a, b)) => matches!((num(a), num(b)), (Some(a), Some(b)) if a < b),
        None => num(p).is_some(),
    })
}

fn parse_rules(text: &str) -> Vec<Value> {
    let mut rules = Vec::new();
    for line in text.lines() {
        // "[ 1] 22/tcp                     ALLOW IN    Anywhere"
        // "[47] 18099/tcp (v6)             ALLOW IN    Anywhere (v6)"
        let Some((num, rest)) = line.trim().strip_prefix('[').and_then(|l| l.split_once(']')) else { continue };
        let number: i64 = num.trim().parse().unwrap_or(0);
        let (rest, comment) = rest.split_once('#').map_or((rest, ""), |(r, c)| (r, c.trim()));
        let parts: Vec<&str> = rest.split_whitespace().collect();
        // The destination may contain spaces, so look for the action.
        let Some(i) = parts.iter().position(|p| matches!(*p, "ALLOW" | "DENY" | "LIMIT" | "REJECT")) else { continue };
        let dir = parts.get(i + 1).copied().filter(|d| matches!(*d, "IN" | "OUT" | "FWD"));
        let mut from: Vec<&str> = parts[i + 1 + dir.is_some() as usize..].to_vec();
        let mut flags = Vec::new();
        while let Some(f) = from.last().copied().filter(|f| matches!(*f, "(out)" | "(log)" | "(log-all)" | "(log," | "out)")) {
            flags.push(f);
            from.pop();
        }
        rules.push(json!({
            "number": number, "to": parts[..i].join(" "), "action": dir.map_or(parts[i].to_string(), |d| format!("{} {d}", parts[i])),
            "from": from.join(" "), "comment": comment, "log": flags.iter().any(|f| f.contains("log")),
        }));
    }
    rules
}

/// Does an ALLOW rule for `to` open this TCP port to everyone?
fn opens(rule: &Value, port: u16) -> bool {
    let (to, from, action) = (rule["to"].as_str().unwrap_or(""), rule["from"].as_str().unwrap_or(""), rule["action"].as_str().unwrap_or(""));
    if !(action.starts_with("ALLOW") || action.starts_with("LIMIT")) || action.ends_with("OUT") || from.trim_end_matches(" (v6)") != "Anywhere" || to.contains(" on ") {
        return false;
    }
    let to = to.trim_end_matches(" (v6)");
    let (ports, proto) = to.split_once('/').unwrap_or((to, "tcp"));
    if proto != "tcp" {
        return false;
    }
    match ports {
        "Anywhere" => true,
        "OpenSSH" => port == 22,
        "Nginx Full" | "Apache Full" | "WWW Full" => port == 80 || port == 443,
        "Nginx HTTP" | "Apache" | "WWW" => port == 80,
        "Nginx HTTPS" | "Apache Secure" | "WWW Secure" => port == 443,
        p => p.split(',').any(|p| match p.split_once(':') {
            Some((a, b)) => a.parse::<u16>().is_ok_and(|a| a <= port) && b.parse::<u16>().is_ok_and(|b| port <= b),
            None => p.parse() == Ok(port),
        }),
    }
}

/// Ports that keep this server usable: SSH, the panel, accounts, websites.
async fn essentials(state: &State, listening: &Value) -> Vec<(u16, String)> {
    let mut v: Vec<(u16, String)> = security::ssh_ports().await.iter().filter_map(|p| Some((p.parse().ok()?, "SSH".into()))).collect();
    let own = state.cfg.bind.parse::<std::net::SocketAddr>().ok().filter(|a| !a.ip().is_loopback()).map(|a| a.port());
    let url = state.cfg.panel_url.as_deref().and_then(|u| reqwest::Url::parse(u).ok()).and_then(|u| u.port_or_known_default());
    v.extend(own.into_iter().chain(url).map(|p| (p, "RS Panel".into())));
    v.extend(state.db.accounts().unwrap_or_default().iter().filter_map(|a| Some((a.profile.port?, format!("Panel of {}", a.username)))));
    for (p, n) in [(80, "HTTP"), (443, "HTTPS")] {
        if public(listening).any(|l| l["port"] == p) {
            v.push((p, n.into()));
        }
    }
    let mut seen = std::collections::HashSet::new();
    v.retain(|(p, _)| seen.insert(*p));
    v
}
fn public(listening: &Value) -> impl Iterator<Item = &Value> {
    listening["ports"].as_array().into_iter().flatten().filter(|p| p["proto"].as_str().is_some_and(|x| x.starts_with("tcp")) && {
        let a = p["addr"].as_str().unwrap_or("").trim_matches(['[', ']']).to_string();
        !(a.starts_with("127.") || a == "::1" || a.starts_with("::ffff:127."))
    })
}

/// "Default: deny (incoming), allow (outgoing), disabled (routed)".
fn parse_defaults(verbose: &str) -> (String, String, String) {
    let line = verbose.lines().find_map(|l| l.strip_prefix("Default:")).unwrap_or("");
    let get = |k: &str| line.split(',').find(|p| p.contains(k)).and_then(|p| p.split_whitespace().next()).unwrap_or("").to_string();
    let log = verbose.lines().find_map(|l| l.strip_prefix("Logging:")).unwrap_or("").trim();
    let log = log.split(['(', ')']).nth(1).unwrap_or(if log.starts_with("on") { "low" } else { "off" });
    (get("incoming"), get("outgoing"), log.to_string())
}

/// Quick look for alerts and the overview.
pub async fn active() -> (bool, bool) {
    match crate::model::cmd::run("ufw", &["status"], T).await {
        Ok(o) if o.success => (true, o.stdout.contains("Status: active")),
        _ => (false, false),
    }
}

pub async fn status(state: &State) -> Res<Value> {
    let verbose = match crate::model::cmd::run("ufw", &["status", "verbose"], T).await {
        Ok(o) if o.success => o.stdout,
        _ => return Ok(json!({ "available": false, "active": false, "rules": [] })),
    };
    let on = verbose.contains("Status: active");
    let (numbered, added, listening) = tokio::join!(
        crate::model::cmd::run("ufw", &["status", "numbered"], T),
        crate::model::cmd::run("ufw", &["show", "added"], T),
        security::ports(),
    );
    let rules = parse_rules(&numbered.map(|o| o.stdout).unwrap_or_default());
    let listening = listening.unwrap_or(Value::Null);
    let (mut incoming, mut outgoing, logging) = parse_defaults(&verbose);
    if !on {
        // UFW does not print the policy while it is off.
        let file = std::fs::read_to_string("/etc/default/ufw").unwrap_or_default();
        let get = |k: &str| file.lines().find_map(|l| l.strip_prefix(k)).map(|v| match v.trim_matches(['=', '"', ' ']) { "ACCEPT" => "allow", "REJECT" => "reject", _ => "deny" }.to_string()).unwrap_or_default();
        (incoming, outgoing) = (get("DEFAULT_INPUT_POLICY"), get("DEFAULT_OUTPUT_POLICY"));
    }
    let need: Vec<Value> = essentials(state, &listening).await.into_iter().map(|(p, n)| json!({ "port": p, "label": n, "open": rules.iter().any(|r| opens(r, p)) })).collect();
    // Docker writes its own rules in front of UFW.
    let mut docker: Vec<u64> = public(&listening).filter(|p| p["process"].as_array().is_some_and(|x| x.iter().any(|x| x == "docker-proxy"))).filter_map(|p| p["port"].as_u64()).collect();
    docker.sort();
    docker.dedup();
    let added: Vec<String> = added.map(|o| o.stdout.lines().filter(|l| l.starts_with("ufw ")).map(str::to_string).collect()).unwrap_or_default();
    Ok(json!({
        "available": true, "active": on, "rules": rules, "incoming": incoming, "outgoing": outgoing, "logging": logging,
        "essentials": need, "docker_ports": docker, "added": if on { vec![] } else { added },
    }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct RuleReq {
    pub port: String,
    pub protocol: String,
    pub action: String,
    /// "in" or "out".
    pub direction: String,
    pub from: String,
    pub to: String,
    pub interface: String,
    pub comment: String,
    pub log: bool,
}

/// The UFW arguments, e.g. `allow in proto tcp from 1.2.3.4 to any port 80`.
fn build_args(r: &RuleReq, proto: &str) -> Res<Vec<String>> {
    let t = |s: &str| s.trim().to_lowercase();
    let (port, from, to, iface) = (r.port.trim(), t(&r.from), t(&r.to), r.interface.trim());
    if port.is_empty() && from.is_empty() && to.is_empty() {
        return Err(AppError::bad("enter a port or an address"));
    }
    if !port.is_empty() && !valid_port(port) {
        return Err(AppError::bad("invalid port (use 8080, a range such as 3000:3010 or a list such as 80,443)"));
    }
    let action = if r.action.is_empty() { "allow".into() } else { t(&r.action) };
    if !matches!(action.as_str(), "allow" | "deny" | "limit" | "reject") {
        return Err(AppError::bad("action must be allow, deny, limit or reject"));
    }
    let dir = if r.direction.is_empty() { "in".into() } else { t(&r.direction) };
    if !matches!(dir.as_str(), "in" | "out") {
        return Err(AppError::bad("direction must be in or out"));
    }
    if !(from.is_empty() || net::is_range(&from)) || !(to.is_empty() || net::is_range(&to)) {
        return Err(AppError::bad("enter an IP address or a network such as 203.0.113.0/24"));
    }
    if iface.len() > 15 || !iface.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) || iface.starts_with('-') {
        return Err(AppError::bad("invalid network interface"));
    }
    let mut a: Vec<String> = Vec::new();
    // The first match wins, so a block has to come before the ports it closes.
    if matches!(action.as_str(), "deny" | "reject") {
        a.push("prepend".into());
    }
    a.push(action);
    a.push(dir);
    if !iface.is_empty() {
        a.extend(["on".into(), iface.to_string()]);
    }
    if r.log {
        a.push("log".into());
    }
    if !proto.is_empty() {
        a.extend(["proto".into(), proto.to_string()]);
    }
    a.extend(["from".into(), if from.is_empty() { "any".into() } else { from }, "to".into(), if to.is_empty() { "any".into() } else { to }]);
    if !port.is_empty() {
        a.extend(["port".into(), port.to_string()]);
    }
    let note: String = r.comment.trim().chars().filter(|c| !c.is_control() && *c != '\'').take(80).collect();
    if !note.is_empty() {
        a.extend(["comment".into(), note]);
    }
    Ok(a)
}

async fn ufw(args: &[&str]) -> Res<String> {
    let out = crate::model::cmd::run("ufw", args, T).await?;
    if out.success {
        return Ok(out.stdout);
    }
    Err(AppError::new(StatusCode::BAD_GATEWAY, format!("ufw: {}", out.error_text().trim_start_matches("ERROR: "))))
}

/// A block must not hit the person who is adding it.
fn not_me(range: &str, me: Option<IpAddr>) -> Res<()> {
    if me.is_some_and(|ip| net::contains(range, ip)) {
        return Err(AppError::bad(format!("{range} includes your own address, so this would lock you out")));
    }
    Ok(())
}

pub async fn add_rule(r: &RuleReq, me: Option<IpAddr>) -> Res<Value> {
    let _g = ONE.lock().await;
    let blocks = matches!(r.action.trim(), "deny" | "reject") && r.direction.trim() != "out";
    if blocks && !r.from.trim().is_empty() {
        not_me(&r.from.trim().to_lowercase(), me)?;
    }
    let proto = r.protocol.trim().to_lowercase();
    let each: Vec<&str> = match proto.as_str() {
        "tcp" | "udp" => vec![&proto],
        // Ranges and lists need a protocol, so "both" becomes two rules.
        "" | "any" if r.port.contains([':', ',']) => vec!["tcp", "udp"],
        "" | "any" => vec![""],
        _ => return Err(AppError::bad("protocol must be tcp or udp")),
    };
    for p in each {
        let args = build_args(r, p)?;
        ufw(&args.iter().map(String::as_str).collect::<Vec<_>>()).await?;
    }
    Ok(json!({ "ok": true }))
}

/// Block several addresses at once.
pub async fn block(list: &[String], comment: &str, me: Option<IpAddr>) -> Res<Value> {
    let list: Vec<String> = list.iter().map(|a| a.trim().to_lowercase()).filter(|a| !a.is_empty()).collect();
    if list.is_empty() || list.len() > 100 {
        return Err(AppError::bad("enter between 1 and 100 addresses"));
    }
    for a in &list {
        if !net::is_range(a) {
            return Err(AppError::bad(format!("{a} is not an address or network")));
        }
        not_me(a, me)?;
        if let Ok(ip) = a.parse::<IpAddr>() {
            if crate::model::shield::CLOUDFLARE.iter().any(|n| net::contains(n, ip)) {
                return Err(AppError::bad(format!("{a} belongs to Cloudflare, so many of your visitors come through it. Turn on “Real addresses behind Cloudflare” to see and block the visitor instead")));
            }
            if ip.is_loopback() {
                return Err(AppError::bad(format!("{a} is this server itself")));
            }
        }
    }
    for a in &list {
        add_rule(&RuleReq { action: "deny".into(), from: a.clone(), comment: comment.into(), ..Default::default() }, me).await?;
    }
    Ok(json!({ "ok": true, "blocked": list.len() }))
}

fn same(a: &Value, b: &Value) -> bool {
    ["to", "action", "from"].iter().all(|k| a[*k] == b[*k])
}

/// Delete a rule. `expect` is the rule as the user saw it: numbers move when
/// somebody else changes the list.
pub async fn delete_rule(number: i64, expect: &Value) -> Res<Value> {
    let _g = ONE.lock().await;
    let list = async || Ok::<_, AppError>(parse_rules(&ufw(&["status", "numbered"]).await?));
    let rule = list().await?.into_iter().find(|r| r["number"] == number).filter(|r| same(r, expect));
    let Some(rule) = rule else {
        return Err(AppError::new(StatusCode::CONFLICT, "the rules have changed since this page was loaded; look again before you delete"));
    };
    ufw(&["--force", "delete", &number.to_string()]).await?;
    // The same rule for IPv6 is listed separately.
    let six = |k: &str| json!(format!("{} (v6)", rule[k].as_str().unwrap_or("")));
    let twin = json!({ "to": six("to"), "action": rule["action"], "from": six("from") });
    if let Some(n) = list().await?.iter().find(|r| same(r, &twin)).and_then(|r| r["number"].as_i64()) {
        ufw(&["--force", "delete", &n.to_string()]).await?;
    }
    Ok(json!({ "ok": true }))
}

/// Open what is needed to stay in, unless a rule already does.
async fn keep_access(state: &State) -> Res<Vec<String>> {
    let s = status(state).await?;
    let mut opened = Vec::new();
    for e in s["essentials"].as_array().into_iter().flatten() {
        let (port, label) = (e["port"].as_u64().unwrap_or(0), e["label"].as_str().unwrap_or(""));
        // While the firewall is off its rules cannot be read back; adding one twice is harmless.
        if e["open"] != true {
            ufw(&["allow", &format!("{port}/tcp"), "comment", &label.replace('\'', "")]).await?;
            opened.push(format!("{label} ({port})"));
        }
    }
    Ok(opened)
}

pub async fn set_enabled(state: &State, enabled: bool) -> Res<Value> {
    let _g = ONE.lock().await;
    let opened = if enabled { keep_access(state).await? } else { vec![] };
    ufw(&["--force", if enabled { "enable" } else { "disable" }]).await?;
    Ok(json!({ "ok": true, "active": enabled, "opened": opened }))
}

#[derive(Deserialize)]
pub struct PolicyReq {
    pub incoming: String,
    pub outgoing: String,
    pub logging: String,
}
pub async fn set_policy(state: &State, r: &PolicyReq) -> Res<Value> {
    let _g = ONE.lock().await;
    if ![&r.incoming, &r.outgoing].iter().all(|p| matches!(p.as_str(), "allow" | "deny" | "reject")) || !matches!(r.logging.as_str(), "off" | "low" | "medium" | "high" | "full") {
        return Err(AppError::bad("unknown policy"));
    }
    let opened = if r.incoming != "allow" { keep_access(state).await? } else { vec![] };
    // The policy lives in /etc/default/ufw, which the panel's own service may not write.
    for (policy, dir) in [(&r.incoming, "incoming"), (&r.outgoing, "outgoing")] {
        let out = crate::model::cmd::outside(&["ufw", "default", policy, dir], None, T).await?;
        if !out.success {
            return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("ufw: {}", out.error_text())));
        }
    }
    ufw(&["logging", &r.logging]).await?;
    Ok(json!({ "ok": true, "opened": opened }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports() {
        for p in ["22", "3000:3010", "80,443", "80,3000:3010"] { assert!(valid_port(p), "{p}"); }
        for p in ["0", "abc", "99999", "10:5", "", "80,", "80;", "+80"] { assert!(!valid_port(p), "{p}"); }
    }

    #[test]
    fn args() {
        let r = |r: RuleReq| build_args(&r, "tcp").map(|a| a.join(" "));
        assert_eq!(r(RuleReq { port: "8080".into(), ..Default::default() }).unwrap(), "allow in proto tcp from any to any port 8080");
        assert_eq!(r(RuleReq { action: "deny".into(), from: "203.0.113.0/24".into(), interface: "eth0".into(), log: true, comment: "it's\nbad".into(), ..Default::default() }).unwrap(), "prepend deny in on eth0 log proto tcp from 203.0.113.0/24 to any comment itsbad");
        assert_eq!(r(RuleReq { port: "25".into(), action: "reject".into(), direction: "out".into(), ..Default::default() }).unwrap(), "prepend reject out proto tcp from any to any port 25");
        assert!(r(RuleReq::default()).is_err());
        assert!(r(RuleReq { port: "1".into(), from: "example.com".into(), ..Default::default() }).is_err());
        assert!(r(RuleReq { port: "1".into(), interface: "-x".into(), ..Default::default() }).is_err());
    }

    #[test]
    fn rules_are_read_and_understood() {
        let v = parse_rules("Status: active\n\n     To                         Action      From\n     --                         ------      ----\n[ 1] 22/tcp                     LIMIT IN    Anywhere                   # SSH\n[ 2] Anywhere                   DENY IN     203.0.113.7                (log)\n[ 3] 80,443/tcp (v6)            ALLOW IN    Anywhere (v6)\n[ 4] 3000:3010/tcp on eth0      ALLOW IN    Anywhere\n[ 5] 25                         REJECT OUT  Anywhere                   (out)\n");
        assert_eq!(v.len(), 5);
        assert_eq!((v[0]["comment"].as_str(), v[1]["log"].as_bool(), v[1]["from"].as_str(), v[4]["from"].as_str()), (Some("SSH"), Some(true), Some("203.0.113.7"), Some("Anywhere")));
        assert!(opens(&v[0], 22) && !opens(&v[0], 2222) && !opens(&v[1], 22) && opens(&v[2], 443) && !opens(&v[3], 3005) && !opens(&v[4], 25));
        assert_eq!(parse_defaults("Status: active\nLogging: on (medium)\nDefault: deny (incoming), allow (outgoing), disabled (routed)\n"), ("deny".into(), "allow".into(), "medium".into()));
    }
}
