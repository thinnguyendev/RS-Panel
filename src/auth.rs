use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::FromRequestParts;
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::Serialize;
use sha1::Sha1;

use crate::err::AppError;

pub const COOKIE_NAME: &str = "rspanel_session";
pub const SESSION_TTL: Duration = Duration::from_secs(12 * 3600);

type HmacSha1 = Hmac<Sha1>;

pub struct SessionStore {
    inner: Mutex<HashMap<String, Session>>,
    login_failures: Mutex<HashMap<String, (u32, Instant)>>,
}

pub struct Session {
    pub user_id: i64,
    pub username: String,
    pub expires: Instant,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthUser {
    pub id: i64,
    pub username: String,
}

impl SessionStore {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            login_failures: Mutex::new(HashMap::new()),
        }
    }

    pub fn create(&self, user_id: i64, username: &str) -> String {
        let mut raw = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut raw);
        let token = hex::encode(raw);
        let mut map = self.inner.lock().unwrap();
        map.retain(|_, s| s.expires > Instant::now());
        map.insert(
            token.clone(),
            Session {
                user_id,
                username: username.to_string(),
                expires: Instant::now() + SESSION_TTL,
            },
        );
        token
    }

    pub fn get(&self, token: &str) -> Option<Session> {
        let map = self.inner.lock().unwrap();
        match map.get(token) {
            Some(s) if s.expires > Instant::now() => Some(Session {
                user_id: s.user_id,
                username: s.username.clone(),
                expires: s.expires,
            }),
            _ => None,
        }
    }

    pub fn remove(&self, token: &str) {
        self.inner.lock().unwrap().remove(token);
    }

    /// Returns true if this IP may attempt a login (rate limit 8 failures / 5 min).
    pub fn allow_login_attempt(&self, ip: &str) -> bool {
        let mut map = self.login_failures.lock().unwrap();
        let now = Instant::now();
        map.retain(|_, (_, t)| now.duration_since(*t) < Duration::from_secs(300));
        match map.get(ip) {
            Some((n, _)) if *n >= 8 => false,
            _ => true,
        }
    }

    pub fn record_login_failure(&self, ip: &str) {
        let mut map = self.login_failures.lock().unwrap();
        let e = map.entry(ip.to_string()).or_insert((0, Instant::now()));
        e.0 += 1;
        e.1 = Instant::now();
    }

    pub fn clear_login_failures(&self, ip: &str) {
        self.login_failures.lock().unwrap().remove(ip);
    }
}

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("hash: {e}"))?
        .to_string();
    Ok(hash)
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

/// Shared username rules: 3-32 characters, letters/digits plus `_ . -`.
/// Used by the HTTP API and the CLI so both enforce the same policy.
pub fn validate_username(u: &str) -> Result<(), String> {
    if u.len() < 3 || u.len() > 32 {
        return Err("username must be 3-32 characters".into());
    }
    if !u
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
    {
        return Err("username has invalid characters".into());
    }
    Ok(())
}

/// Shared password rules (minimum length), used by the API and the CLI.
pub fn validate_password(p: &str) -> Result<(), String> {
    if p.len() < 10 {
        return Err("password must be at least 10 characters".into());
    }
    if p.len() > 200 {
        return Err("password too long".into());
    }
    Ok(())
}

// ---------- cookies ----------

pub fn get_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for v in headers.get_all(header::COOKIE) {
        let Ok(s) = v.to_str() else { continue };
        for pair in s.split(';') {
            let mut it = pair.trim().splitn(2, '=');
            if let (Some(k), Some(val)) = (it.next(), it.next()) {
                if k == name {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

pub fn session_cookie(value: &str, max_age: i64, secure: bool) -> HeaderValue {
    session_cookie_at(value, max_age, secure, "/")
}

pub fn session_cookie_at(value: &str, max_age: i64, secure: bool, path: &str) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    let s = format!(
        "{COOKIE_NAME}={value}; Path={path}; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}"
    );
    HeaderValue::from_str(&s).unwrap()
}

// ---------- TOTP (RFC 6238) ----------

pub fn generate_totp_secret() -> String {
    let mut raw = [0u8; 20];
    rand::thread_rng().fill_bytes(&mut raw);
    BASE32_NOPAD.encode(&raw)
}

pub fn otpauth_url(issuer: &str, account: &str, secret: &str) -> String {
    format!(
        "otpauth://totp/{}:{}?secret={}&issuer={}&algorithm=SHA1&digits=6&period=30",
        urlencode(issuer),
        urlencode(account),
        secret,
        urlencode(issuer)
    )
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn verify_totp(secret: &str, code: &str) -> bool {
    let code = code.trim();
    if code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let Some(key) = BASE32_NOPAD.decode(secret.as_bytes()).ok() else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let step = now / 30;
    for delta in [-1i64, 0, 1] {
        let s = (step as i64 + delta) as u64;
        if let Some(expected) = {
            let mut mac = HmacSha1::new_from_slice(&key).ok();
            mac.as_mut().map(|m| {
                m.update(&s.to_be_bytes());
                let digest = m.clone().finalize().into_bytes();
                let offset = (digest[19] & 0x0f) as usize;
                let bin = ((digest[offset] as u32 & 0x7f) << 24)
                    | ((digest[offset + 1] as u32) << 16)
                    | ((digest[offset + 2] as u32) << 8)
                    | (digest[offset + 3] as u32);
                format!("{:06}", bin % 1_000_000)
            })
        } {
            if constant_time_eq(expected.as_bytes(), code.as_bytes()) {
                return true;
            }
        }
    }
    false
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Compute the effective client IP, honoring X-Forwarded-For only when
/// `trust_proxy` is enabled.
pub fn client_ip(headers: &HeaderMap, peer: Option<IpAddr>, trust_proxy: bool) -> String {
    if trust_proxy {
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            if let Some(first) = xff.split(',').next() {
                let ip = first.trim();
                if ip.parse::<IpAddr>().is_ok() {
                    return ip.to_string();
                }
            }
        }
    }
    peer.map(|p| p.to_string()).unwrap_or_else(|| "unknown".into())
}

/// Checks the Origin header on state-changing/WebSocket requests against the
/// Host header (or an explicitly configured origin).
pub fn origin_ok(headers: &HeaderMap, allowed_origin: Option<&str>) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        // Non-browser clients (curl/API tokens) may omit Origin. They still need
        // a session cookie, so accept.
        return true;
    };
    if let Some(allowed) = allowed_origin {
        return origin == allowed;
    }
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    // Compare the authority part of the Origin against the Host header.
    let origin_authority = origin
        .split("://")
        .nth(1)
        .unwrap_or(origin)
        .trim_end_matches('/');
    origin_authority == host
}

impl FromRequestParts<std::sync::Arc<crate::config::AppState>> for AuthUser {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &std::sync::Arc<crate::config::AppState>,
    ) -> Result<Self, Self::Rejection> {
        let token = get_cookie(&parts.headers, COOKIE_NAME).or_else(|| {
            parts
                .headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .map(|s| s.to_string())
        });
        let Some(token) = token else {
            return Err(unauthorized("authentication required"));
        };
        let Some(sess) = state.sessions.get(&token) else {
            return Err(unauthorized("session expired"));
        };
        Ok(AuthUser {
            id: sess.user_id,
            username: sess.username,
        })
    }
}

fn unauthorized(msg: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(serde_json::json!({ "error": msg })),
    )
        .into_response()
}

/// Parse a session token from a WebSocket upgrade request's headers.
pub fn ws_token(headers: &HeaderMap) -> Option<String> {
    get_cookie(headers, COOKIE_NAME).or_else(|| {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(|s| s.to_string())
    })
}

impl From<AppError> for Response {
    fn from(e: AppError) -> Response {
        e.into_response()
    }
}
