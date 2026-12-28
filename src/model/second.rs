//! The second step of a sign-in besides an authenticator app: a code by email,
//! and recovery codes for when neither is at hand.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use rand::Rng;
use serde_json::{json, Value};

use crate::model::auth;
use crate::model::config::State;
use crate::model::db::{Db, Second, User};
use crate::model::err::{AppError, Res};
use crate::model::notify;

const LIFE: Duration = Duration::from_secs(600);
/// Between two messages, and at most this many an hour.
const PAUSE: Duration = Duration::from_secs(45);
const PER_HOUR: usize = 8;
const TRIES: u8 = 5;

struct Sent {
    hash: String,
    /// The address it proves; a code sent for one cannot confirm another.
    to: String,
    at: Instant,
    tries: u8,
}
#[derive(Default)]
struct Mailbox {
    code: Option<Sent>,
    times: Vec<Instant>,
}
static BOXES: Mutex<Option<HashMap<i64, Mailbox>>> = Mutex::new(None);

fn hash(s: &str) -> String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256, s.as_bytes()))
}
/// a•••@example.com
pub fn mask(a: &str) -> String {
    a.split_once('@').map_or("•••".into(), |(n, d)| format!("{}•••@{d}", n.chars().next().unwrap_or('•')))
}

/// Which second steps an account has, as the sign-in page names them.
pub fn methods(db: &Db, u: &User) -> Res<Vec<&'static str>> {
    let s = db.second(u.id)?;
    Ok([(u.totp_enabled, "app"), (s.email_on, "email")].into_iter().filter(|m| m.0).map(|m| m.1).collect())
}

/// Send a code to `to`. Says where it went.
pub async fn send(state: &State, u: &User, to: &str) -> Res<String> {
    let code = format!("{:06}", rand::rngs::OsRng.gen_range(0..1_000_000));
    {
        let mut g = BOXES.lock().unwrap_or_else(|e| e.into_inner());
        let b = g.get_or_insert_with(HashMap::new).entry(u.id).or_default();
        b.times.retain(|t| t.elapsed() < Duration::from_secs(3600));
        if b.times.last().is_some_and(|t| t.elapsed() < PAUSE) {
            return Err(AppError::new(StatusCode::TOO_MANY_REQUESTS, "A code was just sent. Wait a moment before you ask for another."));
        }
        if b.times.len() >= PER_HOUR {
            return Err(AppError::new(StatusCode::TOO_MANY_REQUESTS, "Too many codes were sent. Try again in an hour, or use another way to sign in."));
        }
        b.times.push(Instant::now());
        b.code = Some(Sent { hash: hash(&code), to: to.into(), at: Instant::now(), tries: 0 });
    }
    let host = sysinfo::System::host_name().unwrap_or_default();
    let text = format!("Your code for RS Panel on {host} is:\n\n    {code}\n\nIt works once, for 10 minutes. Nobody will ever ask you for it.\nIf you did not just sign in as {}, somebody knows your password: change it.\n", u.username);
    if let Err(e) = notify::mail(state, to, &format!("{code} is your sign-in code"), &text).await {
        // Nothing arrived, so the next try does not have to wait.
        if let Some(b) = BOXES.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.get_mut(&u.id)) {
            b.times.pop();
            b.code = None;
        }
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("The code could not be sent: {}", e.msg)));
    }
    Ok(mask(to))
}

/// Whether `code` was sent to this address; it works only once.
fn mailed(user: i64, to: &str, code: &str) -> bool {
    let mut g = BOXES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(b) = g.as_mut().and_then(|m| m.get_mut(&user)) else { return false };
    let Some(s) = b.code.as_mut() else { return false };
    s.tries += 1;
    let ok = s.at.elapsed() < LIFE && s.tries <= TRIES && s.to == to && s.hash == hash(code);
    if ok || s.tries >= TRIES || s.at.elapsed() >= LIFE {
        b.code = None;
    }
    ok
}

/// Check a code of any kind this account may use. Says which kind it was.
pub fn check(state: &State, u: &User, code: &str) -> Res<Option<&'static str>> {
    let code: String = code.chars().filter(|c| !c.is_whitespace() && *c != '-').collect::<String>().to_lowercase();
    let s = state.db.second(u.id)?;
    if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) {
        if let Some(secret) = u.totp_secret.as_deref().filter(|_| u.totp_enabled) {
            if auth::verify_totp(secret, &code) && state.sessions.guard.first_use(u.id, &code) {
                return Ok(Some("an authenticator code"));
            }
        }
        return Ok((s.email_on && mailed(u.id, &s.email, &code)).then_some("a code by email"));
    }
    if code.len() == 12 && (u.totp_enabled || s.email_on) && state.db.use_recovery(u.id, &hash(&code))? {
        return Ok(Some("a recovery code"));
    }
    Ok(None)
}

/// New recovery codes; the old ones stop working.
pub fn new_recovery(db: &Db, user: i64) -> Res<Vec<String>> {
    // Without letters and digits that look alike.
    const SET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut r = rand::rngs::OsRng;
    let codes: Vec<String> = (0..10).map(|_| (0..12).map(|_| SET[r.gen_range(0..SET.len())] as char).collect()).collect();
    let mut s = db.second(user)?;
    s.codes = codes.iter().map(|c| hash(c)).collect();
    db.set_second(user, &s)?;
    Ok(codes.iter().map(|c| format!("{}-{}-{}", &c[..4], &c[4..8], &c[8..])).collect())
}
/// Codes for somebody who turns on a second step for the first time.
pub fn first_recovery(db: &Db, user: i64) -> Res<Option<Vec<String>>> {
    if db.second(user)?.codes.is_empty() { new_recovery(db, user).map(Some) } else { Ok(None) }
}

pub fn confirm_email(state: &State, u: &User, to: &str, code: &str) -> Res<()> {
    if !mailed(u.id, to, code.trim()) {
        return Err(AppError::bad("this code is not right, or it has expired"));
    }
    let s = state.db.second(u.id)?;
    state.db.set_second(u.id, &Second { email: to.into(), email_on: true, ..s })
}
/// Turn the code by email off. Without any second step the recovery codes go too.
pub fn drop_email(db: &Db, u: &User) -> Res<()> {
    let s = db.second(u.id)?;
    db.set_second(u.id, &Second { email: String::new(), email_on: false, codes: if u.totp_enabled { s.codes } else { vec![] } })
}
pub fn dropped_app(db: &Db, user: i64) -> Res<()> {
    let s = db.second(user)?;
    if s.email_on { Ok(()) } else { db.set_second(user, &Second::default()) }
}

pub fn status(state: &State, u: &User) -> Res<Value> {
    let s = state.db.second(u.id)?;
    Ok(json!({ "app": u.totp_enabled, "email": s.email_on.then(|| mask(&s.email)), "recovery_left": s.codes.len(), "mail_ready": notify::mail_ready(state) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mailed_code_works_once_and_not_forever() {
        let put = |id: i64, code: &str| { BOXES.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, Mailbox { code: Some(Sent { hash: hash(code), to: "a@b.c".into(), at: Instant::now(), tries: 0 }), times: vec![] }); };
        put(901, "123456");
        assert!(!mailed(901, "x@b.c", "123456") && !mailed(901, "a@b.c", "000000"));
        assert!(mailed(901, "a@b.c", "123456") && !mailed(901, "a@b.c", "123456"));
        put(902, "123456");
        for _ in 0..TRIES { assert!(!mailed(902, "a@b.c", "1")); }
        assert!(!mailed(902, "a@b.c", "123456"));
        assert_eq!(mask("ann@example.com"), "a•••@example.com");
    }

    #[test]
    fn recovery_codes_work_once() {
        let f = std::env::temp_dir().join(format!("rspanel-second-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&f);
        let db = Db::open(&f).unwrap();
        let id = db.create_user("ann", "x").unwrap();
        let codes = first_recovery(&db, id).unwrap().unwrap();
        assert!(first_recovery(&db, id).unwrap().is_none());
        let h = hash(&codes[3].replace('-', ""));
        assert!(db.use_recovery(id, &h).unwrap() && !db.use_recovery(id, &h).unwrap());
        assert_eq!(db.second(id).unwrap().codes.len(), 9);
        dropped_app(&db, id).unwrap();
        assert!(db.second(id).unwrap().codes.is_empty());
        let _ = std::fs::remove_file(&f);
    }
}
