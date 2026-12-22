//! Authentication use-cases: first-run bootstrap, login (password, rate limit
//! and TOTP) and logout. Session tokens are returned to the view, which owns
//! the cookie and the HTTP status handling.

use axum::http::StatusCode;

use crate::model::auth;
use crate::model::config::State;
use crate::model::db::User;
use crate::model::err::{AppError, Res};
use crate::presenter::accounts;

pub struct Login {
    pub user: User,
    pub token: String,
}

/// Create the very first account and log it in. Fails once a user exists.
pub fn bootstrap(state: &State, username: &str, password: &str) -> Res<Login> {
    if state.db.user_count()? > 0 {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "panel already has a user; use /api/auth/login",
        ));
    }
    let user = accounts::create(&state.db, username, password)?;
    state.db.audit(&user.username, "bootstrap", "")?;
    let token = state.sessions.create(user.id, &user.username);
    Ok(Login { user, token })
}

/// Verify credentials, apply the per-IP rate limit and issue a session.
pub fn login(
    state: &State,
    username: &str,
    password: &str,
    totp: Option<&str>,
    ip: &str,
) -> Res<Login> {
    if !state.sessions.allow_login_attempt(ip) {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too many failed attempts, try again later",
        ));
    }
    let Some((user, hash)) = state.db.find_user(username)? else {
        state.sessions.record_login_failure(ip);
        state.db.audit(username, "login_failed", ip)?;
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "invalid username or password",
        ));
    };
    if !auth::verify_password(password, &hash) {
        state.sessions.record_login_failure(ip);
        state.db.audit(&user.username, "login_failed", ip)?;
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "invalid username or password",
        ));
    }
    if user.totp_enabled {
        let Some(secret) = user.totp_secret.as_deref() else {
            return Err(AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "TOTP is enabled but no secret is stored",
            ));
        };
        let Some(code) = totp else {
            return Err(AppError::new(
                StatusCode::UNAUTHORIZED,
                "totp_required",
            ));
        };
        if !auth::verify_totp(secret, code) {
            state.sessions.record_login_failure(ip);
            state.db.audit(&user.username, "login_totp_failed", ip)?;
            return Err(AppError::new(
                StatusCode::UNAUTHORIZED,
                "invalid TOTP code",
            ));
        }
    }
    state.sessions.clear_login_failures(ip);
    let token = state.sessions.create(user.id, &user.username);
    state.db.audit(&user.username, "login", ip)?;
    Ok(Login { user, token })
}

/// Drop a session token, ignoring unknown ones.
pub fn logout(state: &State, token: Option<&str>) {
    if let Some(token) = token {
        state.sessions.remove(token);
    }
}
