//! HTTP-facing authentication plumbing: session cookie parsing/issuing, the
//! `AuthUser` extractor, client-IP resolution and the Origin guard.
//!
//! The rules themselves (hashing, TOTP, sessions, rate limiting) live in
//! `model::auth`; only the HTTP adaptation lives here.

use std::net::IpAddr;

use axum::extract::FromRequestParts;
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::model::err::AppError;

pub const COOKIE_NAME: &str = "rspanel_session";

/// Identity of the signed-in user, extracted from the session cookie or a
/// `Bearer` token.
/// Present on requests that came in through a sub account's own port.
#[derive(Clone, Copy)]
pub struct Portal(pub i64);

/// Ordinary routes take administrators only. The gate in front of `/api/my`
/// puts a checked sub account into the request; nothing else lets one in.
#[derive(Debug, Clone, Serialize)]
pub struct AuthUser {
    pub id: i64,
    pub username: String,
}

impl FromRequestParts<std::sync::Arc<crate::model::config::AppState>> for AuthUser {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &std::sync::Arc<crate::model::config::AppState>,
    ) -> Result<Self, Self::Rejection> {
        if let Some(u) = parts.extensions.get::<AuthUser>() {
            return Ok(u.clone());
        }
        let token = token_from_headers(&parts.headers);
        let Some(token) = token else {
            return Err(unauthorized("authentication required"));
        };
        let Some(sess) = state.sessions.get(&token) else {
            return Err(unauthorized("session expired"));
        };
        match state.db.account(sess.user_id) {
            Ok(Some(a)) if !a.sub => Ok(AuthUser { id: a.id, username: a.username }),
            Ok(Some(_)) => Err((StatusCode::FORBIDDEN, axum::Json(serde_json::json!({ "error": "your account does not allow this" }))).into_response()),
            _ => Err(unauthorized("session expired")),
        }
    }
}

/// Session token from the cookie or an `Authorization: Bearer` header.
pub fn token_from_headers(headers: &HeaderMap) -> Option<String> {
    get_cookie(headers, COOKIE_NAME).or_else(|| {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(|s| s.to_string())
    })
}

/// Parse one cookie value out of the request.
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

/// `Set-Cookie` value for the session, scoped to the entrance path.
pub fn session_cookie(value: &str, max_age: i64, secure: bool, path: &str) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    let s = format!(
        "{COOKIE_NAME}={value}; Path={path}; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}"
    );
    HeaderValue::from_str(&s).unwrap()
}

/// Programs of sub accounts reach the panel from this server, where a proxy
/// would be believed. Their word about somebody else's address is not.
pub fn from_account(peer: std::net::SocketAddr) -> bool {
    if !peer.ip().to_canonical().is_loopback() {
        return false;
    }
    let ours: Vec<u32> = std::fs::read_to_string("/etc/passwd").unwrap_or_default().lines().filter_map(account_uid).collect();
    !ours.is_empty()
        && ["/proc/net/tcp", "/proc/net/tcp6"].iter().any(|f| std::fs::read_to_string(f).unwrap_or_default().lines().skip(1).filter_map(|l| socket_uid(l, peer.port())).any(|u| ours.contains(&u)))
}
/// "rsp12:x:1005:..." are the accounts' Linux users.
fn account_uid(line: &str) -> Option<u32> {
    let mut f = line.split(':');
    let id = f.next()?.strip_prefix("rsp")?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| f.nth(1)?.parse().ok()).flatten()
}
/// Owner of the connection that uses this port on our side of the line.
fn socket_uid(line: &str, port: u16) -> Option<u32> {
    let f: Vec<&str> = line.split_whitespace().collect();
    let local = u16::from_str_radix(f.get(1)?.rsplit(':').next()?, 16).ok()?;
    if local == port { f.get(7)?.parse().ok() } else { None }
}

/// Compute the effective client IP, honoring X-Forwarded-For only when
/// `trust_proxy` is enabled and the connection comes from this server or a
/// private network. A visitor who reaches the port directly could write
/// anything into the header.
///
/// Proxies append the address they saw to the end of the list, so only the
/// last entry comes from our own proxy. Everything before it is supplied by the
/// client and must never be used for rate limiting or the audit log.
pub fn client_ip(headers: &HeaderMap, peer: Option<IpAddr>, trust_proxy: bool) -> String {
    if trust_proxy && peer.is_none_or(|p| !crate::model::net::is_public(p)) {
        let last = headers
            .get_all("x-forwarded-for")
            .iter()
            .next_back()
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .and_then(|v| v.trim().parse::<IpAddr>().ok());
        if let Some(ip) = last {
            return ip.to_string();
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

/// The configured origin applies to the main address; the panel's own domain is
/// allowed next to it.
pub fn origin_allowed(state: &crate::model::config::State, headers: &HeaderMap) -> bool {
    let fixed = state.cfg.allowed_origin.as_deref();
    if origin_ok(headers, fixed) {
        return true;
    }
    let domain = crate::model::gateway::panel_domain(state);
    fixed.is_some() && !domain.is_empty() && headers.get(header::ORIGIN).is_some_and(|o| o.as_bytes() == format!("https://{domain}").as_bytes()) && origin_ok(headers, None)
}

pub fn unauthorized(msg: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(serde_json::json!({ "error": msg })),
    )
        .into_response()
}

impl From<AppError> for Response {
    fn from(e: AppError) -> Response {
        e.into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xff(values: &[&str]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for v in values {
            h.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn finds_who_connected() {
        let l = "   1: 0100007F:C350 0100007F:46A0 01 00000000:00000000 00:00000000 00000000  1005        0 12345 1 0000000000000000 20 4 30 10 -1";
        assert_eq!((socket_uid(l, 50000), socket_uid(l, 18080)), (Some(1005), None));
        assert_eq!((account_uid("rsp3:x:1005:1005::/x:/bin/false"), account_uid("rspanel:x:7:7::/:/x"), account_uid("www:x:33:33::/:/x")), (Some(1005), None, None));
    }

    #[test]
    fn client_ip_ignores_spoofed_forwarded_entries() {
        let peer = Some("127.0.0.1".parse().unwrap());
        // The client sent "1.2.3.4"; Nginx appended the real address.
        assert_eq!(client_ip(&xff(&["1.2.3.4, 203.0.113.9"]), peer, true), "203.0.113.9");
        assert_eq!(client_ip(&xff(&["1.2.3.4", "203.0.113.9"]), peer, true), "203.0.113.9");
        assert_eq!(client_ip(&xff(&["203.0.113.9"]), peer, true), "203.0.113.9");
        assert_eq!(client_ip(&xff(&["2001:db8::1"]), peer, true), "2001:db8::1");
        // Unusable last entry: fall back to the peer, not to an earlier entry.
        assert_eq!(client_ip(&xff(&["1.2.3.4, junk"]), peer, true), "127.0.0.1");
        assert_eq!(client_ip(&xff(&["1.2.3.4"]), peer, false), "127.0.0.1");
        assert_eq!(client_ip(&HeaderMap::new(), None, true), "unknown");
        // Not through the proxy: the header is the visitor's own invention.
        assert_eq!(client_ip(&xff(&["1.2.3.4"]), Some("198.41.0.4".parse().unwrap()), true), "198.41.0.4");
    }
}
