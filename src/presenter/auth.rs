//! Authentication use-cases: first-run bootstrap, login (rate limit, captcha,
//! password and TOTP) and logout. Session tokens are returned to the view, which owns
//! the cookie and the HTTP status handling.

use axum::http::StatusCode;

use crate::model::auth;
use crate::model::config::State;
use crate::model::db::User;
use crate::model::err::{AppError, Res};
use crate::model::{guard, notify, second};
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
/// issue a session. `captcha_required`, `second_required` and `email_sent` ask for
/// one more step.
pub async fn login(
    state: &State,
    username: &str,
    password: &str,
    totp: Option<&str>,
    send_email: bool,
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
    if let Err(minutes) = guard.begin(&policy, ip, username) {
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
        if guard.fail(&policy, ip, user) {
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
    let methods = second::methods(&state.db, &user)?;
    let mut how = "the password";
    if !methods.is_empty() {
        // Until the code is right, the solved captcha counts for this step too.
        let wait = || {
            guard.remember_pass(ip, username);
            guard.refund(ip);
        };
        let code = totp.map(str::trim).filter(|c| !c.is_empty());
        if send_email && methods.contains(&"email") {
            wait();
            let to = state.db.second(user.id)?.email;
            let shown = second::send(state, &user, &to).await?;
            return Err(denied(&format!("email_sent:{shown}")));
        }
        let Some(code) = code else {
            wait();
            return Err(denied(&format!("second_required:{}", methods.join(","))));
        };
        match second::check(state, &user, code)? {
            Some(kind) => how = kind,
            None => return failed(&user.username, "login_totp_failed", "This code is not right, or it has expired."),
        }
    }
    guard.drop_pass(ip, username);
    enter(state, user, ip, portal, how, None)
}

/// Last step of every way to sign in: is this account allowed, and here?
fn enter(state: &State, user: User, ip: &str, portal: Option<i64>, how: &str, link: Option<String>) -> Res<Login> {
    let guard = &state.sessions.guard;
    guard.signed_in(ip, &user.username);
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
    state.db.audit(&user.username, "login", &if link.is_some() { format!("{ip} with {how}") } else { ip.to_string() })?;
    let token = state.sessions.create_for(user.id, &user.username, link);
    notify::signed_in(state, &user.username, ip, how);
    Ok(Login { user, token })
}

/// Sign in from a linked panel, as the administrator who allowed it. The other
/// panel has proven itself with its key, see `model::link`.
pub fn login_linked(state: &State, ticket: &str, ip: &str) -> Res<Login> {
    let guard = &state.sessions.guard;
    let policy = guard.policy(&state.db);
    if let Err(minutes) = guard.begin(&policy, ip, "(link)") {
        return Err(AppError::new(StatusCode::TOO_MANY_REQUESTS, format!("Too many failed sign-ins from your address. Try again in {minutes} min.")));
    }
    let gone = || AppError::new(StatusCode::UNAUTHORIZED, "session expired");
    match crate::model::link::redeem(state, ticket) {
        Ok(link) => {
            let (user, _) = state.db.find_user_by_id(link.admin.ok_or_else(gone)?)?.ok_or_else(gone)?;
            if state.db.account(user.id)?.is_none_or(|a| a.sub) {
                return Err(gone());
            }
            guard.refund(ip);
            enter(state, user, ip, None, &format!("the linked panel {}", link.name), Some(link.id))
        }
        Err(e) => {
            guard.fail(&policy, ip, "(link)");
            state.db.audit("link", "login_failed", ip)?;
            Err(e)
        }
    }
}

/// Sign in with a passkey. It already proves device and person, so neither a
/// captcha nor a two-step code is asked for.
pub fn login_passkey(state: &State, headers: &axum::http::HeaderMap, reply: &crate::model::passkey::Reply, ip: &str, portal: Option<i64>) -> Res<Login> {
    let guard = &state.sessions.guard;
    let policy = guard.policy(&state.db);
    if let Err(minutes) = guard.begin(&policy, ip, "(passkey)") {
        return Err(AppError::new(StatusCode::TOO_MANY_REQUESTS, format!("Too many failed sign-ins from your address. Try again in {minutes} min.")));
    }
    match crate::model::passkey::finish_login(state, headers, reply) {
        Ok(id) => {
            let (user, _) = state.db.find_user_by_id(id)?.ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "session expired"))?;
            enter(state, user, ip, portal, "a passkey", None)
        }
        Err(e) => {
            guard.fail(&policy, ip, "(passkey)");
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
