//! Sign-in with a passkey (WebAuthn). The authenticator checks the person with
//! a fingerprint, face or PIN, so a passkey replaces both the password and the
//! two-step code. Only the public key is stored here.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, StatusCode};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use rand::RngCore;
use ring::signature::{self, UnparsedPublicKey};
use serde::Deserialize;
use serde_json::{json, Value};
use x509_parser::prelude::FromDer;

use crate::model::config::State;
use crate::model::db::Passkey;
use crate::model::err::{AppError, Res};

const TTL: Duration = Duration::from_secs(300);
const ES256: i64 = -7;
const ED25519: i64 = -8;
const RS256: i64 = -257;

/// Open challenges: value -> (account that registers, or None for a sign-in).
static CHALLENGES: Mutex<Option<HashMap<String, (Option<i64>, Instant)>>> = Mutex::new(None);

fn challenge(user: Option<i64>) -> Res<String> {
    let mut raw = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut raw);
    let c = B64.encode(raw);
    let mut all = CHALLENGES.lock().unwrap();
    let map = all.get_or_insert_with(HashMap::new);
    map.retain(|_, v| v.1.elapsed() < TTL);
    if map.len() > 5000 {
        return Err(AppError::new(StatusCode::TOO_MANY_REQUESTS, "too many sign-ins in progress; try again shortly"));
    }
    map.insert(c.clone(), (user, Instant::now()));
    Ok(c)
}

fn take(c: &str, user: Option<i64>) -> bool {
    let mut all = CHALLENGES.lock().unwrap();
    all.get_or_insert_with(HashMap::new).remove(c).is_some_and(|(u, at)| u == user && at.elapsed() < TTL)
}

/// Name passkeys are bound to: the host in the address bar. Browsers refuse
/// plain IP addresses and pages without HTTPS (except localhost).
pub fn rp_id(headers: &HeaderMap) -> Option<String> {
    let host = headers.get("host")?.to_str().ok()?;
    let name = host.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(host, |h| h.0).to_lowercase();
    (name.parse::<std::net::IpAddr>().is_err() && !name.starts_with('[') && !name.is_empty()).then_some(name)
}

fn need_rp(headers: &HeaderMap) -> Res<String> {
    rp_id(headers).ok_or_else(|| AppError::bad("passkeys need a domain name; open the panel through one"))
}

pub fn start_register(state: &State, headers: &HeaderMap, id: i64, username: &str) -> Res<Value> {
    let rp = need_rp(headers)?;
    let used: Vec<Value> = state.db.passkey_ids(id)?.iter().map(|c| json!({ "type": "public-key", "id": B64.encode(c) })).collect();
    let algs = [ES256, ED25519, RS256].map(|alg| json!({ "type": "public-key", "alg": alg }));
    Ok(json!({
        "challenge": challenge(Some(id))?,
        "rp": { "id": rp, "name": "RS Panel" },
        "user": { "id": B64.encode(format!("rspanel-{id}")), "name": username, "displayName": username },
        "pubKeyCredParams": algs,
        "excludeCredentials": used,
        "authenticatorSelection": { "residentKey": "required", "requireResidentKey": true, "userVerification": "required" },
        "attestation": "none",
        "timeout": TTL.as_millis() as u64,
    }))
}

pub fn start_login(headers: &HeaderMap) -> Res<Value> {
    Ok(json!({ "challenge": challenge(None)?, "rpId": need_rp(headers)?, "userVerification": "required", "timeout": TTL.as_millis() as u64 }))
}

#[derive(Deserialize)]
pub struct Reply {
    /// Credential id.
    pub id: String,
    pub client_data: String,
    pub auth_data: String,
    #[serde(default)]
    pub public_key: String,
    #[serde(default)]
    pub alg: i64,
    #[serde(default)]
    pub signature: String,
}

fn denied(msg: &str) -> AppError {
    AppError::new(StatusCode::UNAUTHORIZED, msg)
}

fn bytes(s: &str) -> Res<Vec<u8>> {
    B64.decode(s).map_err(|_| AppError::bad("invalid passkey data"))
}

/// Checks shared by both steps. Returns the authenticator data.
fn check(r: &Reply, kind: &str, rp: &str, user: Option<i64>) -> Res<Vec<u8>> {
    #[derive(Deserialize)]
    struct Client {
        #[serde(rename = "type")]
        kind: String,
        challenge: String,
        origin: String,
        #[serde(rename = "crossOrigin", default)]
        cross: bool,
    }
    let c: Client = serde_json::from_slice(&bytes(&r.client_data)?).map_err(|_| AppError::bad("invalid passkey data"))?;
    if !take(&c.challenge, user) {
        return Err(denied("this passkey request expired; try again"));
    }
    let host = c.origin.split_once("://").filter(|(s, _)| *s == "https" || rp == "localhost").map(|(_, h)| h.split(':').next().unwrap_or(h).to_lowercase());
    if c.kind != kind || c.cross || host.as_deref() != Some(rp) {
        return Err(denied("the passkey answered for another address"));
    }
    let a = bytes(&r.auth_data)?;
    let hash = ring::digest::digest(&ring::digest::SHA256, rp.as_bytes());
    if a.len() < 37 || a[..32] != *hash.as_ref() {
        return Err(denied("the passkey answered for another address"));
    }
    // User present, and verified by fingerprint, face or PIN.
    if a[32] & 0b101 != 0b101 {
        return Err(denied("the device did not confirm who you are"));
    }
    Ok(a)
}

fn counter(a: &[u8]) -> i64 {
    u32::from_be_bytes([a[33], a[34], a[35], a[36]]) as i64
}

/// Key material in the form `ring` expects.
fn raw_key(alg: i64, spki: &[u8]) -> Res<Vec<u8>> {
    let bad = || AppError::bad("this kind of passkey is not supported");
    let (_, info) = x509_parser::x509::SubjectPublicKeyInfo::from_der(spki).map_err(|_| bad())?;
    let key = info.subject_public_key.data.to_vec();
    let ok = match alg {
        ES256 => key.len() == 65 && key[0] == 4,
        ED25519 => key.len() == 32,
        RS256 => key.len() >= 260,
        _ => false,
    };
    if ok { Ok(key) } else { Err(bad()) }
}

fn verify(alg: i64, key: &[u8], message: &[u8], sig: &[u8]) -> bool {
    let algorithm: &dyn signature::VerificationAlgorithm = match alg {
        ES256 => &signature::ECDSA_P256_SHA256_ASN1,
        ED25519 => &signature::ED25519,
        RS256 => &signature::RSA_PKCS1_2048_8192_SHA256,
        _ => return false,
    };
    UnparsedPublicKey::new(algorithm, key).verify(message, sig).is_ok()
}

pub fn finish_register(state: &State, headers: &HeaderMap, id: i64, name: &str, r: &Reply) -> Res<()> {
    let rp = need_rp(headers)?;
    let a = check(r, "webauthn.create", &rp, Some(id))?;
    let cred = bytes(&r.id)?;
    // The new credential's id is part of what the authenticator reported.
    let len = if a.len() >= 55 { u16::from_be_bytes([a[53], a[54]]) as usize } else { 0 };
    if a[32] & 0x40 == 0 || cred.is_empty() || cred.len() > 1023 || a.get(55..55 + len) != Some(cred.as_slice()) {
        return Err(AppError::bad("invalid passkey data"));
    }
    if state.db.passkeys(id)?.len() >= 20 {
        return Err(AppError::bad("an account can have at most 20 passkeys"));
    }
    if state.db.find_passkey(&cred)?.is_some() {
        return Err(AppError::bad("this passkey is already registered"));
    }
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
    let key = Passkey { id: 0, user_id: id, public_key: raw_key(r.alg, &bytes(&r.public_key)?)?, alg: r.alg, counter: counter(&a), rp_id: rp };
    state.db.add_passkey(&key, &cred, if name.is_empty() { "Passkey" } else { &name })
}

/// Returns the account the passkey belongs to.
pub fn finish_login(state: &State, headers: &HeaderMap, r: &Reply) -> Res<i64> {
    let rp = need_rp(headers)?;
    let a = check(r, "webauthn.get", &rp, None)?;
    let key = state.db.find_passkey(&bytes(&r.id)?)?.filter(|k| k.rp_id == rp).ok_or_else(|| denied("this passkey is not registered here"))?;
    let mut message = a.clone();
    message.extend_from_slice(ring::digest::digest(&ring::digest::SHA256, &bytes(&r.client_data)?).as_ref());
    if !verify(key.alg, &key.public_key, &message, &bytes(&r.signature)?) {
        return Err(denied("this passkey was not accepted"));
    }
    // Synced passkeys always report 0. A counter that goes back means a copy.
    let n = counter(&a);
    if (n != 0 || key.counter != 0) && n <= key.counter {
        return Err(denied("this passkey looks like a copy and was refused"));
    }
    state.db.touch_passkey(key.id, n)?;
    Ok(key.user_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::KeyPair;

    fn reply(origin: &str, rp: &str, flags: u8, c: &str) -> Reply {
        let mut a = ring::digest::digest(&ring::digest::SHA256, rp.as_bytes()).as_ref().to_vec();
        a.extend([flags, 0, 0, 0, 9]);
        let client = json!({ "type": "webauthn.get", "challenge": c, "origin": origin });
        Reply { id: String::new(), client_data: B64.encode(client.to_string()), auth_data: B64.encode(a), public_key: String::new(), alg: 0, signature: String::new() }
    }

    #[test]
    fn replies_are_bound_to_address_challenge_and_person() {
        let ok = challenge(None).unwrap();
        assert_eq!(counter(&check(&reply("https://p.example.com:13248", "p.example.com", 5, &ok), "webauthn.get", "p.example.com", None).unwrap()), 9);
        // Used once only.
        assert!(check(&reply("https://p.example.com", "p.example.com", 5, &ok), "webauthn.get", "p.example.com", None).is_err());
        for (origin, rp, flags) in [("https://evil.com", "p.example.com", 5), ("https://p.example.com", "evil.com", 5), ("https://p.example.com", "p.example.com", 1), ("http://p.example.com", "p.example.com", 5)] {
            let c = challenge(None).unwrap();
            assert!(check(&reply(origin, rp, flags, &c), "webauthn.get", "p.example.com", None).is_err(), "{origin} {rp} {flags}");
        }
        // A registration challenge cannot be used to sign in.
        let c = challenge(Some(1)).unwrap();
        assert!(check(&reply("https://p.example.com", "p.example.com", 5, &c), "webauthn.get", "p.example.com", None).is_err());
    }

    #[test]
    fn signatures() {
        let rng = ring::rand::SystemRandom::new();
        let doc = signature::EcdsaKeyPair::generate_pkcs8(&signature::ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let pair = signature::EcdsaKeyPair::from_pkcs8(&signature::ECDSA_P256_SHA256_ASN1_SIGNING, doc.as_ref(), &rng).unwrap();
        let sig = pair.sign(&rng, b"hello").unwrap();
        assert!(verify(ES256, pair.public_key().as_ref(), b"hello", sig.as_ref()));
        assert!(!verify(ES256, pair.public_key().as_ref(), b"hallo", sig.as_ref()));
    }

    #[test]
    fn hosts() {
        let h = |v: &str| { let mut m = HeaderMap::new(); m.insert("host", v.parse().unwrap()); rp_id(&m) };
        assert_eq!(h("P.example.com:13248").as_deref(), Some("p.example.com"));
        assert_eq!(h("203.0.113.5:80"), None);
        assert_eq!(h("[::1]:80"), None);
    }
}
