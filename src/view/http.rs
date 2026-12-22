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
        let token = token_from_headers(&parts.headers);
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

fn unauthorized(msg: &str) -> Response {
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
