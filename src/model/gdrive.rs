//! Backup copies in Google Drive.
//!
//! The person brings an OAuth client of their own (type "TVs and Limited Input
//! devices") and approves it with a short code, so the panel needs no public
//! address for a redirect. The scope `drive.file` only reaches files the panel
//! created. Every account has its own connection; tokens never leave the server.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::AsyncReadExt;

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const FOLDER: &str = "application/vnd.google-apps.folder";
/// Google wants multiples of 256 KiB.
const CHUNK: usize = 16 * 1024 * 1024;
pub const DEFAULT_FOLDER: &str = "RS Panel/{host}/{type}-{name}";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Drive {
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
    pub email: String,
}

struct Pending {
    code: String,
    client: (String, String),
    until: Instant,
}
/// Short-lived access tokens and approvals in progress, by account (0 = administrators).
static TOKENS: Mutex<Option<HashMap<i64, (String, String, Instant)>>> = Mutex::new(None);
static PENDING: Mutex<Option<HashMap<i64, Pending>>> = Mutex::new(None);

fn key(owner: i64) -> String {
    format!("gdrive.{owner}")
}

pub fn load(state: &State, owner: i64) -> Drive {
    state.db.get_setting(&key(owner)).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn store(state: &State, owner: i64, d: &Drive) -> Res<()> {
    TOKENS.lock().unwrap().get_or_insert_with(HashMap::new).remove(&owner);
    state.db.set_setting(&key(owner), &serde_json::to_string(d)?)
}

/// What the UI may know: never the secret or a token.
pub fn view(state: &State, owner: i64) -> Value {
    let d = load(state, owner);
    json!({ "client_id": d.client_id, "has_secret": !d.client_secret.is_empty(), "connected": !d.refresh_token.is_empty(), "email": d.email, "default_folder": DEFAULT_FOLDER })
}

/// Debug builds can talk to a stand-in for Google.
fn base(real: &str) -> String {
    #[cfg(debug_assertions)]
    if let Ok(b) = std::env::var("RSPANEL_TEST_GOOGLE") {
        return format!("{b}/{}", real.trim_start_matches("https://"));
    }
    real.to_string()
}

fn client() -> Res<reqwest::Client> {
    Ok(reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).timeout(Duration::from_secs(600)).no_proxy().redirect(reqwest::redirect::Policy::none()).build()?)
}

fn bad_gateway(msg: impl Into<String>) -> AppError {
    AppError::new(StatusCode::BAD_GATEWAY, msg)
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{k}={}", pct(v))).collect::<Vec<_>>().join("&")
}
fn pct(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

async fn post_form(url: &str, pairs: &[(&str, &str)]) -> Res<(StatusCode, Value)> {
    let r = client()?
        .post(url)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form(pairs))
        .send()
        .await
        .map_err(|_| bad_gateway("cannot reach Google; check the server's internet connection"))?;
    let status = StatusCode::from_u16(r.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    Ok((status, r.json().await.unwrap_or(Value::Null)))
}

fn explain(v: &Value) -> AppError {
    let code = v["error"].as_str().or(v["error"]["status"].as_str()).unwrap_or("");
    let text = v["error_description"].as_str().or(v["error"]["message"].as_str()).unwrap_or("unexpected answer");
    AppError::bad(match code {
        "invalid_client" | "unauthorized_client" => format!("Google does not accept this client: {text}. Create it with the type \"TVs and Limited Input devices\" and copy both values again."),
        "invalid_grant" => "Google no longer accepts the saved approval; connect again. Approvals of an app in \"Testing\" end after 7 days, so publish the app in the Google console.".into(),
        _ => format!("Google: {text}"),
    })
}

/// Save the client and ask Google for a code the person types in.
pub async fn connect(state: &State, owner: i64, id: &str, secret: &str) -> Res<Value> {
    let saved = load(state, owner);
    let id = id.trim();
    let secret = if secret.trim().is_empty() && id == saved.client_id { saved.client_secret.clone() } else { secret.trim().to_string() };
    if id.is_empty() || secret.is_empty() || id.len() > 300 || secret.len() > 300 {
        return Err(AppError::bad("enter the client ID and the client secret"));
    }
    let (status, v) = post_form(&base("https://oauth2.googleapis.com/device/code"), &[("client_id", id), ("scope", SCOPE)]).await?;
    let (Some(code), Some(user_code)) = (v["device_code"].as_str(), v["user_code"].as_str()) else {
        return Err(if status.is_success() { bad_gateway("unexpected answer from Google") } else { explain(&v) });
    };
    let ttl = v["expires_in"].as_u64().unwrap_or(900).min(3600);
    PENDING.lock().unwrap().get_or_insert_with(HashMap::new).insert(
        owner,
        Pending { code: code.into(), client: (id.into(), secret), until: Instant::now() + Duration::from_secs(ttl) },
    );
    let url = v["verification_url"].as_str().filter(|u| u.starts_with("https://www.google.com/")).unwrap_or("https://www.google.com/device");
    Ok(json!({ "user_code": user_code, "url": url, "interval": v["interval"].as_u64().unwrap_or(5).clamp(3, 30), "expires_in": ttl }))
}

/// Ask whether the code was approved.
pub async fn poll(state: &State, owner: i64) -> Res<Value> {
    let found = PENDING.lock().unwrap().get_or_insert_with(HashMap::new).get(&owner).filter(|p| p.until > Instant::now()).map(|p| (p.code.clone(), p.client.clone()));
    let Some((code, (id, secret))) = found else {
        return Err(AppError::bad("the code expired; start again"));
    };
    let (status, v) = post_form(
        &base("https://oauth2.googleapis.com/token"),
        &[("client_id", &id), ("client_secret", &secret), ("device_code", &code), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")],
    )
    .await?;
    if !status.is_success() {
        if matches!(v["error"].as_str(), Some("authorization_pending" | "slow_down")) {
            return Ok(json!({ "connected": false }));
        }
        PENDING.lock().unwrap().get_or_insert_with(HashMap::new).remove(&owner);
        return Err(if v["error"] == "access_denied" { AppError::bad("access was denied in Google") } else { explain(&v) });
    }
    let refresh = v["refresh_token"].as_str().ok_or_else(|| bad_gateway("Google sent no lasting approval"))?;
    if !v["scope"].as_str().unwrap_or("").contains("drive.file") {
        return Err(AppError::bad("allow access to Google Drive when Google asks, then try again"));
    }
    PENDING.lock().unwrap().get_or_insert_with(HashMap::new).remove(&owner);
    let mut d = Drive { client_id: id, client_secret: secret, refresh_token: refresh.into(), email: String::new() };
    store(state, owner, &d)?;
    if let Ok(about) = call(state, owner, reqwest::Method::GET, "about?fields=user(emailAddress)", None).await {
        d.email = about["user"]["emailAddress"].as_str().unwrap_or("").to_string();
        store(state, owner, &d)?;
    }
    Ok(json!({ "connected": true, "email": d.email }))
}

pub async fn disconnect(state: &State, owner: i64) -> Res<()> {
    let d = load(state, owner);
    store(state, owner, &Drive { client_id: d.client_id, client_secret: d.client_secret, ..Default::default() })?;
    if !d.refresh_token.is_empty() {
        let _ = post_form(&base("https://oauth2.googleapis.com/revoke"), &[("token", &d.refresh_token)]).await;
    }
    Ok(())
}

pub fn forget(state: &State, owner: i64) -> Res<()> {
    store(state, owner, &Drive::default())
}

async fn token(state: &State, owner: i64) -> Res<String> {
    let d = load(state, owner);
    if d.refresh_token.is_empty() {
        return Err(AppError::bad("Google Drive is not connected"));
    }
    if let Some((of, t, until)) = TOKENS.lock().unwrap().get_or_insert_with(HashMap::new).get(&owner) {
        if *of == d.refresh_token && *until > Instant::now() {
            return Ok(t.clone());
        }
    }
    let (status, v) = post_form(
        &base("https://oauth2.googleapis.com/token"),
        &[("client_id", &d.client_id), ("client_secret", &d.client_secret), ("refresh_token", &d.refresh_token), ("grant_type", "refresh_token")],
    )
    .await?;
    let Some(t) = v["access_token"].as_str().filter(|_| status.is_success()) else { return Err(explain(&v)) };
    let ttl = v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(120);
    TOKENS.lock().unwrap().get_or_insert_with(HashMap::new).insert(owner, (d.refresh_token, t.into(), Instant::now() + Duration::from_secs(ttl)));
    Ok(t.into())
}

async fn call(state: &State, owner: i64, method: reqwest::Method, path: &str, body: Option<Value>) -> Res<Value> {
    let mut last = bad_gateway("Google Drive did not answer");
    for wait in [0u64, 2, 6] {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        let mut r = client()?.request(method.clone(), format!("{}/{path}", base("https://www.googleapis.com/drive/v3"))).bearer_auth(token(state, owner).await?);
        if let Some(b) = &body {
            r = r.json(b);
        }
        let Ok(r) = r.send().await else { continue };
        let status = r.status();
        let v: Value = r.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(v);
        }
        last = explain(&v);
        if !(status.is_server_error() || status.as_u16() == 429) {
            break;
        }
    }
    Err(last)
}

fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Fill in a folder template. Slashes in it create nested folders.
pub fn folder(template: &str, kind: &str, name: &str, host: &str, at: chrono::NaiveDateTime) -> Vec<String> {
    let template = if template.trim().is_empty() { DEFAULT_FOLDER } else { template };
    let clean = |s: &str| s.replace(['/', '\\'], "-");
    let full = template
        .replace("{host}", &clean(host))
        .replace("{type}", kind)
        .replace("{name}", &clean(if name.is_empty() { "panel" } else { name }))
        .replace("{date}", &at.format("%Y-%m-%d").to_string())
        .replace("{time}", &at.format("%H-%M").to_string())
        .replace("{year}", &at.format("%Y").to_string())
        .replace("{month}", &at.format("%m").to_string())
        .replace("{day}", &at.format("%d").to_string());
    full.split('/').map(|p| p.trim().chars().filter(|c| !c.is_control()).take(120).collect::<String>()).filter(|p| !p.is_empty()).take(10).collect()
}

pub fn check_template(t: &str) -> Res<()> {
    let mut rest = t;
    while let Some(i) = rest.find('{') {
        let end = rest[i..].find('}').ok_or_else(|| AppError::bad("the folder name has an unclosed {"))?;
        let word = &rest[i..i + end + 1];
        if !["{host}", "{type}", "{name}", "{date}", "{time}", "{year}", "{month}", "{day}"].contains(&word) {
            return Err(AppError::bad(format!("{word} is not known; use {{host}}, {{type}}, {{name}}, {{date}}, {{time}}, {{year}}, {{month}} or {{day}}")));
        }
        rest = &rest[i + end + 1..];
    }
    if t.len() > 300 || t.contains('}') && !t.contains('{') {
        return Err(AppError::bad("invalid folder name"));
    }
    Ok(())
}

async fn ensure_folder(state: &State, owner: i64, parts: &[String]) -> Res<String> {
    let mut parent = "root".to_string();
    for p in parts {
        let q = format!("name = {} and mimeType = '{FOLDER}' and trashed = false and '{parent}' in parents", quoted(p));
        let v = call(state, owner, reqwest::Method::GET, &format!("files?pageSize=1&orderBy=createdTime&fields=files(id)&q={}", pct(&q)), None).await?;
        parent = match v["files"][0]["id"].as_str() {
            Some(id) => id.to_string(),
            None => call(state, owner, reqwest::Method::POST, "files?fields=id", Some(json!({ "name": p, "mimeType": FOLDER, "parents": [parent] })))
                .await?["id"]
                .as_str()
                .ok_or_else(|| bad_gateway("Google Drive did not create the folder"))?
                .to_string(),
        };
    }
    Ok(parent)
}

/// Send a file in pieces, continuing after an interruption, and compare the
/// size Google reports. Returns the file's id.
pub async fn upload(state: &State, owner: i64, path: &Path, parts: &[String], plan: &str) -> Res<String> {
    use tokio::io::AsyncSeekExt;
    let mut f = tokio::fs::File::open(path).await?;
    let size = f.metadata().await?.len();
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let parent = ensure_folder(state, owner, parts).await?;
    let http = client()?;
    let start = http
        .post(format!("{}?uploadType=resumable&fields=id,size", base("https://www.googleapis.com/upload/drive/v3/files")))
        .bearer_auth(token(state, owner).await?)
        .header("x-upload-content-length", size)
        .json(&json!({ "name": name, "parents": [parent], "appProperties": { "rspanel_plan": plan } }))
        .send()
        .await
        .map_err(|_| bad_gateway("Google Drive did not answer"))?;
    if !start.status().is_success() {
        return Err(explain(&start.json().await.unwrap_or(Value::Null)));
    }
    let session = start.headers().get("location").and_then(|v| v.to_str().ok()).ok_or_else(|| bad_gateway("Google Drive did not start the upload"))?.to_string();
    // The session address is a secret that receives the data: only to Google.
    if !session.starts_with(&base("https://www.googleapis.com/")) {
        return Err(bad_gateway("Google Drive sent an unexpected address"));
    }
    let (mut at, mut failures) = (0u64, 0u32);
    loop {
        f.seek(std::io::SeekFrom::Start(at)).await?;
        let mut buf = Vec::with_capacity(CHUNK.min((size - at) as usize));
        (&mut f).take(CHUNK as u64).read_to_end(&mut buf).await?;
        let range = if size == 0 { "bytes */0".to_string() } else { format!("bytes {at}-{}/{size}", at + buf.len() as u64 - 1) };
        let sent = http.put(&session).header("content-range", range).body(buf).send().await;
        let r = match sent {
            Ok(r) if !r.status().is_server_error() && r.status().as_u16() != 429 => r,
            _ => {
                failures += 1;
                if failures > 6 {
                    return Err(bad_gateway("the upload to Google Drive kept failing"));
                }
                tokio::time::sleep(Duration::from_secs(2u64.pow(failures))).await;
                // Ask how much arrived.
                match http.put(&session).header("content-range", format!("bytes */{size}")).body(Vec::new()).send().await {
                    Ok(r) => r,
                    Err(_) => continue,
                }
            }
        };
        if r.status().as_u16() == 308 {
            let next = r.headers().get("range").and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit('-').next()?.parse::<u64>().ok()).map_or(0, |n| n + 1);
            if next > at {
                failures = 0;
            }
            at = next.min(size);
            continue;
        }
        if r.status().is_server_error() || r.status().as_u16() == 429 {
            continue;
        }
        let ok = r.status().is_success();
        let v: Value = r.json().await.unwrap_or(Value::Null);
        if !ok {
            return Err(explain(&v));
        }
        let got = v["size"].as_str().and_then(|s| s.parse::<u64>().ok());
        let id = v["id"].as_str().unwrap_or("").to_string();
        if id.is_empty() || got != Some(size) {
            return Err(bad_gateway("the copy in Google Drive is incomplete"));
        }
        return Ok(id);
    }
}

/// Delete the oldest copies a schedule made, beyond the newest `keep`.
pub async fn prune(state: &State, owner: i64, plan: &str, keep: usize) -> Res<()> {
    let q = format!("appProperties has {{ key='rspanel_plan' and value={} }} and trashed = false", quoted(plan));
    let v = call(state, owner, reqwest::Method::GET, &format!("files?pageSize=1000&orderBy=createdTime%20desc&fields=files(id)&q={}", pct(&q)), None).await?;
    for f in v["files"].as_array().into_iter().flatten().skip(keep) {
        if let Some(id) = f["id"].as_str() {
            call(state, owner, reqwest::Method::DELETE, &format!("files/{}", pct(id)), None).await?;
        }
    }
    Ok(())
}

/// Write, check and remove a small file.
pub async fn test(state: &State, owner: i64) -> Res<Value> {
    let path = state.cfg.data_path(&format!(".drive-test-{owner}.txt"));
    tokio::fs::write(&path, "RS Panel can write to this folder. You can delete this file.\n").await?;
    let r = upload(state, owner, &path, &["RS Panel".into()], "test").await;
    let _ = tokio::fs::remove_file(&path).await;
    call(state, owner, reqwest::Method::DELETE, &format!("files/{}", pct(&r?)), None).await?;
    let about = call(state, owner, reqwest::Method::GET, "about?fields=storageQuota", None).await.unwrap_or(Value::Null);
    let n = |k: &str| about["storageQuota"][k].as_str().and_then(|s| s.parse::<u64>().ok());
    Ok(json!({ "ok": true, "used": n("usage"), "limit": n("limit") }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names() {
        let at = chrono::NaiveDateTime::parse_from_str("2026-12-26 03:05", "%Y-%m-%d %H:%M").unwrap();
        assert_eq!(folder("", "site", "a.com", "vps", at), ["RS Panel", "vps", "site-a.com"]);
        assert_eq!(folder("/Backups//{year}/{month}/{name} {time}/", "mysql", "a/b", "vps", at), ["Backups", "2026", "12", "a-b 03-05"]);
        assert!(check_template("x/{date}").is_ok());
        assert!(check_template("x/{nope}").is_err() && check_template("x/{date").is_err());
        assert_eq!(quoted("it's"), "'it\\'s'");
        assert_eq!(form(&[("a", "x y&z")]), "a=x%20y%26z");
    }
}
