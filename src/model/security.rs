//! Security posture and access visibility for the host:
//! - listening sockets with the owning process (`ss`)
//! - firewall state (delegated to the firewall model)
//! - SSH hardening read from the effective `sshd -T` config
//! - Fail2Ban jail summary and recently banned addresses
//! - recent denied/allowed traffic and login attempts summarised from logs
//! - local accounts with login shells
//! - recent port connections grouped from Nginx and TCP access logs

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{json, Value};

use crate::model::cmd;
use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(20);
const READ_CAP: u64 = 512 * 1024;

// ---------------- ports ----------------

/// Parse `ss -ltnupH` output into structured rows.
fn parse_ss(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        // ss -ltnupH prints: Netid State Recv-Q Send-Q Local Peer Process
        let parts: Vec<&str> = t.split_whitespace().collect();
        if parts.len() < 6 {
            continue;
        }
        let proto = parts[0];
        let state = parts[1];
        let local = parts[4];
        let peer = parts[5];
        let process = parts[6..].join(" ");
        let (addr, port) = split_host_port(local);
        let (peer_addr, peer_port) = split_host_port(peer);
        // "users:(("nginx",pid=1795,fd=30),("nginx",pid=3503166,fd=32))"
        let names = process
            .split("(\"")
            .skip(1)
            .filter_map(|s| s.split('"').next())
            .map(str::to_string)
            .collect::<Vec<_>>();
        let pids = process
            .split("pid=")
            .skip(1)
            .filter_map(|s| s.split(|c: char| !c.is_ascii_digit()).next())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        out.push(json!({
            "proto": proto,
            "state": state,
            "local": local,
            "addr": addr,
            "port": port,
            "peer": peer,
            "peer_addr": peer_addr,
            "peer_port": peer_port,
            "process": names,
            "pids": pids,
        }));
    }
    out
}

fn split_host_port(s: &str) -> (String, Option<u16>) {
    let s = s.trim_start_matches('[');
    let (h, p) = match s.rsplit_once("]:") {
        Some((h, p)) => (h.to_string(), p),
        None => match s.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p),
            None => (s.to_string(), ""),
        },
    };
    (h, p.parse::<u16>().ok())
}

pub async fn ports() -> Res<Value> {
    let out = cmd::run("ss", &["-ltnupH"], T).await?;
    if !out.success {
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!("ss: {}", out.error_text()),
        ));
    }
    let rows = parse_ss(&out.stdout);
    // Listening: listening TCP/UDP sockets; expose only listen rows (the state
    // column for -l is LISTEN or UNCONN).
    let mut listening: Vec<Value> = rows
        .into_iter()
        .filter(|r| matches!(r["state"].as_str(), Some("LISTEN") | Some("UNCONN")))
        .collect();
    listening.sort_by_key(|r| (r["port"].as_u64().unwrap_or(0), r["proto"].as_str().unwrap_or("").to_string()));
    Ok(json!({ "ports": listening }))
}

/// Established connections summarised by remote address and port.
pub async fn connections(limit: usize) -> Res<Value> {
    let out = cmd::run("ss", &["-tnpH", "state", "established"], T).await?;
    if !out.success {
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!("ss: {}", out.error_text()),
        ));
    }
    let mut by_port: HashMap<String, u64> = HashMap::new();
    let mut by_remote: HashMap<String, u64> = HashMap::new();
    let mut total = 0u64;
    for line in out.stdout.lines() {
        // With a state filter ss drops the State column: recv-q send-q local peer.
            let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let local = parts[2];
        let peer = parts[3];
        let (_, lp) = split_host_port(local);
        let (ra, _) = split_host_port(peer);
        total += 1;
        if let Some(p) = lp {
            *by_port.entry(p.to_string()).or_default() += 1;
        }
        if !ra.is_empty() {
            *by_remote.entry(ra).or_default() += 1;
        }
    }
    let mut remote: Vec<(String, u64)> = by_remote.into_iter().collect();
    remote.sort_by(|a, b| b.1.cmp(&a.1));
    remote.truncate(limit);
    Ok(json!({
        "total": total,
        "by_local_port": by_port,
        "top_remote": remote.into_iter().map(|(a, n)| json!({ "addr": a, "connections": n })).collect::<Vec<_>>(),
    }))
}

// ---------------- ssh ----------------

/// Parse `sshd -T` output for the settings an administrator cares about.
fn parse_sshd_t(text: &str) -> Value {
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(' ') {
            map.insert(k.to_lowercase(), v.trim().to_string());
        }
    }
    // Each hardened setting and the values that count as safe.
    let checks: &[(&str, &str, &[&str])] = &[
        ("permitrootlogin", "Root login", &["no", "prohibit-password", "without-password"]),
        ("passwordauthentication", "Password login", &["no"]),
        ("pubkeyauthentication", "Public key login", &["yes"]),
        ("kbdinteractiveauthentication", "Keyboard-interactive", &["no"]),
        ("x11forwarding", "X11 forwarding", &["no"]),
        ("permitemptypasswords", "Empty passwords", &["no"]),
    ];
    let mut findings = Vec::new();
    for (key, label, good) in checks {
        if let Some(v) = map.get(*key) {
            let ok = good.contains(&v.as_str());
            findings.push(json!({
                "key": key,
                "label": label,
                "value": v,
                "ok": ok,
            }));
        }
    }
    let port = map.get("port").cloned().unwrap_or_else(|| "22".into());
    let max_auth = map.get("maxauthtries").cloned().unwrap_or_default();
    json!({
        "port": port,
        "max_auth_tries": max_auth,
        "findings": findings,
        "settings": map,
    })
}

/// `sshd -T` refuses to work without this folder, which is missing while no
/// session is open on systems that start sshd on demand.
async fn sshd_config() -> Res<cmd::CmdOut> {
    let _ = std::fs::create_dir("/run/sshd");
    cmd::run("sshd", &["-T"], T).await
}

/// "Listen=0.0.0.0:22 (Stream)" for every address of an active socket unit.
fn socket_ports(show: &str) -> Vec<String> {
    if !show.lines().any(|l| l == "ActiveState=active") {
        return vec![];
    }
    show.lines().filter_map(|l| l.strip_prefix("Listen=")?.split_whitespace().next()?.rsplit(':').next().map(str::to_string)).collect()
}

/// Every port SSH listens on; `sshd -T` prints one line for each.
pub async fn ssh_ports() -> Vec<String> {
    let text = sshd_config().await.map(|o| o.stdout).unwrap_or_default();
    let mut v: Vec<String> = text.lines().filter_map(|l| l.strip_prefix("port ")).map(str::to_string).collect();
    // Ubuntu starts sshd on demand; then systemd is the one that listens.
    let socket = cmd::run("systemctl", &["show", "ssh.socket", "-p", "Listen", "-p", "ActiveState"], T).await.map(|o| o.stdout).unwrap_or_default();
    v.extend(socket_ports(&socket));
    v.iter_mut().for_each(|p| *p = p.trim().to_string());
    v.retain(|p| p.parse::<u16>().is_ok());
    v.sort();
    v.dedup();
    if v.is_empty() {
        v.push("22".into());
    }
    v
}

pub async fn ssh() -> Res<Value> {
    let out = sshd_config().await?;
    if !out.success {
        return Ok(json!({ "available": false, "error": out.error_text() }));
    }
    let mut v = parse_sshd_t(&out.stdout);
    v["available"] = json!(true);
    Ok(v)
}

// ---------------- fail2ban ----------------

fn parse_f2b_status(name: &str, text: &str) -> Value {
    let mut currently_failed = 0u64;
    let mut total_failed = 0u64;
    let mut currently_banned = 0u64;
    let mut total_banned = 0u64;
    for line in text.lines() {
        let l = line.trim();
        if let Some(v) = l.strip_prefix("Currently failed:") {
            currently_failed = v.trim().replace('\t', " ").split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
        } else if let Some(v) = l.strip_prefix("Total failed:") {
            total_failed = v.trim().replace('\t', " ").split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
        } else if let Some(v) = l.strip_prefix("Currently banned:") {
            currently_banned = v.trim().replace('\t', " ").split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
        } else if let Some(v) = l.strip_prefix("Total banned:") {
            total_banned = v.trim().replace('\t', " ").split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
        }
    }
    json!({
        "name": name,
        "currently_failed": currently_failed,
        "total_failed": total_failed,
        "currently_banned": currently_banned,
        "total_banned": total_banned,
    })
}

pub async fn fail2ban() -> Res<Value> {
    let out = cmd::run("fail2ban-client", &["status"], T).await;
    let Ok(o) = out else {
        return Ok(json!({ "available": false }));
    };
    if !o.success {
        return Ok(json!({ "available": false, "installed": true, "error": o.error_text() }));
    }
    let jails_line = o
        .stdout
        .lines()
        .find(|l| l.contains("Jail list:"))
        .map(|l| l.split("Jail list:").nth(1).unwrap_or("").trim().to_string())
        .unwrap_or_default();
    let mut jails = Vec::new();
    for name in jails_line.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let st = cmd::run("fail2ban-client", &["status", name], T).await;
        if let Ok(s) = st {
            if s.success {
                let mut parsed = parse_f2b_status(name, &s.stdout);
                // Also fetch the banned IPs for visibility.
                if let Ok(b) = cmd::run("fail2ban-client", &["get", name, "banip"], T).await {
                    if b.success {
                        let ips: Vec<String> = b.stdout.split_whitespace().map(str::to_string).collect();
                        parsed["banned_ips"] = json!(ips);
                    }
                }
                jails.push(parsed);
            }
        }
    }
    Ok(json!({ "available": true, "jails": jails }))
}

/// Ban or unban one address in one jail.
pub async fn fail2ban_set(jail: &str, ip: &str, ban: bool) -> Res<()> {
    let ip: std::net::IpAddr = ip.trim().parse().map_err(|_| crate::model::err::AppError::bad("invalid IP address"))?;
    if jail.is_empty() || jail.starts_with('-') || !jail.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err(crate::model::err::AppError::bad("invalid jail"));
    }
    let verb = if ban { "banip" } else { "unbanip" };
    cmd::run_ok("fail2ban-client", &["set", jail, verb, &ip.to_string()], T).await?;
    Ok(())
}

// ---------------- logs ----------------

fn tail_file(path: &str, max_bytes: u64) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() == 0 {
        return Some(String::new());
    }
    let start = meta.len().saturating_sub(max_bytes);
    let bytes = std::fs::read(path).ok()?;
    let slice = &bytes[start as usize..];
    Some(String::from_utf8_lossy(slice).to_string())
}

fn parse_iso_ts(s: &str) -> String {
    // Keep the leading "YYYY-MM-DDTHH:MM:SS" from ISO log lines.
    s.chars().take(19).collect::<String>().replace('T', " ")
}

/// Recent SSH authentication failures from auth.log (or journal fallback).
pub async fn ssh_attempts(limit: usize) -> Res<Value> {
    let text = tail_file("/var/log/auth.log", READ_CAP).unwrap_or_default();
    let mut failed = Vec::new();
    let mut accepted = Vec::new();
    for line in text.lines() {
        if line.contains("Failed password") || line.contains("Invalid user") || line.contains("Failed publickey") {
            if let Some(entry) = parse_ssh_line(line, false) {
                failed.push(entry);
            }
        } else if line.contains("Accepted ") {
            if let Some(entry) = parse_ssh_line(line, true) {
                accepted.push(entry);
            }
        }
    }
    let total_failed = failed.len();
    let total_ok = accepted.len();
    failed.reverse();
    accepted.reverse();
    failed.truncate(limit);
    accepted.truncate(limit);
    Ok(json!({
        "source": "auth.log",
        "total_failed": total_failed,
        "total_accepted": total_ok,
        "failed": failed,
        "accepted": accepted,
    }))
}

fn parse_ssh_line(line: &str, ok: bool) -> Option<Value> {
    let ts: String = line.chars().take(19).collect();
    let ts = ts.replace('T', " ");
    let between = |a: &str, b: &str| -> Option<String> {
        let i = line.find(a)?;
        let rest = &line[i + a.len()..];
        let j = rest.find(b)?;
        Some(rest[..j].trim().to_string())
    };
    let (user, method) = if ok {
        // "Accepted publickey for root from 1.2.3.4 port 22"
        let method = line
            .split("Accepted ")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("")
            .to_string();
        let user = between(" for ", " from ").unwrap_or_default();
        (user, method)
    } else if let Some(u) = between("Invalid user ", " from ") {
        (u, String::new())
    } else {
        // "Failed password for root from ..." or "Failed password for invalid user x from ..."
        let user = between(" for invalid user ", " from ")
            .or_else(|| between(" for ", " from "))
            .unwrap_or_default();
        (user, String::new())
    };
    let ip = line
        .split(" from ")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .unwrap_or("")
        .to_string();
    let port = line
        .split(" port ")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .unwrap_or("")
        .to_string();
    Some(json!({
        "ts": ts,
        "user": user,
        "ip": ip,
        "ok": ok,
        "method": method,
        "port": port,
    }))
}

/// Recent UFW block/allow events from /var/log/ufw.log.
pub async fn firewall_events(limit: usize) -> Res<Value> {
    let text = tail_file("/var/log/ufw.log", READ_CAP).unwrap_or_default();
    let mut events = Vec::new();
    for line in text.lines() {
        let kind = if line.contains("UFW BLOCK") {
            "block"
        } else if line.contains("UFW LIMIT BLOCK") {
            "limit-block"
        } else if line.contains("UFW ALLOW") {
            "allow"
        } else {
            continue;
        };
        let src = extract_kv(line, "SRC=");
        let dst = extract_kv(line, "DST=");
        let dpt = extract_kv(line, "DPT=");
        let proto = extract_kv(line, "PROTO=");
        let ts = line.split_whitespace().next().unwrap_or("");
        events.push(json!({
            "ts": parse_iso_ts(ts),
            "kind": kind,
            "src": src,
            "dst": dst,
            "dport": dpt,
            "proto": proto,
        }));
    }
    let total = events.len();
    events.reverse();
    events.truncate(limit);
    Ok(json!({ "total": total, "events": events }))
}

fn extract_kv(line: &str, key: &str) -> String {
    let idx = match line.find(key) {
        Some(i) => i + key.len(),
        None => return String::new(),
    };
    line[idx..]
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string()
}

/// Parse Nginx/TCP access logs into recent requests and top source addresses.
/// Scans the last ~256 KiB of each log to stay cheap.
pub async fn access_logs(state: &State, limit: usize) -> Res<Value> {
    let logs_dir = state
        .cfg
        .hosting
        .as_ref()
        .map(|h| h.logs_dir.clone())
        .unwrap_or_else(|| "/www/wwwlogs".into());
    let mut recent: Vec<Value> = Vec::new();
    let mut by_ip: HashMap<String, u64> = HashMap::new();
    let mut by_path: HashMap<String, u64> = HashMap::new();
    let mut total_requests = 0u64;
    let mut denied = 0u64;
    let mut files = Vec::new();
    if let Ok(mut rd) = tokio::fs::read_dir(&logs_dir).await {
        while let Ok(Some(ent)) = rd.next_entry().await {
            let name = ent.file_name().to_string_lossy().to_string();
            if name.ends_with(".log") && !name.contains("error") {
                files.push(ent.path());
            }
        }
    }
    files.sort();
    for file in files {
        let Some(text) = std::fs::read(&file)
            .ok()
            .map(|b| {
                let start = b.len().saturating_sub(READ_CAP as usize);
                String::from_utf8_lossy(&b[start..]).to_string()
            })
        else {
            continue;
        };
        let filename = file.file_name().unwrap_or_default().to_string_lossy().to_string();
        for line in text.lines() {
            // Combined-ish: IP - - [date] "GET /path HTTP/1.1" status bytes
            let Some(ip) = line.split_whitespace().next() else { continue };
            if ip.is_empty() || ip == "-" {
                continue;
            }
            let Some(q1) = line.find('"') else { continue };
            let rest = &line[q1 + 1..];
            let Some(q2) = rest.find('"') else { continue };
            let request = &rest[..q2];
            let after = &rest[q2 + 1..];
            let status = after.split_whitespace().next().and_then(|s| s.parse::<u16>().ok());
            if status.is_none() {
                continue;
            }
            total_requests += 1;
            if status.map(|s| s >= 400).unwrap_or(false) {
                denied += 1;
            }
            *by_ip.entry(ip.to_string()).or_default() += 1;
            let path = request.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap_or("/").to_string();
            *by_path.entry(path).or_default() += 1;
            recent.push(json!({
                "log": filename,
                "ip": ip,
                "request": request,
                "status": status,
            }));
        }
    }
    recent.reverse();
    recent.truncate(limit);
    let mut top_ip: Vec<(String, u64)> = by_ip.into_iter().collect();
    top_ip.sort_by(|a, b| b.1.cmp(&a.1));
    top_ip.truncate(10);
    let mut top_path: Vec<(String, u64)> = by_path.into_iter().collect();
    top_path.sort_by(|a, b| b.1.cmp(&a.1));
    top_path.truncate(10);
    Ok(json!({
        "total_requests": total_requests,
        "denied": denied,
        "recent": recent,
        "top_ips": top_ip.into_iter().map(|(ip, n)| json!({"ip": ip, "requests": n})).collect::<Vec<_>>(),
        "top_paths": top_path.into_iter().map(|(p, n)| json!({"path": p, "requests": n})).collect::<Vec<_>>(),
    }))
}

// ---------------- accounts ----------------

pub async fn accounts() -> Res<Value> {
    let out = cmd::run(
        "sh",
        &[
            "-c",
            "getent passwd | awk -F: '$3==0 || $7 !~ /(nologin|false|sync)$/ {print $1\":\"$3\":\"$6\":\"$7}'",
        ],
        T,
    )
    .await?;
    let mut users = Vec::new();
    if out.success {
        for line in out.stdout.lines() {
            let parts: Vec<&str> = line.split(':').collect();
            if parts.len() < 4 {
                continue;
            }
            let uid = parts[1].parse::<u32>().unwrap_or(0);
            users.push(json!({
                "username": parts[0],
                "uid": uid,
                "home": parts[2],
                "shell": parts[3],
                "root": uid == 0,
            }));
        }
    }
    Ok(json!({ "accounts": users }))
}

// ---------------- overview ----------------

/// One call the page can use to render its top cards.
pub async fn overview(state: &State) -> Res<Value> {
    let ports = ports().await.unwrap_or(json!({ "ports": [] }));
    let fw = crate::model::firewall::active().await;
    let ssh = ssh().await.unwrap_or(json!({ "available": false }));
    let f2b = fail2ban().await.unwrap_or(json!({ "available": false }));
    let access = access_logs(state, 1).await.unwrap_or(json!({ "total_requests": 0 }));
    let ufw_events = firewall_events(1).await.unwrap_or(json!({ "total": 0 }));

    let open_ports = ports["ports"].as_array().map(|a| a.len()).unwrap_or(0);
    let public_ports = ports["ports"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|p| {
                    let addr = p["addr"].as_str().unwrap_or("");
                    !(addr.starts_with("127.") || addr == "::1" || addr.starts_with("::ffff:127."))
                })
                .count()
        })
        .unwrap_or(0);
    let ssh_ok = ssh["findings"]
        .as_array()
        .map(|a| a.iter().all(|f| f["ok"].as_bool().unwrap_or(true)))
        .unwrap_or(false);
    let fw_on = fw.1;
    let banned: u64 = f2b["jails"]
        .as_array()
        .map(|a| a.iter().map(|j| j["currently_banned"].as_u64().unwrap_or(0)).sum())
        .unwrap_or(0);

    // Risky data stores must never listen on a public address. Ports are the
    // defaults for MariaDB/PostgreSQL/Redis/Memcached/MongoDB/Elasticsearch.
    let risky = [3306u64, 5432, 6379, 11211, 27017, 9200];
    let mut risky_public: Vec<Value> = Vec::new();
    for p in ports["ports"].as_array().map(|v| v.as_slice()).unwrap_or(&[]) {
        let addr = p["addr"].as_str().unwrap_or("");
        let loopback = addr.starts_with("127.") || addr == "::1" || addr.starts_with("::ffff:127.");
        let port = p["port"].as_u64().unwrap_or(0);
        if !loopback && risky.contains(&port) {
            risky_public.push(json!({ "port": port, "addr": addr, "process": p["process"] }));
        }
    }
    // Posture checks: count what passes.
    let mut checks = Vec::new();
    checks.push(json!({ "key": "firewall", "label": "Firewall enabled", "ok": fw_on }));
    checks.push(json!({ "key": "ssh", "label": "SSH hardened", "ok": ssh_ok }));
    checks.push(json!({ "key": "fail2ban", "label": "Fail2Ban active", "ok": f2b["available"].as_bool().unwrap_or(false) }));
    checks.push(json!({ "key": "exposed", "label": "Databases not publicly reachable", "ok": risky_public.is_empty() }));
    // TLS policy on managed vhosts: any site still allowing TLS 1.0/1.1.
    let weak_tls = state
        .cfg
        .hosting
        .as_ref()
        .map(|h| weak_tls_vhosts(&h.vhost_dir))
        .unwrap_or_default();
    checks.push(json!({ "key": "tls", "label": "TLS 1.0/1.1 disabled on every vhost", "ok": weak_tls.is_empty() }));
    let ok_count = checks.iter().filter(|c| c["ok"].as_bool().unwrap_or(false)).count();

    Ok(json!({
        "open_ports": open_ports,
        "public_ports": public_ports,
        "firewall_active": fw_on,
        "ssh_hardened": ssh_ok,
        "fail2ban_active": f2b["available"].as_bool().unwrap_or(false),
        "banned_now": banned,
        "ufw_events": ufw_events["total"].as_u64().unwrap_or(0),
        "access_denied": access["denied"].as_u64().unwrap_or(0),
        "access_requests": access["total_requests"].as_u64().unwrap_or(0),
        "risky_public_ports": risky_public,
        "weak_tls_vhosts": weak_tls,
        "checks": checks,
        "score": ok_count,
        "score_max": checks.len(),
    }))
}

/// Vhost files still advertising `ssl_protocols` with TLSv1 or TLSv1.1.
fn weak_tls_vhosts(dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for ent in rd.flatten() {
        let path = ent.path();
        if path.extension().and_then(|e| e.to_str()) != Some("conf") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with("ssl_protocols")
                && (t.contains("TLSv1 ") || t.contains("TLSv1;") || t.contains("TLSv1.1"))
            {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    out.push(name.to_string());
                }
                break;
            }
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_of_a_socket_unit() {
        assert_eq!(socket_ports("Listen=0.0.0.0:2222 (Stream)\nListen=[::]:2222 (Stream)\nActiveState=active\n"), ["2222", "2222"]);
        assert!(socket_ports("Listen=0.0.0.0:22 (Stream)\nActiveState=inactive\n").is_empty());
    }

    #[test]
    fn splits_host_port() {
        assert_eq!(split_host_port("0.0.0.0:443"), ("0.0.0.0".into(), Some(443)));
        assert_eq!(split_host_port("[::]:443"), ("::".into(), Some(443)));
        assert_eq!(split_host_port("127.0.0.1:8080"), ("127.0.0.1".into(), Some(8080)));
    }

    #[test]
    fn parses_ss_listeners() {
        let sample = "tcp   LISTEN 0      511          0.0.0.0:443       0.0.0.0:* users:((\"nginx\",pid=1795,fd=31),(\"nginx\",pid=3503167,fd=31))\nudp   UNCONN 0      0          127.0.0.54:53      0.0.0.0:* users:((\"systemd-resolve\",pid=842,fd=16))\n";
        let rows = parse_ss(sample);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["port"], 443);
        assert_eq!(rows[0]["process"][0], "nginx");
        assert_eq!(rows[1]["proto"], "udp");
    }

    #[test]
    fn parses_sshd_findings() {
        let t = "port 22\npermitrootlogin without-password\npasswordauthentication no\nx11forwarding yes\n";
        let v = parse_sshd_t(t);
        let findings = v["findings"].as_array().unwrap();
        let x11 = findings.iter().find(|f| f["key"] == "x11forwarding").unwrap();
        assert_eq!(x11["ok"], false);
        let pw = findings.iter().find(|f| f["key"] == "passwordauthentication").unwrap();
        assert_eq!(pw["ok"], true);
    }

    #[test]
    fn detects_weak_tls_vhosts() {
        let dir = std::env::temp_dir().join(format!("rspanel-tls-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("good.conf"), "ssl_protocols TLSv1.2 TLSv1.3;\n").unwrap();
        std::fs::write(dir.join("old11.conf"), "ssl_protocols TLSv1.1 TLSv1.2 TLSv1.3;\n").unwrap();
        std::fs::write(dir.join("old10.conf"), "ssl_protocols TLSv1 TLSv1.1 TLSv1.2 TLSv1.3;\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "ssl_protocols TLSv1.1;\n").unwrap();
        let weak = weak_tls_vhosts(&dir.to_string_lossy());
        assert_eq!(weak, vec!["old10.conf".to_string(), "old11.conf".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ssh_line_parses() {
        let line = "2026-12-23T09:33:28.123456+00:00 lepussg sshd[123]: Invalid user jaila from 2.57.121.112 port 3684";
        let v = parse_ssh_line(line, false).unwrap();
        assert_eq!(v["user"], "jaila");
        assert_eq!(v["ip"], "2.57.121.112");
    }
}
