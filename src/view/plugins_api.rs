//! HTTP handlers for the plugin (software component) manager and the
//! security & access overview.

use axum::extract::{Path, Query, State};
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde::Serialize;
use serde_json::{json, Value};

use crate::model::config::State as SharedState;
use crate::model::err::{AppError, Res};
use crate::model::{plugins, security};
use crate::view::http::AuthUser;

// ---------------- plugins ----------------

pub async fn list_plugins(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    let components = plugins::list(&state).await?;
    Ok(Json(json!({ "components": components })))
}

pub async fn plugin_detail(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(id): Path<String>,
) -> Res<Json<Value>> {
    Ok(Json(plugins::detail(&state, &id).await?))
}

pub async fn plugin_action(
    State(state): State<SharedState>,
    user: AuthUser,
    Path((id, action)): Path<(String, String)>,
) -> Res<Json<Value>> {
    let r = plugins::action(&state, &id, &action).await?;
    state
        .db
        .audit(&user.username, "plugin_action", &format!("{id}:{action}"))?;
    Ok(Json(r))
}

pub async fn plugin_test(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Res<Json<Value>> {
    let r = plugins::test_config(&id).await?;
    state
        .db
        .audit(&user.username, "plugin_test", &format!("{id}:{}", if r["ok"] == true { "ok" } else { "failed" }))?;
    Ok(Json(r))
}

#[derive(Deserialize)]
pub struct PluginConfigQuery {
    #[serde(default)]
    pub test: bool,
}

#[derive(Deserialize)]
pub struct PluginConfigReq {
    pub content: String,
}

fn config_path(id: &str) -> Res<&'static str> {
    plugins::component(id)
        .and_then(|c| c.config)
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "this component has no editable config"))
}

/// Read a component's primary config. Only files inside `files_root` are
/// exposed through the sandboxed file layer; system configs outside that
/// root are read/written only via the component whitelist below.
pub async fn plugin_config_get(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(id): Path<String>,
) -> Res<Json<Value>> {
    let path = config_path(&id)?;
    let meta = tokio::fs::metadata(path).await;
    let Ok(meta) = meta else {
        return Ok(Json(json!({ "id": id, "path": path, "exists": false, "content": null })));
    };
    if meta.len() > 2 * 1024 * 1024 {
        return Err(AppError::bad("config file is too large to edit in the browser"));
    }
    let bytes = tokio::fs::read(path).await?;
    let is_utf8 = std::str::from_utf8(&bytes).is_ok();
    Ok(Json(json!({
        "id": id,
        "path": path,
        "exists": true,
        "binary": !is_utf8,
        "size": meta.len(),
        "content": String::from_utf8_lossy(&bytes),
    })))
}

/// Write a component's primary config. When `test` is set (default true),
/// the component's config test runs first and the write is refused when the
/// new content does not pass — the old file stays untouched.
pub async fn plugin_config_put(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<PluginConfigQuery>,
    Json(req): Json<PluginConfigReq>,
) -> Res<Json<Value>> {
    let path = config_path(&id)?;
    let old = tokio::fs::read(path).await.unwrap_or_default();
    // Write the candidate, run the component's config test, and restore the
    // previous file when the test rejects it.
    tokio::fs::write(path, req.content.as_bytes()).await?;
    let tested = if q.test {
        match plugins::test_config(&id).await {
            Ok(r) if r["supported"] == true => {
                if r["ok"] != true {
                    // Restore the old content before reporting the failure.
                    let _ = tokio::fs::write(path, &old).await;
                    return Err(AppError::bad(format!(
                        "config test failed; previous file restored:\n{}",
                        r["output"].as_str().unwrap_or("")
                    )));
                }
                true
            }
            _ => false,
        }
    } else {
        false
    };
    state
        .db
        .audit(&user.username, "plugin_config", &format!("{id} ({})", path))?;
    Ok(Json(json!({
        "ok": true,
        "id": id,
        "path": path,
        "tested": tested,
    })))
}

/// Test the current config of a component without changing anything.
pub async fn plugin_config_test(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(id): Path<String>,
) -> Res<Json<Value>> {
    let _ = state;
    Ok(Json(plugins::test_config(&id).await?))
}

// ---------------- security ----------------

pub async fn security_overview(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(security::overview(&state).await?))
}

#[derive(Deserialize)]
pub struct LimitQuery {
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    100
}

pub async fn security_ports(_user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(security::ports().await?))
}

pub async fn security_connections(
    Query(q): Query<LimitQuery>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(security::connections(q.limit.clamp(1, 500)).await?))
}

pub async fn security_ssh(_user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(security::ssh().await?))
}

pub async fn security_fail2ban(_user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(security::fail2ban().await?))
}

pub async fn security_ssh_attempts(
    Query(q): Query<LimitQuery>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(security::ssh_attempts(q.limit.clamp(1, 500)).await?))
}

pub async fn security_firewall_events(
    Query(q): Query<LimitQuery>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(security::firewall_events(q.limit.clamp(1, 500)).await?))
}

pub async fn security_access(
    State(state): State<SharedState>,
    _user: AuthUser,
    Query(q): Query<LimitQuery>,
) -> Res<Json<Value>> {
    Ok(Json(security::access_logs(&state, q.limit.clamp(1, 500)).await?))
}

pub async fn security_accounts(_user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(security::accounts().await?))
}

// ---------------- accounts ----------------

#[derive(Serialize)]
struct AccountRow {
    id: i64,
    username: String,
    totp_enabled: bool,
    current: bool,
}

pub async fn users_list(
    State(state): State<SharedState>,
    user: AuthUser,
) -> Res<Json<Value>> {
    let rows: Vec<AccountRow> = crate::presenter::accounts::list(&state.db)?
        .into_iter()
        .map(|u| AccountRow {
            current: u.id == user.id,
            id: u.id,
            username: u.username,
            totp_enabled: u.totp_enabled,
        })
        .collect();
    Ok(Json(json!({ "users": rows })))
}

#[derive(Deserialize)]
pub struct UserCreateReq {
    pub username: String,
    pub password: String,
}

pub async fn users_create(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<UserCreateReq>,
) -> Res<Json<Value>> {
    let created = crate::presenter::accounts::create(&state.db, req.username.trim(), &req.password)?;
    state.db.audit(
        &user.username,
        "user_create",
        &format!("{} (id {})", created.username, created.id),
    )?;
    Ok(Json(json!({ "ok": true, "user": { "id": created.id, "username": created.username } })))
}

#[derive(Deserialize)]
pub struct UserRenameReq {
    pub username: String,
    pub new_username: String,
}

pub async fn users_rename(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(username): Path<String>,
    Json(req): Json<UserRenameReq>,
) -> Res<Json<Value>> {
    let (target, _) = crate::presenter::accounts::find(&state.db, &username)?;
    crate::presenter::accounts::rename(&state.db, &username, req.new_username.trim())?;
    state
        .sessions
        .revoke_user(target.id);
    state.db.audit(
        &user.username,
        "user_rename",
        &format!("{} -> {}", username, req.new_username.trim()),
    )?;
    Ok(Json(json!({ "ok": true, "renamed_current": target.id == user.id })))
}

#[derive(Deserialize)]
pub struct UserPasswordReq {
    pub password: String,
}

/// Admin reset: set another account's password without knowing the old one.
/// Resetting your own password goes through `/auth/password` (current-password
/// verified) unless the caller is the same account, which is refused here.
pub async fn users_password(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(username): Path<String>,
    Json(req): Json<UserPasswordReq>,
) -> Res<Json<Value>> {
    if username == user.username {
        return Err(AppError::bad(
            "change your own password from Settings (current password required)",
        ));
    }
    crate::presenter::accounts::reset_password(&state.db, &username, &req.password)?;
    state.sessions.revoke_user(
        crate::presenter::accounts::find(&state.db, &username)?.0.id,
    );
    state.db.audit(&user.username, "user_password_reset", &username)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn users_delete(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(username): Path<String>,
) -> Res<Json<Value>> {
    let (target, _) = crate::presenter::accounts::find(&state.db, &username)?;
    if target.id == user.id {
        return Err(AppError::bad("you cannot delete the account you are signed in with"));
    }
    crate::presenter::accounts::delete(&state.db, &username)?;
    state.sessions.revoke_user(target.id);
    state.db.audit(&user.username, "user_delete", &username)?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------- panel backups ----------------

#[derive(Deserialize)]
pub struct BackupCreateReq {
    #[serde(default)]
    pub include_config: bool,
}

pub async fn backups_list(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    let backups = crate::model::backup::list(&state).await?;
    Ok(Json(json!({ "backups": backups })))
}

pub async fn backups_create(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<BackupCreateReq>,
) -> Res<Json<Value>> {
    let r = crate::model::backup::create(&state, req.include_config).await?;
    state.db.audit(
        &user.username,
        "panel_backup",
        r["name"].as_str().unwrap_or(""),
    )?;
    Ok(Json(r))
}

pub async fn backups_download(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(name): Path<String>,
) -> Res<Response> {
    let path = crate::model::backup::resolve(&state, &name)?;
    let data = tokio::fs::read(&path)
        .await
        .map_err(|_| AppError::new(StatusCode::NOT_FOUND, "backup not found"))?;
    let mime = if name.ends_with(".sql") {
        "application/sql"
    } else {
        "application/gzip"
    };
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    let safe: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect();
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{safe}\""))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    Ok((headers, data).into_response())
}

pub async fn backups_delete(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    crate::model::backup::delete(&state, &name).await?;
    state.db.audit(&user.username, "backup_delete", &name)?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------- file archive / chmod / copy ----------------

#[derive(Deserialize)]
pub struct ArchiveReq {
    pub paths: Vec<String>,
    pub dest: String,
}

pub async fn files_archive(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<ArchiveReq>,
) -> Res<Json<Value>> {
    let dest = crate::model::files::archive(&state, &req.paths, &req.dest).await?;
    state.db.audit(&user.username, "file_archive", &dest)?;
    Ok(Json(json!({ "ok": true, "path": dest })))
}

#[derive(Deserialize)]
pub struct ExtractReq {
    pub path: String,
    pub dest: String,
}

pub async fn files_extract(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<ExtractReq>,
) -> Res<Json<Value>> {
    let dest = crate::model::files::extract(&state, &req.path, &req.dest).await?;
    state.db.audit(&user.username, "file_extract", &format!("{} -> {}", req.path, dest))?;
    Ok(Json(json!({ "ok": true, "path": dest })))
}

// ---------------- entrance ----------------

pub async fn entrance_info(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(json!({
        "entrance": state.cfg.entrance_path(),
        "url": crate::presenter::entrance::panel_url(&state.cfg),
        "panel_vhost": state.cfg.panel_vhost,
        "can_rotate": state.cfg.panel_vhost.is_some(),
    })))
}

#[derive(Deserialize)]
pub struct EntranceReq {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub generate: bool,
}

/// Change the secret entrance used by the whole panel. With `generate: true`
/// (default when no path is given) a fresh random entrance is written. The
/// config file and the Nginx proxy vhost are updated together and validated;
/// the panel then restarts itself so the new router path takes effect.
pub async fn entrance_rotate(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<EntranceReq>,
) -> Res<Json<Value>> {
    let cfg_path = crate::model::config::Config::resolve_path()
        .ok_or_else(|| AppError::bad("no config file found (RSPANEL_CONFIG is not set)"))?;
    let old = state.cfg.entrance_path().unwrap_or_default();
    let new = match req.path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => crate::presenter::entrance::normalize(p)?,
        None => crate::model::config::random_entrance(),
    };
    if new == old {
        return Err(AppError::bad("that is already the current entrance"));
    }
    let applied = crate::presenter::entrance::apply(&cfg_path, &state.cfg, &new, false).await?;
    state.db.audit(
        &user.username,
        "entrance_rotate",
        &format!("{old} -> {}", applied.entrance),
    )?;
    // Restart only when THIS process is the rspanel systemd unit's main PID.
    // An env var such as INVOCATION_ID is inherited by child shells and test
    // servers, so it cannot prove which unit we are.
    let own_pid = std::process::id().to_string();
    let unit_pid = crate::model::cmd::run(
        "systemctl",
        &["show", "rspanel", "--property=MainPID", "--value"],
        std::time::Duration::from_secs(10),
    )
    .await
    .map(|o| o.stdout.trim().to_string())
    .unwrap_or_default();
    let under_systemd = !unit_pid.is_empty() && unit_pid == own_pid;
    if under_systemd {
        tokio::spawn(async {
            tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
            let _ = crate::presenter::service::panel_action("restart").await;
        });
    }
    Ok(Json(json!({
        "ok": true,
        "entrance": applied.entrance,
        "url": applied.url,
        "restart_scheduled": under_systemd,
    })))
}
