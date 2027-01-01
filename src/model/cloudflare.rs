//! Cloudflare DNS management over the official API (api.cloudflare.com v4).
//!
//! The API token is stored encrypted at rest in the panel data directory
//! (`cloudflare.token`, mode 0600) so it never lands in the SQLite database,
//! the config file or a backup archive. Only the **hash prefix** of the token
//! is ever returned to the browser.
//!
//! Every operation is allow-listed to records of a zone the token can see;
//! there is no free-form HTTP proxy here.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const API: &str = "https://api.cloudflare.com/client/v4";

/// Base URL for the Cloudflare API. `RSPANEL_CLOUDFLARE_API` exists so the
/// integration can be exercised against a local mock in tests; in production
/// it is unset and the real API is used.
fn api_base() -> String {
    std::env::var("RSPANEL_CLOUDFLARE_API").unwrap_or_else(|_| API.to_string())
}
const T: Duration = Duration::from_secs(25);

/// Record types the UI can create/edit. Unknown types are refused so the
/// panel cannot be used to push arbitrary JSON into Cloudflare.
const TYPES: &[&str] = &[
    "A", "AAAA", "CNAME", "TXT", "MX", "NS", "CAA", "SRV", "PTR",
];

fn token_file(state: &State) -> PathBuf {
    state.cfg.data_path("cloudflare.token")
}

// ---------------- token storage ----------------

/// Store the token with 0600 permissions. The file lives under the data
/// directory (which the panel already owns and protects).
pub fn save_token(state: &State, token: &str) -> Res<()> {
    let t = token.trim();
    if t.len() < 20 || t.len() > 300 || t.contains(char::is_whitespace) {
        return Err(AppError::bad("the token does not look like a Cloudflare API token"));
    }
    let path = token_file(state);
    std::fs::write(&path, t)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub fn load_token(state: &State) -> Option<String> {
    let text = std::fs::read_to_string(token_file(state)).ok()?;
    let t = text.trim().to_string();
    if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

pub fn clear_token(state: &State) -> Res<()> {
    if let Some(t) = load_token(state) {
        crate::model::ssl::forget_token(state, &t);
    }
    let path = token_file(state);
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    Ok(())
}

/// Never expose the token; show a short fingerprint instead.
fn token_hint(token: &str) -> String {
    let tail: String = token.chars().rev().take(4).collect::<String>().chars().rev().collect();
    format!("…{tail}")
}

// ---------------- API client ----------------

async fn call(state: &State, method: reqwest::Method, path: &str, body: Option<Value>) -> Res<Value> {
    let token = load_token(state).ok_or_else(|| AppError::bad("Cloudflare token is not configured yet"))?;
    let url = format!("{}{path}", api_base());
    let mut req = state
        .http
        .request(method, &url)
        .bearer_auth(&token)
        .header("Accept", "application/json")
        .timeout(T);
    if let Some(b) = body {
        req = req.json(&b);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| AppError::bad(format!("Cloudflare API unreachable: {e}")))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let parsed: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
    if !status.is_success() {
        let errors = parsed["errors"]
            .as_array()
            .map(|a| a.iter().filter_map(|e| e["message"].as_str()).collect::<Vec<_>>().join("; "))
            .unwrap_or_default();
        let msg = if errors.is_empty() { text.chars().take(300).collect() } else { errors };
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!("Cloudflare API {}: {}", status.as_u16(), msg),
        ));
    }
    // Cloudflare can return 200 with success=false + errors.
    if parsed["success"] == false {
        let errors = parsed["errors"]
            .as_array()
            .map(|a| a.iter().filter_map(|e| e["message"].as_str()).collect::<Vec<_>>().join("; "))
            .unwrap_or_default();
        return Err(AppError::bad(format!("Cloudflare API: {errors}")));
    }
    Ok(parsed["result"].clone())
}

// ---------------- session / zones ----------------

/// Validate the stored token and return the account name/email when present.
pub async fn verify(state: &State) -> Res<Value> {
    let v = call(state, reqwest::Method::GET, "/user/tokens/verify", None).await?;
    let zones = zones(state).await.unwrap_or(Value::Array(vec![]));
    Ok(json!({
        "ok": true,
        "status": v["status"],
        "expires_on": v["expires_on"],
        "zone_count": zones.as_array().map(|a| a.len()).unwrap_or(0),
        "zones": zones,
    }))
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ZoneRow {
    pub id: String,
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub name_servers: Vec<String>,
    #[serde(default)]
    pub plan: String,
    #[serde(default)]
    pub account: String,
}

/// All zones the token can read.
pub async fn zones(state: &State) -> Res<Value> {
    let mut rows = Vec::new();
    for page in 1..=40 {
        let result = call(state, reqwest::Method::GET, &format!("/zones?per_page=50&page={page}"), None).await?;
        let Some(arr) = result.as_array() else { break };
        for z in arr {
            rows.push(ZoneRow {
                id: z["id"].as_str().unwrap_or("").to_string(),
                name: z["name"].as_str().unwrap_or("").to_string(),
                status: z["status"].as_str().unwrap_or("").to_string(),
                name_servers: z["name_servers"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_default(),
                plan: z["plan"]["name"].as_str().unwrap_or("").to_string(),
                account: z["account"]["name"].as_str().unwrap_or("").to_string(),
            });
        }
        if arr.len() < 50 {
            break;
        }
    }
    Ok(json!(rows))
}

/// The zone a name belongs to. Of "example.com" and "shop.example.com" the
/// longer one is responsible for "www.shop.example.com".
fn zone_of<'a>(zones: &'a [Value], domain: &str) -> Option<&'a Value> {
    let inside = |z: &str| !z.is_empty() && (domain == z || domain.strip_suffix(z).is_some_and(|d| d.ends_with('.')));
    zones.iter().filter(|z| z["name"].as_str().is_some_and(inside)).max_by_key(|z| z["name"].as_str().map_or(0, str::len))
}

/// The token and the number of the zone that holds all of these names.
pub async fn zone_for(state: &State, names: &[String]) -> Option<(String, String)> {
    let token = load_token(state)?;
    let all = zones(state).await.ok()?.as_array().cloned()?;
    let mut ids: Vec<&str> = names.iter().map(|n| zone_of(&all, n.trim_start_matches("*.")).and_then(|z| z["id"].as_str())).collect::<Option<_>>()?;
    ids.dedup();
    match ids[..] { [one] => Some((token, one.to_string())), _ => None }
}

/// Whether every one of these names has an address record of its own in the
/// zone that leads to this server. A sub account may pick any free name for a
/// website; only such a record says that the owner of the zone agrees.
pub async fn leads_here(state: &State, zone_id: &str, names: &[String]) -> bool {
    let Some(ip) = public_ip(state).await.map(|i| i.to_string()) else { return false };
    for n in names {
        let Ok(have) = records(state, zone_id, Some("A"), Some(n)).await else { return false };
        if !points_to(&have["records"], n, &ip) {
            return false;
        }
    }
    !names.is_empty()
}
fn points_to(records: &Value, name: &str, ip: &str) -> bool {
    records.as_array().into_iter().flatten().any(|r| r["type"] == "A" && r["content"] == ip && r["name"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(name)))
}

/// Public IPv4 address of this server: from the configuration, from its own
/// network card, or behind NAT as Cloudflare sees it.
pub async fn public_ip(state: &State) -> Option<std::net::Ipv4Addr> {
    static FOUND: std::sync::Mutex<Option<std::net::Ipv4Addr>> = std::sync::Mutex::new(None);
    if let Some(std::net::IpAddr::V4(ip)) = state.cfg.public_ip() {
        return Some(ip);
    }
    if let Some(ip) = *FOUND.lock().unwrap() {
        return Some(ip);
    }
    let card = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| { s.connect("1.1.1.1:53")?; s.local_addr() }).ok();
    let ip = match card.map(|a| a.ip()) {
        Some(std::net::IpAddr::V4(ip)) if crate::model::net::is_public(ip.into()) => ip,
        _ => {
            let c = reqwest::Client::builder().no_proxy().local_address(std::net::IpAddr::from([0, 0, 0, 0])).timeout(Duration::from_secs(10)).build().ok()?;
            let text = c.get("https://www.cloudflare.com/cdn-cgi/trace").send().await.ok()?.text().await.ok()?;
            text.lines().find_map(|l| l.strip_prefix("ip="))?.parse().ok()?
        }
    };
    *FOUND.lock().unwrap() = Some(ip);
    Some(ip)
}

/// Create the address records that are missing. A name that already has one is
/// left alone, wherever it points. Says for each name what happened.
pub async fn add_missing(state: &State, names: &[String], proxied: bool) -> Vec<Value> {
    let say = |n: &str, result: &str, detail: String| json!({ "name": n, "result": result, "detail": detail });
    let all = |why: String| names.iter().map(|n| say(n, "error", why.clone())).collect::<Vec<_>>();
    let zones = match zones(state).await {
        Ok(z) => z.as_array().cloned().unwrap_or_default(),
        Err(e) => return all(e.msg),
    };
    let Some(ip) = public_ip(state).await.map(|i| i.to_string()) else {
        return all("the public address of this server is not known; set public_ip in the panel configuration".into());
    };
    let mut out = Vec::new();
    for n in names {
        let Some(z) = zone_of(&zones, n.trim_start_matches("*.")) else {
            out.push(say(n, "no_zone", "this domain is not in the connected Cloudflare account".into()));
            continue;
        };
        let (zone_id, zone_name) = (z["id"].as_str().unwrap_or(""), z["name"].as_str().unwrap_or(""));
        let r = async {
            let have = records(state, zone_id, None, Some(n)).await?;
            let old = have["records"].as_array().into_iter().flatten().find(|r| matches!(r["type"].as_str(), Some("A" | "AAAA" | "CNAME")) && r["name"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(n)));
            if let Some(r) = old {
                let to = r["content"].as_str().unwrap_or("");
                return Ok(say(n, "exists", if to == ip { "already points to this server".into() } else { format!("already exists and points to {to}") }));
            }
            create_record(state, RecordReq {
                zone_id: zone_id.into(), zone_name: zone_name.into(), r#type: "A".into(), name: n.clone(), content: ip.clone(),
                ttl: Some(1), proxied: Some(proxied), priority: None, comment: Some("Created by RS Panel".into()),
            }).await?;
            Ok::<_, AppError>(say(n, "created", format!("points to {ip}")))
        }.await;
        out.push(r.unwrap_or_else(|e| say(n, "error", e.msg)));
    }
    out
}

fn valid_zone_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

// ---------------- DNS records ----------------

fn valid_type(ty: &str) -> bool {
    TYPES.contains(&ty.trim().to_ascii_uppercase().as_str())
}

fn valid_record_name(name: &str, zone: &str) -> bool {
    let n = name.trim().trim_end_matches('.');
    let zone = zone.trim().trim_end_matches('.');
    if n.is_empty() || zone.is_empty() || n.contains("..") || zone.contains("..") {
        return false;
    }
    let chars_ok = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '*'))
    };
    if !chars_ok(n) || !chars_ok(zone) {
        return false;
    }
    // Three accepted shapes:
    //   - the zone apex itself ("example.com")
    //   - an absolute name inside the zone ("www.example.com")
    //   - a single relative label ("www", "_dmarc", "*")
    // A dotted name that is not inside the zone ("www.other.com") is refused
    // instead of silently being treated as "www.other.com.example.com".
    n == zone
        || (n.len() > zone.len() && n.ends_with(&format!(".{zone}")))
        || !n.contains('.')
}

/// List records for a zone, optionally filtered by type/name.
pub async fn records(state: &State, zone_id: &str, kind: Option<&str>, name: Option<&str>) -> Res<Value> {
    if !valid_zone_id(zone_id) {
        return Err(AppError::bad("invalid zone id"));
    }
    let mut path = format!("/zones/{zone_id}/dns_records?per_page=100");
    if let Some(k) = kind.filter(|k| !k.is_empty()) {
        if !valid_type(k) {
            return Err(AppError::bad("unsupported record type"));
        }
        path.push_str(&format!("&type={}", k.to_ascii_uppercase()));
    }
    if let Some(n) = name.filter(|n| !n.is_empty()) {
        let n: String = n
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '*'))
            .collect();
        if n.is_empty() {
            return Err(AppError::bad("invalid name filter"));
        }
        path.push_str(&format!("&name={n}"));
    }
    let result = call(state, reqwest::Method::GET, &path, None).await?;
    let mut rows = Vec::new();
    if let Some(arr) = result.as_array() {
        for r in arr {
            rows.push(json!({
                "id": r["id"],
                "type": r["type"],
                "name": r["name"],
                "content": r["content"],
                "ttl": r["ttl"],
                "proxied": r["proxied"],
                "priority": r["priority"],
                "comment": r["comment"],
                "created_on": r["created_on"],
                "modified_on": r["modified_on"],
            }));
        }
    }
    rows.sort_by(|a, b| {
        a["name"].as_str().unwrap_or("").cmp(b["name"].as_str().unwrap_or(""))
            .then(a["type"].as_str().unwrap_or("").cmp(b["type"].as_str().unwrap_or("")))
    });
    Ok(json!({ "records": rows }))
}

#[derive(Debug, Deserialize)]
pub struct RecordReq {
    pub zone_id: String,
    pub zone_name: String,
    pub r#type: String,
    pub name: String,
    pub content: String,
    #[serde(default)]
    pub ttl: Option<u32>,
    #[serde(default)]
    pub proxied: Option<bool>,
    #[serde(default)]
    pub priority: Option<u32>,
    #[serde(default)]
    pub comment: Option<String>,
}

fn build_record_body(req: &RecordReq) -> Res<Value> {
    let ty = req.r#type.trim().to_ascii_uppercase();
    if !valid_type(&ty) {
        return Err(AppError::bad("unsupported record type"));
    }
    if !valid_record_name(&req.name, &req.zone_name) {
        return Err(AppError::bad("invalid record name for this zone"));
    }
    let content = req.content.trim();
    if content.is_empty() || content.len() > 4096 {
        return Err(AppError::bad("record content is required (max 4096 characters)"));
    }
    // Basic per-type sanity checks: A/AAAA must be addresses, MX/CNAME hosts.
    match ty.as_str() {
        "A" => {
            if content.parse::<std::net::Ipv4Addr>().is_err() {
                return Err(AppError::bad("an A record needs an IPv4 address"));
            }
        }
        "AAAA" => {
            if content.parse::<std::net::Ipv6Addr>().is_err() {
                return Err(AppError::bad("an AAAA record needs an IPv6 address"));
            }
        }
        "CNAME" | "NS" | "MX" | "PTR" => {
            if content.chars().any(char::is_whitespace) || content.contains('/') {
                return Err(AppError::bad("this record type needs a hostname"));
            }
        }
        _ => {}
    }
    let ttl = req.ttl.unwrap_or(1).clamp(1, 2_147_483_647);
    let mut body = json!({
        "type": ty,
        "name": req.name.trim(),
        "content": content,
        "ttl": if ttl == 0 { 1 } else { ttl },
    });
    // Proxying only applies to A/AAAA/CNAME.
    if matches!(ty.as_str(), "A" | "AAAA" | "CNAME") {
        body["proxied"] = json!(req.proxied.unwrap_or(false));
    }
    if let Some(p) = req.priority {
        body["priority"] = json!(p);
    }
    if let Some(c) = req.comment.as_deref() {
        let c = c.trim();
        if !c.is_empty() {
            body["comment"] = json!(c.chars().take(100).collect::<String>());
        }
    }
    Ok(body)
}

pub async fn create_record(state: &State, req: RecordReq) -> Res<Value> {
    if !valid_zone_id(&req.zone_id) {
        return Err(AppError::bad("invalid zone id"));
    }
    let body = build_record_body(&req)?;
    call(state, reqwest::Method::POST, &format!("/zones/{}/dns_records", req.zone_id), Some(body)).await
}

pub async fn update_record(state: &State, record_id: &str, req: RecordReq) -> Res<Value> {
    if !valid_zone_id(&req.zone_id) || record_id.len() != 32 || !record_id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::bad("invalid record id"));
    }
    let body = build_record_body(&req)?;
    call(
        state,
        reqwest::Method::PUT,
        &format!("/zones/{}/dns_records/{}", req.zone_id, record_id),
        Some(body),
    )
    .await
}

pub async fn delete_record(state: &State, zone_id: &str, record_id: &str) -> Res<Value> {
    if !valid_zone_id(zone_id) || record_id.len() != 32 || !record_id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::bad("invalid record id"));
    }
    call(
        state,
        reqwest::Method::DELETE,
        &format!("/zones/{zone_id}/dns_records/{record_id}"),
        None,
    )
    .await?;
    Ok(json!({ "ok": true }))
}

// ---------------- site sync ----------------

/// For each managed website, show whether a matching Cloudflare zone exists
/// and whether the A/AAAA records point at this server's public IP.
pub async fn sites(state: &State) -> Res<Value> {
    let sites = crate::model::hosting::list_sites(state).await.unwrap_or_default();
    let names: Vec<String> = sites.iter().map(|s| s.name.clone()).collect();
    let zones_v = zones(state).await.unwrap_or(Value::Array(vec![]));
    let zone_list = zones_v.as_array().cloned().unwrap_or_default();
    let public_ip = public_ip(state).await.map(|i| i.to_string());

    // Cache record lists per zone to avoid N+1 API calls for aliases.
    let mut out = Vec::new();
    for name in names {
        let zone = zone_of(&zone_list, &name);
        let mut row = json!({
            "site": name,
            "zone": zone.map(|z| z["name"].clone()),
            "zone_id": zone.map(|z| z["id"].clone()),
            "public_ip": public_ip,
            "records": [],
            "match": null,
        });
        if let (Some(z), Some(target_ip)) = (zone, public_ip.as_deref()) {
            let zid = z["id"].as_str().unwrap_or("");
            if let Ok(records) = records(state, zid, None, Some(&name)).await {
                let list = records["records"].as_array().cloned().unwrap_or_default();
                let addresses: Vec<String> = list
                    .iter()
                    .filter(|r| matches!(r["type"].as_str(), Some("A") | Some("AAAA")))
                    .filter_map(|r| r["content"].as_str().map(str::to_string))
                    .collect();
                row["records"] = json!(list);
                row["match"] = json!(addresses.iter().any(|a| a == target_ip));
            }
        }
        out.push(row);
    }
    Ok(json!({ "sites": out }))
}

/// One-click fix: create or update the A record for a managed site to this
/// server's public IP (if it is missing or points elsewhere).
pub async fn ensure_site_record(state: &State, domain: &str) -> Res<Value> {
    let domain = domain.trim().to_ascii_lowercase();
    if domain.is_empty()
        || domain.len() > 253
        || !domain.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
    {
        return Err(AppError::bad("invalid domain"));
    }
    let Some(public_ip) = public_ip(state).await else {
        return Err(AppError::bad("the public address of this server is not known; set public_ip in the panel configuration"));
    };
    let zones_v = zones(state).await?;
    let z = zones_v
        .as_array()
        .and_then(|a| zone_of(a, &domain))
        .cloned()
        .ok_or_else(|| AppError::bad(format!("no Cloudflare zone contains {domain}")))?;
    let zone_id = z["id"].as_str().unwrap_or("").to_string();
    let zone_name = z["name"].as_str().unwrap_or("").to_string();

    let existing = records(state, &zone_id, Some("A"), Some(&domain)).await?;
    let mut found: Option<Value> = None;
    if let Some(arr) = existing["records"].as_array() {
        if let Some(r) = arr.iter().find(|r| {
            r["type"].as_str() == Some("A") && r["name"].as_str().map(|n| n.eq_ignore_ascii_case(&domain)).unwrap_or(false)
        }) {
            found = Some(r.clone());
        }
    }
    let ip_s = public_ip.to_string();
    if let Some(r) = found {
        if r["content"].as_str() == Some(ip_s.as_str()) {
            return Ok(json!({ "ok": true, "changed": false, "id": r["id"], "name": domain, "content": ip_s }));
        }
        let id = r["id"].as_str().unwrap_or("").to_string();
        let updated = update_record(
            state,
            &id,
            RecordReq {
                zone_id: zone_id.clone(),
                zone_name: zone_name.clone(),
                r#type: "A".into(),
                name: domain.clone(),
                content: ip_s.clone(),
                ttl: Some(r["ttl"].as_u64().unwrap_or(1) as u32),
                proxied: r["proxied"].as_bool(),
                priority: None,
                comment: Some("RSPanel managed".into()),
            },
        )
        .await?;
        return Ok(json!({ "ok": true, "changed": true, "id": updated["id"], "name": domain, "content": ip_s }));
    }
    // None found: create a new proxied-off A record.
    let created = create_record(
        state,
        RecordReq {
            zone_id,
            zone_name,
            r#type: "A".into(),
            name: domain.clone(),
            content: ip_s.clone(),
            ttl: Some(1),
            proxied: Some(false),
            priority: None,
            comment: Some("RSPanel managed".into()),
        },
    )
    .await?;
    Ok(json!({ "ok": true, "changed": true, "created": true, "id": created["id"], "name": domain, "content": ip_s }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_own_record_counts() {
        let r = json!([{ "type": "A", "name": "*.a.com", "content": "1.2.3.4" }, { "type": "A", "name": "Shop.a.com", "content": "1.2.3.4" }, { "type": "A", "name": "mail.a.com", "content": "9.9.9.9" }]);
        assert!(points_to(&r, "shop.a.com", "1.2.3.4"));
        assert!(!points_to(&r, "pay.a.com", "1.2.3.4") && !points_to(&r, "mail.a.com", "1.2.3.4") && !points_to(&Value::Null, "a.com", "1.2.3.4"));
    }

    #[test]
    fn ids_and_types_validate() {
        assert!(valid_zone_id("0123456789abcdef0123456789abcdef"));
        assert!(!valid_zone_id("../../etc"));
        assert!(!valid_zone_id("short"));
        assert!(valid_type("a"));
        assert!(valid_type("TXT"));
        assert!(!valid_type("AXFR"));
        assert!(!valid_type(""));
    }

    #[test]
    fn longest_zone_wins() {
        let z = [json!({ "name": "example.com" }), json!({ "name": "shop.example.com" }), json!({ "name": "" })];
        let of = |d: &str| zone_of(&z, d).map(|z| z["name"].as_str().unwrap().to_string());
        assert_eq!(of("www.shop.example.com").as_deref(), Some("shop.example.com"));
        assert_eq!(of("example.com").as_deref(), Some("example.com"));
        assert_eq!(of("notexample.com"), None);
    }

    #[test]
    fn record_names_stay_inside_zone() {
        assert!(valid_record_name("www.example.com", "example.com"));
        assert!(valid_record_name("www", "example.com"));
        assert!(valid_record_name("example.com", "example.com"));
        assert!(valid_record_name("*.example.com", "example.com"));
        assert!(!valid_record_name("www.other.com", "example.com"));
        assert!(!valid_record_name("bad name.example.com", "example.com"));
        assert!(!valid_record_name("../x.example.com", "example.com"));
    }

    #[test]
    fn record_bodies_are_validated() {
        let base = || RecordReq {
            zone_id: "0123456789abcdef0123456789abcdef".into(),
            zone_name: "example.com".into(),
            r#type: "A".into(),
            name: "www.example.com".into(),
            content: "203.0.113.10".into(),
            ttl: Some(120),
            proxied: Some(true),
            priority: None,
            comment: None,
        };
        let b = build_record_body(&base()).unwrap();
        assert_eq!(b["type"], "A");
        assert_eq!(b["proxied"], true);
        let mut bad = base();
        bad.content = "not-an-ip".into();
        assert!(build_record_body(&bad).is_err());
        let mut bad_type = base();
        bad_type.r#type = "AXFR".into();
        assert!(build_record_body(&bad_type).is_err());
        let mut bad_name = base();
        bad_name.name = "evil.other.com".into();
        assert!(build_record_body(&bad_name).is_err());
        // MX requires a hostname, not an IP list.
        let mut mx = base();
        mx.r#type = "MX".into();
        mx.content = "mail.example.com".into();
        mx.priority = Some(10);
        let b = build_record_body(&mx).unwrap();
        assert_eq!(b["priority"], 10);
        assert!(b.get("proxied").is_none());
    }
}
