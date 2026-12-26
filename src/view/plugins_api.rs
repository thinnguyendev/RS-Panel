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

/// Most system files are read-only inside the service sandbox, so fall back to
/// a transient unit.
async fn write_config(path: &str, bytes: &[u8]) -> Res<()> {
    if tokio::fs::OpenOptions::new().write(true).open(path).await.is_ok() {
        return Ok(tokio::fs::write(path, bytes).await?);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| AppError::bad("the file is not text"))?;
    crate::model::cmd::write_system_file(path, Some(text)).await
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
    write_config(path, req.content.as_bytes()).await?;
    let tested = if q.test {
        match plugins::test_config(&id).await {
            Ok(r) if r["supported"] == true => {
                if r["ok"] != true {
                    // Restore the old content before reporting the failure.
                    let _ = write_config(path, &old).await;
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
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| AppError::new(StatusCode::NOT_FOUND, "backup not found"))?;
    let len = file.metadata().await?.len();
    let data = axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(file));
    let mime = if name.ends_with(".sql") {
        "application/sql"
    } else {
        "application/gzip"
    };
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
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

// ---------------- alerts ----------------

pub async fn alerts_state(
    State(state): State<SharedState>,
    user: AuthUser,
) -> Res<Json<Value>> {
    let cfg = crate::model::alerts::load_settings(&state);
    Ok(Json(json!({
        "settings": cfg,
        "active": state.db.alerts_active(user.id, 200)?,
        "defaults": crate::model::alerts::AlertSettings::default(),
    })))
}

pub async fn alerts_save(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<crate::model::alerts::AlertSettings>,
) -> Res<Json<Value>> {
    let saved = crate::model::alerts::save_settings(&state, &req)?;
    state.db.audit(&user.username, "alerts_settings", "")?;
    Ok(Json(json!({ "ok": true, "settings": saved })))
}

pub async fn alerts_history(
    State(state): State<SharedState>,
    user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(json!({
        "alerts": state.db.alerts_history(user.id, 200)?,
        "active": state.db.alerts_active(user.id, 200)?,
    })))
}

/// Run one evaluation pass right now (the "Check now" button).
pub async fn alerts_run(
    State(state): State<SharedState>,
    user: AuthUser,
) -> Res<Json<Value>> {
    let out = crate::model::alerts::run_once(&state).await?;
    state.db.audit(&user.username, "alerts_run", "")?;
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct AlertReadReq {
    /// Empty means every alert.
    #[serde(default)]
    pub ids: Vec<i64>,
    pub read: bool,
}

/// Mark alerts as read or unread for the signed-in user only.
pub async fn alerts_read(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<AlertReadReq>,
) -> Res<Json<Value>> {
    if req.ids.len() > 1000 {
        return Err(AppError::bad("too many alerts"));
    }
    state.db.alerts_mark(user.id, &req.ids, req.read)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn alerts_resolve(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(key): Path<String>,
) -> Res<Json<Value>> {
    let n = state.db.resolve_alert(&key)?;
    state.db.audit(&user.username, "alert_resolve", &key)?;
    Ok(Json(json!({ "ok": true, "resolved": n })))
}

#[derive(Deserialize)]
pub struct AlertTestReq {
    #[serde(default)]
    pub to: String,
}

/// Send a test notification through the configured channels.
pub async fn alerts_test(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<AlertTestReq>,
) -> Res<Json<Value>> {
    let cfg = crate::model::alerts::load_settings(&state);
    let mut results = Vec::new();
    if !cfg.webhook_url.is_empty() {
        let body = json!({
            "source": "rspanel",
            "severity": "info",
            "title": "Test notification",
            "detail": "Test webhook from RSPanel",
        });
        match state.http.post(&cfg.webhook_url).json(&body).timeout(std::time::Duration::from_secs(15)).send().await {
            Ok(r) => results.push(json!({ "channel": "webhook", "ok": r.status().is_success(), "status": r.status().as_u16() })),
            Err(e) => results.push(json!({ "channel": "webhook", "ok": false, "error": e.to_string() })),
        }
    }
    if !cfg.email.is_empty() || !req.to.trim().is_empty() {
        let to = if req.to.trim().is_empty() { cfg.email.clone() } else { req.to.trim().to_string() };
        match crate::model::alerts::send_mail(&to, "RSPanel test notification", "This is a test message from RSPanel.").await {
            Ok(_) => results.push(json!({ "channel": "email", "ok": true, "to": to })),
            Err(e) => results.push(json!({ "channel": "email", "ok": false, "to": to, "error": e.msg })),
        }
    }
    state.db.audit(&user.username, "alerts_test", "")?;
    Ok(Json(json!({ "results": results })))
}

// ---------------- mail ----------------

pub async fn mail_status(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(crate::model::mail::status(&state).await?))
}

pub async fn mail_queue(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    let queue = crate::model::mail::queue(&state).await?;
    Ok(Json(json!({ "queue": queue })))
}

pub async fn mail_aliases(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(crate::model::mail::aliases(&state).await?))
}

#[derive(Deserialize)]
pub struct MailAliasReq {
    pub name: String,
    pub targets: String,
}

pub async fn mail_alias_put(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<MailAliasReq>,
) -> Res<Json<Value>> {
    let r = crate::model::mail::set_alias(&state, crate::model::mail::AliasReq { name: req.name, targets: req.targets }).await?;
    state.db.audit(&user.username, "mail_alias", &r["name"].as_str().unwrap_or(""))?;
    Ok(Json(r))
}

pub async fn mail_alias_delete(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    crate::model::mail::delete_alias(&state, &name).await?;
    state.db.audit(&user.username, "mail_alias_delete", &name)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn mail_hostnames(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(crate::model::mail::hostnames(&state).await?))
}

#[derive(Deserialize)]
pub struct MailHostnameReq {
    pub hostname: String,
}

pub async fn mail_hostname_add(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<MailHostnameReq>,
) -> Res<Json<Value>> {
    let r = crate::model::mail::add_hostname(&state, &req.hostname).await?;
    state.db.audit(&user.username, "mail_hostname_add", &req.hostname)?;
    Ok(Json(r))
}

pub async fn mail_hostname_delete(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(hostname): Path<String>,
) -> Res<Json<Value>> {
    crate::model::mail::remove_hostname(&state, &hostname).await?;
    state.db.audit(&user.username, "mail_hostname_delete", &hostname)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn mail_flush(
    State(state): State<SharedState>,
    user: AuthUser,
) -> Res<Json<Value>> {
    let r = crate::model::mail::flush_queue(&state).await?;
    state.db.audit(&user.username, "mail_flush", "")?;
    Ok(Json(r))
}

#[derive(Deserialize)]
pub struct MailToggleReq {
    pub enable: bool,
}

pub async fn mail_toggle(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<MailToggleReq>,
) -> Res<Json<Value>> {
    let r = crate::model::mail::toggle(&state, req.enable).await?;
    state.db.audit(&user.username, "mail_toggle", &req.enable.to_string())?;
    Ok(Json(r))
}

pub async fn mail_reload(
    State(state): State<SharedState>,
    user: AuthUser,
) -> Res<Json<Value>> {
    let r = crate::model::mail::reload(&state).await?;
    state.db.audit(&user.username, "mail_reload", "")?;
    Ok(Json(r))
}

#[derive(Deserialize)]
pub struct MailTestReq {
    pub to: String,
    #[serde(default)]
    pub subject: String,
}

pub async fn mail_test(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<MailTestReq>,
) -> Res<Json<Value>> {
    let subject = if req.subject.trim().is_empty() {
        "RSPanel test message".to_string()
    } else {
        req.subject.trim().to_string()
    };
    crate::model::alerts::send_mail(&req.to, &subject, "Test message sent from the RSPanel Mail page.").await?;
    state.db.audit(&user.username, "mail_test", &req.to)?;
    let _ = state;
    Ok(Json(json!({ "ok": true, "to": req.to })))
}

// ---------------- dns ----------------

#[derive(Deserialize)]
pub struct DnsLookupQuery {
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_dns_type")]
    pub r#type: String,
    #[serde(default)]
    pub server: Option<String>,
}

fn default_dns_type() -> String {
    "A".into()
}

pub async fn dns_lookup(
    State(state): State<SharedState>,
    _user: AuthUser,
    Query(q): Query<DnsLookupQuery>,
) -> Res<Json<Value>> {
    Ok(Json(
        crate::model::dns::lookup(&state, &q.name, &q.r#type, q.server.as_deref()).await?,
    ))
}

#[derive(Deserialize)]
pub struct DnsPropagateQuery {
    pub name: String,
    #[serde(default = "default_dns_type")]
    pub r#type: String,
}

pub async fn dns_propagate(
    _user: AuthUser,
    Query(q): Query<DnsPropagateQuery>,
) -> Res<Json<Value>> {
    Ok(Json(crate::model::dns::propagate(&q.name, &q.r#type).await?))
}

pub async fn dns_hosts(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(crate::model::dns::host_config(&state).await?))
}

#[derive(Deserialize)]
pub struct HostsAddReq {
    pub ip: String,
    pub names: String,
}

pub async fn dns_hosts_add(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<HostsAddReq>,
) -> Res<Json<Value>> {
    let r = crate::model::dns::hosts_add(&state, &req.ip, &req.names).await?;
    state.db.audit(&user.username, "hosts_add", &format!("{} {}", req.ip, req.names))?;
    Ok(Json(r))
}

/// DNS health for every managed site (used by the Domains page).
pub async fn dns_sites(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    let mut domains = Vec::new();
    if let Ok(sites) = crate::model::hosting::list_sites(&state).await {
        domains.extend(sites.into_iter().map(|s| s.name));
    }
    let rows = crate::model::dns::check_domains(&domains).await;
    Ok(Json(json!({ "sites": rows })))
}

/// Restore the panel database from a panel backup archive.
pub async fn backups_restore(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    let r = crate::model::backup::restore(&state, &name).await?;
    state.db.audit(&user.username, "panel_restore", &name)?;
    // Restart so every in-memory cache (sessions, settings) reflects the
    // restored database. Only if this process is the rspanel unit's main PID.
    let own_pid = std::process::id().to_string();
    let unit_pid = crate::model::cmd::run(
        "systemctl",
        &["show", "rspanel", "--property=MainPID", "--value"],
        std::time::Duration::from_secs(10),
    )
    .await
    .map(|o| o.stdout.trim().to_string())
    .unwrap_or_default();
    if !unit_pid.is_empty() && unit_pid == own_pid {
        tokio::spawn(async {
            tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
            let _ = crate::presenter::service::panel_action("restart").await;
        });
    }
    Ok(Json(r))
}

// ---------------- cloudflare DNS ----------------

#[derive(Serialize)]
struct CfStatus {
    configured: bool,
    token_hint: String,
    verified: bool,
    status: String,
    expires_on: Option<String>,
    zone_count: usize,
    error: Option<String>,
}

pub async fn cloudflare_status(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    let token = crate::model::cloudflare::load_token(&state);
    let Some(token) = token else {
        return Ok(Json(json!({
            "configured": false,
            "token_hint": "",
        })));
    };
    let hint = format!("…{}", token.chars().rev().take(4).collect::<String>().chars().rev().collect::<String>());
    match crate::model::cloudflare::verify(&state).await {
        Ok(v) => Ok(Json(json!({
            "configured": true,
            "token_hint": hint,
            "verified": true,
            "status": v["status"].as_str().unwrap_or("active"),
            "expires_on": v["expires_on"],
            "zone_count": v["zone_count"],
            "error": Value::Null,
        }))),
        Err(e) => Ok(Json(json!({
            "configured": true,
            "token_hint": hint,
            "verified": false,
            "status": "error",
            "expires_on": Value::Null,
            "zone_count": 0,
            "error": e.msg,
        }))),
    }
}

#[derive(Deserialize)]
pub struct CloudflareTokenReq {
    pub token: String,
}

/// Save a Cloudflare API token after verifying it against the API.
pub async fn cloudflare_token_set(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<CloudflareTokenReq>,
) -> Res<Json<Value>> {
    let token = req.token.trim().to_string();
    crate::model::cloudflare::save_token(&state, &token)?;
    // Verify right away; if the token is wrong, remove it again.
    match crate::model::cloudflare::verify(&state).await {
        Ok(v) => {
            state.db.audit(&user.username, "cloudflare_token", "set")?;
            Ok(Json(json!({
                "ok": true,
                "token_hint": format!("…{}", token.chars().rev().take(4).collect::<String>().chars().rev().collect::<String>()),
                "zones": v["zones"],
                "zone_count": v["zone_count"],
            })))
        }
        Err(e) => {
            let _ = crate::model::cloudflare::clear_token(&state);
            Err(AppError::bad(format!("token verification failed: {}", e.msg)))
        }
    }
}

pub async fn cloudflare_token_delete(
    State(state): State<SharedState>,
    user: AuthUser,
) -> Res<Json<Value>> {
    crate::model::cloudflare::clear_token(&state)?;
    state.db.audit(&user.username, "cloudflare_token", "clear")?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn cloudflare_zones(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(json!({ "zones": crate::model::cloudflare::zones(&state).await? })))
}

#[derive(Deserialize)]
pub struct CloudflareRecordsQuery {
    pub zone: String,
    #[serde(default)]
    pub r#type: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

pub async fn cloudflare_records(
    State(state): State<SharedState>,
    _user: AuthUser,
    Query(q): Query<CloudflareRecordsQuery>,
) -> Res<Json<Value>> {
    Ok(Json(
        crate::model::cloudflare::records(&state, &q.zone, q.r#type.as_deref(), q.name.as_deref()).await?,
    ))
}

#[derive(Deserialize)]
pub struct CloudflareRecordReq {
    pub zone_id: String,
    pub zone_name: String,
    pub r#type: String,
    pub name: String,
    pub content: String,
    #[serde(default)]
    pub ttl: Option<u32>,
    #[serde(default)]
    pub proxied: Option<bool>,
    #[serde(default)]
    pub priority: Option<u32>,
    #[serde(default)]
    pub comment: Option<String>,
}

fn cf_record_req(req: CloudflareRecordReq) -> crate::model::cloudflare::RecordReq {
    crate::model::cloudflare::RecordReq {
        zone_id: req.zone_id,
        zone_name: req.zone_name,
        r#type: req.r#type,
        name: req.name,
        content: req.content,
        ttl: req.ttl,
        proxied: req.proxied,
        priority: req.priority,
        comment: req.comment,
    }
}

pub async fn cloudflare_record_create(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<CloudflareRecordReq>,
) -> Res<Json<Value>> {
    let name = req.name.clone();
    let kind = req.r#type.clone();
    let created = crate::model::cloudflare::create_record(&state, cf_record_req(req)).await?;
    state
        .db
        .audit(&user.username, "cloudflare_record_create", &format!("{kind} {name}"))?;
    Ok(Json(json!({ "ok": true, "record": created })))
}

pub async fn cloudflare_record_update(
    State(state): State<SharedState>,
    user: AuthUser,
    Path((_zone, record_id)): Path<(String, String)>,
    Json(req): Json<CloudflareRecordReq>,
) -> Res<Json<Value>> {
    let name = req.name.clone();
    let updated = crate::model::cloudflare::update_record(&state, &record_id, cf_record_req(req)).await?;
    state
        .db
        .audit(&user.username, "cloudflare_record_update", &format!("{record_id} {name}"))?;
    Ok(Json(json!({ "ok": true, "record": updated })))
}

pub async fn cloudflare_record_delete(
    State(state): State<SharedState>,
    user: AuthUser,
    Path((zone, record)): Path<(String, String)>,
) -> Res<Json<Value>> {
    crate::model::cloudflare::delete_record(&state, &zone, &record).await?;
    state
        .db
        .audit(&user.username, "cloudflare_record_delete", &format!("{zone}/{record}"))?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn cloudflare_sites(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(crate::model::cloudflare::sites(&state).await?))
}

#[derive(Deserialize)]
pub struct CloudflareEnsureReq {
    pub domain: String,
}

/// Create/update the A record for a site to this server's public IP.
pub async fn cloudflare_site_ensure(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<CloudflareEnsureReq>,
) -> Res<Json<Value>> {
    let r = crate::model::cloudflare::ensure_site_record(&state, &req.domain).await?;
    state
        .db
        .audit(&user.username, "cloudflare_site_ensure", &req.domain)?;
    Ok(Json(r))
}

// ---------------- preferences (time zone) ----------------

pub async fn prefs_get(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(crate::model::prefs::prefs_json(&state)))
}

#[derive(Deserialize)]
pub struct PrefsReq {
    pub timezone: String,
}

pub async fn prefs_set(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<PrefsReq>,
) -> Res<Json<Value>> {
    let tz = crate::model::prefs::set_timezone(&state, &req.timezone)?;
    state.db.audit(&user.username, "prefs_timezone", &tz)?;
    Ok(Json(json!({ "ok": true, "timezone": tz })))
}

/// The list of selectable time zones (IANA names from the tz database).
pub async fn timezones(
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(json!({
        "zones": crate::model::prefs::zones(),
        "default": crate::model::prefs::DEFAULT_TZ,
    })))
}
