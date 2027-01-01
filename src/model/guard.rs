//! Sign-in protection: how many failures an address may make, how long it is
//! blocked, how many API requests it may send, and the optional captcha.
//!
//! The policy lives in the `settings` table and is re-read every few seconds,
//! so `rspanel captcha off` works on a running panel. Counters and blocks stay
//! in memory: restarting the panel clears them.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::db::Db;
use crate::model::err::{AppError, Res};

const KEY: &str = "signin.policy";
const REFRESH: Duration = Duration::from_secs(3);
const MINUTE: Duration = Duration::from_secs(60);
/// Requests a minute from one address without a session (sign-in page only).
const ANONYMOUS: u32 = 60;
/// How long a picture stays valid, and a solved captcha while the visitor
/// looks up a two-step code.
const CAPTCHA_TTL: Duration = Duration::from_secs(300);
/// Upper bound for every in-memory table, so a flood cannot use up memory.
const MAX_ENTRIES: usize = 10_000;
/// This many failures within the window count as an attack.
const ATTACK: u32 = 40;
const ATTACK_WINDOW: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Off,
    /// Characters in a picture, made and checked by the panel itself.
    Simple,
    Recaptcha,
    Hcaptcha,
}

impl Provider {
    pub fn external(self) -> bool {
        matches!(self, Self::Recaptcha | Self::Hcaptcha)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    /// Failed sign-ins allowed within `window_minutes`.
    pub max_failures: u32,
    pub window_minutes: u32,
    pub block_minutes: u32,
    /// API requests a minute for a signed-in address; 0 turns the limit off.
    pub requests_per_minute: u32,
    pub captcha: Provider,
    /// Failures before the captcha appears; 0 shows it every time.
    pub captcha_after: u32,
    pub site_key: String,
    pub secret: String,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            max_failures: 8,
            window_minutes: 5,
            block_minutes: 15,
            requests_per_minute: 1200,
            captcha: Provider::Off,
            captcha_after: 0,
            site_key: String::new(),
            secret: String::new(),
        }
    }
}

impl Policy {
    pub fn load(db: &Db) -> Self {
        db.get_setting(KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self, db: &Db) -> Res<()> {
        db.set_setting(KEY, &serde_json::to_string(self)?)
    }

    pub fn validate(&self) -> Res<()> {
        let within = |v: u32, lo: u32, hi: u32, what: &str| {
            if (lo..=hi).contains(&v) { Ok(()) } else { Err(AppError::bad(format!("{what} must be between {lo} and {hi}"))) }
        };
        within(self.max_failures, 3, 100, "failed sign-ins")?;
        within(self.window_minutes, 1, 1440, "the counting period")?;
        within(self.block_minutes, 1, 10_080, "the block time")?;
        if self.requests_per_minute != 0 {
            // The interface itself needs about this much while pages load.
            within(self.requests_per_minute, 120, 100_000, "requests per minute")?;
        }
        if self.captcha != Provider::Off && self.captcha_after >= self.max_failures {
            return Err(AppError::bad("the captcha must appear before the address is blocked"));
        }
        if self.captcha.external() {
            let ok = |s: &str| (10..=200).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
            if !ok(&self.site_key) || !ok(&self.secret) {
                return Err(AppError::bad("enter the site key and the secret key from the captcha provider"));
            }
        }
        Ok(())
    }

    fn window(&self) -> Duration {
        MINUTE * self.window_minutes
    }
}

struct Failures {
    count: u32,
    first: Instant,
    blocked_until: Option<Instant>,
    /// The only name that was tried, or None after different ones.
    name: Option<String>,
}

impl Failures {
    fn tried(&mut self, name: &str) {
        match &self.name {
            Some(n) if n.is_empty() => self.name = Some(name.into()),
            Some(n) if n != name => self.name = None,
            _ => {}
        }
    }
}

fn fresh(now: Instant) -> Failures {
    Failures { count: 0, first: now, blocked_until: None, name: Some(String::new()) }
}

struct Picture {
    answer: String,
    made: Instant,
}

#[derive(Default)]
pub struct Guard {
    policy: Mutex<Option<(Instant, Policy)>>,
    failures: Mutex<HashMap<String, Failures>>,
    requests: Mutex<(Option<Instant>, HashMap<(String, bool), u32>)>,
    pictures: Mutex<HashMap<String, Picture>>,
    /// When the latest failures happened, whatever address they came from.
    recent: Mutex<std::collections::VecDeque<Instant>>,
    /// Two-step codes that were already used, so nobody can replay one.
    used: Mutex<HashMap<(i64, String), Instant>>,
    /// Address and user name that solved a captcha and still owe a 2FA code.
    passed: Mutex<HashMap<(String, String), Instant>>,
}

/// One IPv6 customer usually controls a whole /64, so count it as one address.
pub fn bucket(ip: &str) -> String {
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V6(v6)) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let s = v6.segments();
                format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
            }
        },
        _ => ip.to_string(),
    }
}

fn minutes_left(until: Instant, now: Instant) -> u64 {
    until.saturating_duration_since(now).as_secs().div_ceil(60).max(1)
}

impl Guard {
    /// Many failures in a few minutes, usually from many addresses that each
    /// stay below the limit.
    pub fn under_attack(&self) -> bool {
        let r = self.recent.lock().unwrap();
        r.len() >= ATTACK as usize && r.front().is_some_and(|t| t.elapsed() < ATTACK_WINDOW)
    }

    /// The policy for a sign-in now: during an attack the panel's own picture
    /// is asked for even when the captcha is off.
    pub fn sign_in_policy(&self, db: &Db) -> Policy {
        let mut p = self.policy(db);
        if self.under_attack() {
            if p.captcha == Provider::Off {
                p.captcha = Provider::Simple;
            }
            p.captcha_after = 0;
        }
        p
    }

    /// True the first time a two-step code is used by an account.
    pub fn first_use(&self, user: i64, code: &str) -> bool {
        let mut m = self.used.lock().unwrap();
        m.retain(|_, t| t.elapsed() < Duration::from_secs(120));
        m.insert((user, code.trim().to_string()), Instant::now()).is_none()
    }

    pub fn policy(&self, db: &Db) -> Policy {
        let mut cached = self.policy.lock().unwrap();
        match &*cached {
            Some((at, p)) if at.elapsed() < REFRESH => p.clone(),
            _ => {
                let p = Policy::load(db);
                *cached = Some((Instant::now(), p.clone()));
                p
            }
        }
    }

    pub fn store(&self, db: &Db, p: &Policy) -> Res<()> {
        p.validate()?;
        p.save(db)?;
        *self.policy.lock().unwrap() = Some((Instant::now(), p.clone()));
        Ok(())
    }

    // ---------- failed sign-ins ----------

    /// Count an attempt before the password is checked, so that many parallel
    /// requests cannot slip in under the limit. Undone by `refund` or `clear`.
    /// `Err` holds the minutes left when the address is blocked.
    pub fn begin(&self, p: &Policy, ip: &str, name: &str) -> Result<(), u64> {
        let now = Instant::now();
        let mut map = self.failures.lock().unwrap();
        if map.len() >= MAX_ENTRIES {
            map.retain(|_, f| f.blocked_until.is_some_and(|t| t > now) || now - f.first < p.window());
            if map.len() >= MAX_ENTRIES {
                map.retain(|_, f| f.blocked_until.is_some_and(|t| t > now));
            }
            if map.len() >= MAX_ENTRIES {
                map.clear();
            }
        }
        let f = map.entry(bucket(ip)).or_insert_with(|| fresh(now));
        match f.blocked_until {
            Some(t) if t > now => return Err(minutes_left(t, now)),
            Some(_) => *f = fresh(now),
            None if now - f.first >= p.window() => *f = fresh(now),
            None => {}
        }
        if f.count >= p.max_failures {
            // Only reachable while other attempts are still being checked.
            return Err(1);
        }
        f.count += 1;
        // Noted before the answer is known: attempts that are still being
        // checked must not look like the own typing errors of somebody else.
        f.tried(name);
        Ok(())
    }

    /// The attempt counted by `begin` failed. True when this blocks the address.
    pub fn fail(&self, p: &Policy, ip: &str, name: &str) -> bool {
        {
            let mut r = self.recent.lock().unwrap();
            r.push_back(Instant::now());
            while r.len() > ATTACK as usize {
                r.pop_front();
            }
        }
        let mut map = self.failures.lock().unwrap();
        if let Some(f) = map.get_mut(&bucket(ip)) {
            f.tried(name);
        }
        match map.get_mut(&bucket(ip)) {
            Some(f) if f.count >= p.max_failures && f.blocked_until.is_none() => {
                f.blocked_until = Some(Instant::now() + MINUTE * p.block_minutes);
                true
            }
            _ => false,
        }
    }

    /// The attempt was not a wrong guess (captcha or 2FA code still missing).
    pub fn refund(&self, ip: &str) {
        if let Some(f) = self.failures.lock().unwrap().get_mut(&bucket(ip)) {
            f.count = f.count.saturating_sub(1);
        }
    }

    /// `name` signed in. This forgives its own typing errors only: somebody
    /// with an account could otherwise guess the passwords of others and reset
    /// the count again and again.
    pub fn signed_in(&self, ip: &str, name: &str) {
        let own = self.failures.lock().unwrap().get(&bucket(ip)).is_some_and(|f| f.name.as_deref().is_some_and(|n| n.is_empty() || n == name));
        if own {
            self.clear(ip);
        } else {
            self.refund(ip);
        }
    }

    pub fn clear(&self, ip: &str) -> bool {
        let mut map = self.failures.lock().unwrap();
        // The list shows IPv6 networks, which `bucket` would not parse.
        map.remove(ip).is_some() || map.remove(&bucket(ip)).is_some()
    }

    fn failed(&self, p: &Policy, ip: &str) -> u32 {
        let map = self.failures.lock().unwrap();
        map.get(&bucket(ip)).filter(|f| f.blocked_until.is_some() || f.first.elapsed() < p.window()).map_or(0, |f| f.count)
    }

    pub fn blocked(&self) -> Vec<Value> {
        let now = Instant::now();
        let map = self.failures.lock().unwrap();
        let mut out: Vec<(u64, &String)> = map.iter().filter_map(|(ip, f)| f.blocked_until.filter(|t| *t > now).map(|t| (minutes_left(t, now), ip))).collect();
        out.sort_by(|a, b| b.cmp(a));
        out.into_iter().take(200).map(|(m, ip)| json!({ "address": ip, "minutes": m })).collect()
    }

    // ---------- request rate ----------

    /// Fixed one-minute window. `Err` holds the seconds until the next one.
    pub fn allow_request(&self, p: &Policy, ip: &str, signed_in: bool) -> Result<(), u64> {
        let limit = match (p.requests_per_minute, signed_in) {
            (0, _) => return Ok(()),
            (n, true) => n,
            (_, false) => ANONYMOUS,
        };
        let now = Instant::now();
        let mut g = self.requests.lock().unwrap();
        let started = match g.0 {
            Some(t) if now - t < MINUTE => t,
            _ => {
                g.1.clear();
                g.0 = Some(now);
                now
            }
        };
        let n = g.1.entry((bucket(ip), signed_in)).or_insert(0);
        *n += 1;
        if *n > limit { Err((MINUTE - (now - started)).as_secs().max(1)) } else { Ok(()) }
    }

    // ---------- captcha ----------

    pub fn captcha_needed(&self, p: &Policy, ip: &str) -> bool {
        p.captcha != Provider::Off && (p.captcha_after == 0 || self.failed(p, ip) >= p.captcha_after)
    }

    /// What the sign-in page needs to know. Never includes the secret.
    pub fn captcha_json(&self, p: &Policy, ip: &str) -> Value {
        if !self.captcha_needed(p, ip) {
            return Value::Null;
        }
        json!({ "provider": p.captcha, "site_key": p.site_key })
    }

    pub fn remember_pass(&self, ip: &str, user: &str) {
        let mut m = self.passed.lock().unwrap();
        m.retain(|_, t| t.elapsed() < CAPTCHA_TTL);
        if m.len() < MAX_ENTRIES {
            m.insert((bucket(ip), user.to_string()), Instant::now());
        }
    }

    pub fn has_pass(&self, ip: &str, user: &str) -> bool {
        self.passed.lock().unwrap().get(&(bucket(ip), user.to_string())).is_some_and(|t| t.elapsed() < CAPTCHA_TTL)
    }

    pub fn drop_pass(&self, ip: &str, user: &str) {
        self.passed.lock().unwrap().remove(&(bucket(ip), user.to_string()));
    }

    pub fn new_picture(&self) -> Value {
        let mut rng = rand::thread_rng();
        let answer: String = (0..5).map(|_| GLYPHS[rng.gen_range(0..GLYPHS.len())].0).collect();
        let id = hex::encode(rng.gen::<[u8; 16]>());
        let svg = draw(&answer);
        let mut m = self.pictures.lock().unwrap();
        m.retain(|_, c| c.made.elapsed() < CAPTCHA_TTL);
        if m.len() >= MAX_ENTRIES {
            if let Some(old) = m.iter().min_by_key(|(_, c)| c.made).map(|(k, _)| k.clone()) {
                m.remove(&old);
            }
        }
        m.insert(id.clone(), Picture { answer, made: Instant::now() });
        json!({ "id": id, "svg": svg })
    }

    /// Each picture can be answered once, right or wrong.
    fn check_picture(&self, token: &str) -> bool {
        let Some((id, text)) = token.split_once(':') else { return false };
        let Some(c) = self.pictures.lock().unwrap().remove(id) else { return false };
        c.made.elapsed() < CAPTCHA_TTL && text.trim().eq_ignore_ascii_case(&c.answer)
    }
}

/// One line per failed sign-in for Fail2Ban, which can then close the whole
/// server to the address (see `shield.rs`).
pub fn report(state: &State, ip: &str) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let Ok(ip) = ip.parse::<IpAddr>() else { return };
    let path = state.cfg.data_path("signin.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 2 * 1024 * 1024) {
        let _ = std::fs::rename(&path, state.cfg.data_path("signin.log.1"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path) {
        let _ = writeln!(f, "{} rspanel: failed sign-in from {}", chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ"), ip.to_canonical());
    }
}

/// Check a captcha answer with whoever issued it.
pub async fn check_captcha(state: &State, p: &Policy, token: &str) -> Res<bool> {
    let token = token.trim();
    if token.is_empty() || token.len() > 16_384 {
        return Ok(false);
    }
    let url = match p.captcha {
        Provider::Off => return Ok(true),
        Provider::Simple => return Ok(state.sessions.guard.check_picture(token)),
        Provider::Recaptcha => "https://www.google.com/recaptcha/api/siteverify",
        Provider::Hcaptcha => "https://api.hcaptcha.com/siteverify",
    };
    let mut form = vec![("secret", p.secret.as_str()), ("response", token)];
    if p.captcha == Provider::Hcaptcha {
        form.push(("sitekey", p.site_key.as_str()));
    }
    let unreachable = |_| AppError::new(StatusCode::BAD_GATEWAY, "The captcha service could not be reached. Try again, or run \"rspanel captcha off\" on the server.");
    let reply: Value = state.http.post(url).timeout(Duration::from_secs(10)).form(&form).send().await.map_err(unreachable)?.json().await.map_err(unreachable)?;
    Ok(reply["success"] == true)
}

// ---------- the panel's own picture ----------

/// Strokes on a 4x6 grid. Look-alikes (0/O, 1/I/L, 5/S, 2/Z, 8/B) are left out.
type Stroke = &'static [(f32, f32)];
const GLYPHS: &[(char, &[Stroke])] = &[
    ('A', &[&[(0., 6.), (2., 0.), (4., 6.)], &[(0.8, 3.8), (3.2, 3.8)]]),
    ('C', &[&[(4., 1.), (3., 0.), (1., 0.), (0., 1.5), (0., 4.5), (1., 6.), (3., 6.), (4., 5.)]]),
    ('E', &[&[(4., 0.), (0., 0.), (0., 6.), (4., 6.)], &[(0., 3.), (3., 3.)]]),
    ('F', &[&[(4., 0.), (0., 0.), (0., 6.)], &[(0., 3.), (3., 3.)]]),
    ('H', &[&[(0., 0.), (0., 6.)], &[(4., 0.), (4., 6.)], &[(0., 3.), (4., 3.)]]),
    ('K', &[&[(0., 0.), (0., 6.)], &[(4., 0.), (0., 3.4)], &[(1.2, 2.6), (4., 6.)]]),
    ('M', &[&[(0., 6.), (0., 0.), (2., 3.5), (4., 0.), (4., 6.)]]),
    ('N', &[&[(0., 6.), (0., 0.), (4., 6.), (4., 0.)]]),
    ('P', &[&[(0., 6.), (0., 0.), (3., 0.), (4., 1.), (4., 2.4), (3., 3.4), (0., 3.4)]]),
    ('R', &[&[(0., 6.), (0., 0.), (3., 0.), (4., 1.), (4., 2.4), (3., 3.4), (0., 3.4)], &[(2., 3.4), (4., 6.)]]),
    ('T', &[&[(0., 0.), (4., 0.)], &[(2., 0.), (2., 6.)]]),
    ('X', &[&[(0., 0.), (4., 6.)], &[(4., 0.), (0., 6.)]]),
    ('Y', &[&[(0., 0.), (2., 3.), (4., 0.)], &[(2., 3.), (2., 6.)]]),
    ('3', &[&[(0., 0.), (4., 0.), (1.8, 2.5), (3.4, 2.8), (4., 4.), (3.2, 5.6), (1.4, 6.), (0., 5.2)]]),
    ('4', &[&[(3., 6.), (3., 0.), (0., 4.), (4., 4.)]]),
    ('6', &[&[(3.6, 0.), (1., 2.), (0., 4.), (1., 6.), (3., 6.), (4., 4.6), (3., 3.), (0.6, 3.2)]]),
    ('7', &[&[(0., 0.), (4., 0.), (1.4, 6.)]]),
    ('9', &[&[(3.4, 2.8), (1., 3.), (0., 1.4), (1., 0.), (3., 0.), (4., 2.), (3., 4.), (0.4, 6.)]]),
];

/// Shuffled, jittered strokes without any text or grouping by character.
fn draw(answer: &str) -> String {
    use rand::seq::SliceRandom;
    let mut rng = rand::thread_rng();
    let mut paths: Vec<String> = Vec::new();
    for (i, ch) in answer.chars().enumerate() {
        let Some((_, strokes)) = GLYPHS.iter().find(|(g, _)| *g == ch) else { continue };
        let (sin, cos) = rng.gen_range(-0.3f32..0.3).sin_cos();
        let scale = rng.gen_range(5.6f32..7.0);
        let (ox, oy) = (28.0 + i as f32 * 41.0 + rng.gen_range(-4.0..4.0), 36.0 + rng.gen_range(-6.0..6.0));
        for stroke in *strokes {
            let d: Vec<String> = stroke.iter().map(|(x, y)| {
                let (x, y) = ((x - 2.0) * scale + rng.gen_range(-1.2f32..1.2), (y - 3.0) * scale + rng.gen_range(-1.2f32..1.2));
                format!("{:.1} {:.1}", ox + x * cos - y * sin, oy + x * sin + y * cos)
            }).collect();
            paths.push(format!("<path d=\"M{}\"/>", d.join("L")));
        }
    }
    for _ in 0..4 {
        let mut p = || format!("{:.1} {:.1}", rng.gen_range(0.0f32..220.0), rng.gen_range(4.0f32..68.0));
        paths.push(format!("<path stroke-width=\"1.5\" d=\"M{}Q{} {}\"/>", p(), p(), p()));
    }
    paths.shuffle(&mut rng);
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 220 72\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"3.2\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{}</svg>", paths.concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> Policy {
        Policy { max_failures: 3, ..Policy::default() }
    }

    #[test]
    fn blocks_after_the_limit_and_can_be_cleared() {
        let (g, p) = (Guard::default(), policy());
        for i in 0..3 {
            assert!(g.begin(&p, "203.0.113.9", "a").is_ok());
            assert_eq!(g.fail(&p, "203.0.113.9", "a"), i == 2);
        }
        assert_eq!(g.begin(&p, "203.0.113.9", "a"), Err(15));
        assert!(g.begin(&p, "203.0.113.10", "a").is_ok(), "other addresses are unaffected");
        assert_eq!(g.blocked().len(), 1);
        assert!(g.clear("203.0.113.9"));
        assert!(g.begin(&p, "203.0.113.9", "a").is_ok());
    }

    #[test]
    fn spread_attacks_and_replayed_codes() {
        let (g, p) = (Guard::default(), policy());
        for i in 0..39 {
            g.fail(&p, &format!("203.0.113.{i}"), "a");
        }
        assert!(!g.under_attack());
        g.fail(&p, "203.0.113.200", "a");
        assert!(g.under_attack());
        assert!(g.first_use(1, "123456") && !g.first_use(1, " 123456") && g.first_use(2, "123456"));
    }

    #[test]
    fn parallel_attempts_cannot_pass_the_limit() {
        let (g, p) = (Guard::default(), policy());
        let ok = (0..50).filter(|_| g.begin(&p, "203.0.113.9", "a").is_ok()).count();
        assert_eq!(ok, 3);
    }

    #[test]
    fn missing_code_does_not_count() {
        let (g, p) = (Guard::default(), policy());
        for _ in 0..20 {
            assert!(g.begin(&p, "203.0.113.9", "a").is_ok());
            g.refund("203.0.113.9");
        }
    }

    #[test]
    fn ipv6_is_counted_per_network() {
        assert_eq!(bucket("2001:db8:1:2:3::4"), bucket("2001:db8:1:2:ffff::1"));
        assert_ne!(bucket("2001:db8:1:2::1"), bucket("2001:db8:1:3::1"));
        assert_eq!(bucket("::ffff:203.0.113.9"), "203.0.113.9");
        let (g, p) = (Guard::default(), policy());
        for _ in 0..3 {
            let _ = g.begin(&p, "2001:db8::1", "a");
            g.fail(&p, "2001:db8::1", "a");
        }
        let shown = g.blocked()[0]["address"].as_str().unwrap().to_string();
        assert!(g.clear(&shown), "the listed form can be unblocked");
    }

    #[test]
    fn request_limit_separates_visitors_from_users() {
        let (g, p) = (Guard::default(), Policy { requests_per_minute: 120, ..Policy::default() });
        assert_eq!((0..200).filter(|_| g.allow_request(&p, "1.1.1.1", false).is_ok()).count(), 60);
        assert_eq!((0..200).filter(|_| g.allow_request(&p, "1.1.1.1", true).is_ok()).count(), 120);
        let off = Policy { requests_per_minute: 0, ..Policy::default() };
        assert!((0..2000).all(|_| g.allow_request(&off, "1.1.1.1", true).is_ok()));
    }

    #[test]
    fn a_picture_is_answered_once() {
        let g = Guard::default();
        let id = g.new_picture()["id"].as_str().unwrap().to_string();
        let answer = g.pictures.lock().unwrap()[&id].answer.clone();
        assert!(g.check_picture(&format!("{id}: {} ", answer.to_lowercase())));
        assert!(!g.check_picture(&format!("{id}:{answer}")), "no second use");
        let id = g.new_picture()["id"].as_str().unwrap().to_string();
        let answer = g.pictures.lock().unwrap()[&id].answer.clone();
        assert!(!g.check_picture(&format!("{id}:nope")));
        assert!(!g.check_picture(&format!("{id}:{answer}")), "a wrong answer uses it up");
        assert!(!draw("ACE34").contains("text"));
    }

    #[test]
    fn captcha_appears_after_failures() {
        let g = Guard::default();
        let p = Policy { captcha: Provider::Simple, captcha_after: 2, ..Policy::default() };
        assert!(!g.captcha_needed(&p, "1.1.1.1"));
        for _ in 0..2 {
            let _ = g.begin(&p, "1.1.1.1", "a");
        }
        assert!(g.captcha_needed(&p, "1.1.1.1"));
        assert!(!g.captcha_needed(&p, "2.2.2.2"));
    }

    #[test]
    fn policy_validation() {
        assert!(Policy::default().validate().is_ok());
        assert!(Policy { max_failures: 0, ..Policy::default() }.validate().is_err());
        assert!(Policy { requests_per_minute: 10, ..Policy::default() }.validate().is_err());
        assert!(Policy { captcha: Provider::Simple, captcha_after: 8, ..Policy::default() }.validate().is_err());
        assert!(Policy { captcha: Provider::Hcaptcha, ..Policy::default() }.validate().is_err());
        // Settings written by a later or earlier version still load.
        let p: Policy = serde_json::from_str("{\"max_failures\":5,\"extra\":1}").unwrap();
        assert_eq!((p.max_failures, p.block_minutes), (5, 15));
    }

    #[test]
    fn one_account_cannot_reset_the_count_for_another() {
        let (g, p) = (Guard::default(), Policy::default());
        for _ in 0..3 {
            g.begin(&p, "9.9.9.9", "admin").unwrap();
            g.fail(&p, "9.9.9.9", "admin");
        }
        g.begin(&p, "9.9.9.9", "mallory").unwrap();
        g.signed_in("9.9.9.9", "mallory");
        assert_eq!(g.failed(&p, "9.9.9.9"), 3);
        g.begin(&p, "9.9.9.9", "admin").unwrap();
        g.signed_in("9.9.9.9", "admin");
        assert_eq!(g.failed(&p, "9.9.9.9"), 3, "two names were tried, so nothing is forgiven");
        // Guesses that are still being checked count as well.
        g.begin(&p, "8.8.8.8", "admin").unwrap();
        g.begin(&p, "8.8.8.8", "mallory").unwrap();
        g.signed_in("8.8.8.8", "mallory");
        assert_eq!(g.failed(&p, "8.8.8.8"), 1);
        // Own typing errors are forgiven.
        for _ in 0..3 {
            g.begin(&p, "7.7.7.7", "admin").unwrap();
            g.fail(&p, "7.7.7.7", "admin");
        }
        g.begin(&p, "7.7.7.7", "admin").unwrap();
        g.signed_in("7.7.7.7", "admin");
        assert_eq!(g.failed(&p, "7.7.7.7"), 0);
    }
}
