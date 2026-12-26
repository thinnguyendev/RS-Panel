//! Authentication use-cases: first-run bootstrap, login (rate limit, captcha,
//! password and TOTP) and logout. Session tokens are returned to the view, which owns
//! the cookie and the HTTP status handling.

use axum::http::StatusCode;

use crate::model::auth;
use crate::model::config::State;
use crate::model::db::User;
use crate::model::err::{AppError, Res};
use crate::model::guard;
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

/// Verify the captcha and the credentials, apply the per-address limit and
/// issue a session. `captcha_required` and `totp_required` ask for one more step.
pub async fn login(
    state: &State,
    username: &str,
    password: &str,
    totp: Option<&str>,
    captcha: Option<&str>,
    ip: &str,
    portal: Option<i64>,
) -> Res<Login> {
    let denied = |msg: &str| AppError::new(StatusCode::UNAUTHORIZED, msg);
    // Names end up in the activity log; no real one is longer than this.
    if username.len() > 64 || username.chars().any(char::is_control) || password.len() > 1024 {
        return Err(denied("invalid username or password"));
    }
    let guard = &state.sessions.guard;
    let policy = guard.sign_in_policy(&state.db);
    let needs_captcha = guard.captcha_needed(&policy, ip) && !guard.has_pass(ip, username);
    if let Err(minutes) = guard.begin(&policy, ip) {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            format!("Too many failed sign-ins from your address. Try again in {minutes} min."),
        ));
    }
    if needs_captcha {
        let solved = match captcha {
            Some(token) => guard::check_captcha(state, &policy, token).await,
            None => Err(denied("captcha_required")),
        };
        // Not a password guess, so it does not count towards the block.
        if !matches!(solved, Ok(true)) {
            guard.refund(ip);
        }
        if !solved? {
            return Err(denied("The captcha answer was not accepted. Try again."));
        }
    }
    let failed = |user: &str, action: &str, msg: &str| -> Res<Login> {
        state.db.audit(user, action, ip)?;
        guard::report(state, ip);
        if guard.fail(&policy, ip) {
            state.db.audit(user, "login_blocked", &format!("{ip} for {} min", policy.block_minutes))?;
        }
        Err(denied(msg))
    };
    let Some((user, hash)) = state.db.find_user(username)? else {
        // Same work as for a real account, so the time does not tell names apart.
        auth::verify_nothing(password);
        return failed(username, "login_failed", "invalid username or password");
    };
    if !auth::verify_password(password, &hash) {
        return failed(&user.username, "login_failed", "invalid username or password");
    }
    if user.totp_enabled {
        let Some(secret) = user.totp_secret.as_deref() else {
            return Err(AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "TOTP is enabled but no secret is stored",
            ));
        };
        let Some(code) = totp else {
            // The captcha is spent; do not ask for another with the code.
            guard.remember_pass(ip, username);
            guard.refund(ip);
            return Err(denied("totp_required"));
        };
        if !auth::verify_totp(secret, code) || !guard.first_use(user.id, code) {
            return failed(&user.username, "login_totp_failed", "invalid TOTP code");
        }
    }
    guard.drop_pass(ip, username);
    enter(state, user, ip, portal)
}

/// Last step of every way to sign in: is this account allowed, and here?
fn enter(state: &State, user: User, ip: &str, portal: Option<i64>) -> Res<Login> {
    let guard = &state.sessions.guard;
    guard.clear(ip);
    let account = state.db.account(user.id)?.ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "invalid username or password"))?;
    let here = match portal {
        Some(id) => account.id == id,
        // An account with a port of its own signs in there and nowhere else.
        None => !account.sub || account.profile.port.is_none(),
    };
    if !here {
        state.db.audit(&user.username, "login_failed", &format!("{ip} (wrong address)"))?;
        return Err(AppError::new(StatusCode::FORBIDDEN, "This account cannot sign in at this address."));
    }
    if account.profile.suspended {
        return Err(AppError::new(StatusCode::FORBIDDEN, "This account is suspended. Contact your administrator."));
    }
    let token = state.sessions.create(user.id, &user.username);
    state.db.audit(&user.username, "login", ip)?;
    Ok(Login { user, token })
}

/// Sign in with a passkey. It already proves device and person, so neither a
/// captcha nor a two-step code is asked for.
pub fn login_passkey(state: &State, headers: &axum::http::HeaderMap, reply: &crate::model::passkey::Reply, ip: &str, portal: Option<i64>) -> Res<Login> {
    let guard = &state.sessions.guard;
    let policy = guard.policy(&state.db);
    if let Err(minutes) = guard.begin(&policy, ip) {
        return Err(AppError::new(StatusCode::TOO_MANY_REQUESTS, format!("Too many failed sign-ins from your address. Try again in {minutes} min.")));
    }
    match crate::model::passkey::finish_login(state, headers, reply) {
        Ok(id) => {
            let (user, _) = state.db.find_user_by_id(id)?.ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "session expired"))?;
            enter(state, user, ip, portal)
        }
        Err(e) => {
            guard.fail(&policy, ip);
            guard::report(state, ip);
            state.db.audit("passkey", "login_failed", ip)?;
            Err(e)
        }
    }
}

/// Drop a session token, ignoring unknown ones.
pub fn logout(state: &State, token: Option<&str>) {
    if let Some(token) = token {
        state.sessions.remove(token);
    }
}
