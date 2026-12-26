//! Account use-cases shared by the HTTP API and the CLI: creating accounts,
//! renaming, password changes and TOTP lifecycle. The callers (views) decide
//! how results are rendered and which audit label to record.

use axum::http::StatusCode;

use crate::model::auth;
use crate::model::db::{Db, User};
use crate::model::err::{AppError, Res};

pub fn validate_username(u: &str) -> Res<()> {
    auth::validate_username(u).map_err(AppError::bad)
}

pub fn validate_password(p: &str) -> Res<()> {
    auth::validate_password(p).map_err(AppError::bad)
}

pub fn list(db: &Db) -> Res<Vec<User>> {
    db.list_users()
}

/// Look up a user by name or fail with 404.
pub fn find(db: &Db, username: &str) -> Res<(User, String)> {
    db.find_user(username)?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "user not found"))
}

/// Create an account after validating the name and password.
pub fn create(db: &Db, username: &str, password: &str) -> Res<User> {
    validate_username(username)?;
    validate_password(password)?;
    if db.find_user(username)?.is_some() {
        return Err(AppError::bad("username already exists"));
    }
    let hash = auth::hash_password(password)?;
    let id = db.create_user(username, &hash)?;
    Ok(User {
        id,
        username: username.to_string(),
        totp_secret: None,
        totp_enabled: false,
    })
}

pub fn rename(db: &Db, old: &str, new: &str) -> Res<()> {
    validate_username(new)?;
    let (user, _) = find(db, old)?;
    db.rename_user(user.id, new)
}

/// Reset a password without knowing the current one (CLI recovery).
pub fn reset_password(db: &Db, username: &str, password: &str) -> Res<()> {
    validate_password(password)?;
    let (user, _) = find(db, username)?;
    let hash = auth::hash_password(password)?;
    db.update_password(user.id, &hash)
}

/// Change a password, verifying the current one (settings page).
pub fn change_password(db: &Db, username: &str, current: &str, new: &str) -> Res<()> {
    validate_password(new)?;
    let (user, hash) = find(db, username)?;
    if !auth::verify_password(current, &hash) {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "current password is incorrect",
        ));
    }
    if current == new {
        return Err(AppError::bad("choose a password you have not used here"));
    }
    let hash = auth::hash_password(new)?;
    db.update_password(user.id, &hash)?;
    db.edit_profile(user.id, |p| p.must_change = false)
}

/// Delete an account. Refuses to remove the last remaining account so the
/// panel always keeps at least one way in.
pub fn delete(db: &Db, username: &str) -> Res<()> {
    let (user, _) = find(db, username)?;
    let sub = db.account(user.id)?.is_some_and(|a| a.sub);
    if !sub && db.admin_count()? <= 1 {
        return Err(AppError::bad("cannot delete the last administrator"));
    }
    db.delete_user(user.id)
}

/// Stage a new TOTP secret (not yet enabled).
pub fn totp_setup(db: &Db, username: &str) -> Res<String> {
    let (user, _) = find(db, username)?;
    if user.totp_enabled {
        return Err(AppError::bad("TOTP is already enabled; disable it first"));
    }
    let secret = auth::generate_totp_secret();
    db.set_totp(user.id, Some(&secret), false)?;
    Ok(secret)
}

pub fn totp_enable(db: &Db, username: &str, code: &str) -> Res<()> {
    let (user, _) = find(db, username)?;
    let Some(secret) = user.totp_secret.as_deref() else {
        return Err(AppError::bad("run totp/setup first"));
    };
    if !auth::verify_totp(secret, code) {
        return Err(AppError::bad("invalid TOTP code"));
    }
    db.set_totp(user.id, Some(secret), true)
}

pub fn totp_disable(db: &Db, username: &str, password: &str, code: &str) -> Res<()> {
    let (user, hash) = find(db, username)?;
    if !auth::verify_password(password, &hash) {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "password is incorrect",
        ));
    }
    let Some(secret) = user.totp_secret.as_deref() else {
        return Err(AppError::bad("TOTP is not configured"));
    };
    if !auth::verify_totp(secret, code) {
        return Err(AppError::bad("invalid TOTP code"));
    }
    db.set_totp(user.id, None, false)
}

/// Emergency disable (CLI): no password or code required.
pub fn force_disable_totp(db: &Db, username: &str) -> Res<()> {
    let (user, _) = find(db, username)?;
    db.set_totp(user.id, None, false)
}
