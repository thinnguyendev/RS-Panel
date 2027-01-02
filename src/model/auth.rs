use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha1::Sha1;


pub const SESSION_TTL: Duration = Duration::from_secs(12 * 3600);

type HmacSha1 = Hmac<Sha1>;

pub struct SessionStore {
    inner: Mutex<HashMap<String, Session>>,
    pub guard: crate::model::guard::Guard,
}

pub struct Session {
    pub user_id: i64,
    pub username: String,
    pub expires: Instant,
    /// Came through this linked panel and ends with the link.
    pub link: Option<String>,
}

impl SessionStore {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            guard: Default::default(),
        }
    }

    pub fn create(&self, user_id: i64, username: &str) -> String {
        self.create_for(user_id, username, None)
    }

    pub fn create_for(&self, user_id: i64, username: &str, link: Option<String>) -> String {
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
                link,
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
                link: s.link.clone(),
            }),
            _ => None,
        }
    }

    pub fn remove(&self, token: &str) {
        self.inner.lock().unwrap().remove(token);
    }

    /// Drop every session belonging to a user (used when the account is
    /// deleted or renamed, so old tokens cannot keep acting as them).
    pub fn revoke_others(&self, user_id: i64, keep: Option<&str>) {
        self.inner.lock().unwrap().retain(|t, s| s.user_id != user_id || Some(t.as_str()) == keep);
    }

    pub fn revoke_link(&self, id: &str) {
        self.inner.lock().unwrap().retain(|_, s| s.link.as_deref() != Some(id));
    }

    pub fn revoke_user(&self, user_id: i64) {
        self.inner.lock().unwrap().retain(|_, s| s.user_id != user_id);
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

/// Spend the time of a password check when there is no account to check.
pub fn verify_nothing(password: &str) {
    static HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let hash = HASH.get_or_init(|| hash_password("no such account").unwrap_or_default());
    let _ = verify_password(password, hash);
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
    // The panel writes these into the activity log; an account with the same
    // name would see those entries as its own.
    if ["cli", "link", "panel", "passkey"].iter().any(|r| r.eq_ignore_ascii_case(u)) {
        return Err("this name is used by the panel itself".into());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_the_panel_itself_are_taken() {
        assert!(["cli", "Link", "panel", "PASSKEY", "link: a", "a"].iter().all(|n| validate_username(n).is_err()));
        assert!(["admin", "panels", "link-1"].iter().all(|n| validate_username(n).is_ok()));
    }

    #[test]
    fn sessions_end_with_their_link() {
        let s = SessionStore::new();
        let (own, linked, other) = (s.create(1, "a"), s.create_for(1, "a", Some("x".into())), s.create_for(1, "a", Some("y".into())));
        s.revoke_link("x");
        assert!(s.get(&own).is_some() && s.get(&linked).is_none() && s.get(&other).is_some());
    }
}
