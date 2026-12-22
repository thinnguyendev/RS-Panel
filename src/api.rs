use std::net::SocketAddr;
use std::path::PathBuf;

use axum::extract::{ConnectInfo, Multipart, Path, Query, State};
use crate::config::State as SharedState;
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{self, AuthUser, COOKIE_NAME, SESSION_TTL};
use crate::err::{AppError, Res};
use crate::files;

// ---------------- auth ----------------

#[derive(Deserialize)]
pub struct LoginReq {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub totp: Option<String>,
}

pub async fn auth_status(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Res<Json<Value>> {
    let has_users = state.db.user_count()? > 0;
    // Lets the UI skip the authenticated /auth/me call (and its 401) when the
    // visitor has no session yet.
    let authenticated = auth::get_cookie(&headers, COOKIE_NAME)
        .and_then(|t| state.sessions.get(&t))
        .is_some();
    Ok(Json(json!({
        "has_users": has_users,
        "authenticated": authenticated,
        "version": env!("CARGO_PKG_VERSION"),
        "hostname": sysinfo::System::host_name().unwrap_or_default(),
    })))
}

/// Lightweight health snapshot for the UI top bar: Docker/Caddy availability
/// without the full system sampling done by `/api/system`.
pub async fn health(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let caddy = crate::caddy::status(&state).await;
    let docker = crate::docker::ping(&state).await;
    let hosting = state.cfg.hosting.as_ref();
    let nginx = if let Some(h) = hosting {
        let running = crate::cmd::run(
            "systemctl",
            &["is-active", "nginx"],
            std::time::Duration::from_secs(10),
        )
        .await
        .map(|o| o.success)
        .unwrap_or(false);
        Some(json!({ "running": running, "bin": h.nginx_bin }))
    } else {
        None
    };
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "hostname": sysinfo::System::host_name().unwrap_or_default(),
        "docker": docker,
        "caddy": {
            "installed": caddy.installed,
            "running": caddy.running,
            "version": caddy.version,
        },
        "nginx": nginx,
        "hosting": hosting.is_some(),
        "entrance": state.cfg.entrance_path().is_some(),
        "uptime_seconds": state.start.elapsed().as_secs(),
    })))
}

#[derive(Deserialize)]
pub struct BootstrapReq {
    pub username: String,
    pub password: String,
}

pub async fn bootstrap(State(state): State<SharedState>, Json(req): Json<BootstrapReq>) -> Res<Response> {
    if state.db.user_count()? > 0 {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "panel already has a user; use /api/auth/login",
        ));
    }
    validate_username(&req.username)?;
    validate_password(&req.password)?;
    let hash = auth::hash_password(&req.password)?;
    let id = state.db.create_user(&req.username, &hash)?;
    state.db.audit(&req.username, "bootstrap", "")?;
    let token = state.sessions.create(id, &req.username);
    let mut headers = HeaderMap::new();
    headers.insert(
        header::SET_COOKIE,
        auth::session_cookie_at(&token, SESSION_TTL.as_secs() as i64, cookie_secure(&state), &state.cfg.cookie_path()),
    );
    Ok((headers, Json(json!({ "ok": true, "user": { "id": id, "username": req.username } })))
        .into_response())
}

fn validate_username(u: &str) -> Res<()> {
    if u.len() < 3 || u.len() > 32 {
        return Err(AppError::bad("username must be 3-32 characters"));
    }
    if !u
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
    {
        return Err(AppError::bad("username has invalid characters"));
    }
    Ok(())
}

fn validate_password(p: &str) -> Res<()> {
    if p.len() < 10 {
        return Err(AppError::bad("password must be at least 10 characters"));
    }
    if p.len() > 200 {
        return Err(AppError::bad("password too long"));
    }
    Ok(())
}

fn cookie_secure(state: &SharedState) -> bool {
    state.cfg.tls.is_some() || state.cfg.trust_proxy
}

pub async fn login(
    State(state): State<SharedState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<LoginReq>,
) -> Res<Response> {
    let ip = auth::client_ip(&headers, Some(addr.ip()), state.cfg.trust_proxy);
    if !state.sessions.allow_login_attempt(&ip) {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too many failed attempts, try again later",
        ));
    }
    let Some((user, hash)) = state.db.find_user(&req.username)? else {
        state.sessions.record_login_failure(&ip);
        state.db.audit(&req.username, "login_failed", &ip)?;
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "invalid username or password",
        ));
    };
    if !auth::verify_password(&req.password, &hash) {
        state.sessions.record_login_failure(&ip);
        state.db.audit(&user.username, "login_failed", &ip)?;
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
        let Some(code) = req.totp.as_deref() else {
            return Err(AppError::new(
                StatusCode::UNAUTHORIZED,
                "totp_required",
            ));
        };
        if !auth::verify_totp(secret, code) {
            state.sessions.record_login_failure(&ip);
            state.db.audit(&user.username, "login_totp_failed", &ip)?;
            return Err(AppError::new(
                StatusCode::UNAUTHORIZED,
                "invalid TOTP code",
            ));
        }
    }
    state.sessions.clear_login_failures(&ip);
    let token = state.sessions.create(user.id, &user.username);
    state.db.audit(&user.username, "login", &ip)?;
    let mut out_headers = HeaderMap::new();
    out_headers.insert(
        header::SET_COOKIE,
        auth::session_cookie_at(&token, SESSION_TTL.as_secs() as i64, cookie_secure(&state), &state.cfg.cookie_path()),
    );
    Ok((
        out_headers,
        Json(json!({ "ok": true, "user": { "id": user.id, "username": user.username } })),
    )
        .into_response())
}

pub async fn logout(State(state): State<SharedState>, headers: HeaderMap) -> Res<Response> {
    if let Some(token) = auth::get_cookie(&headers, COOKIE_NAME) {
        state.sessions.remove(&token);
    }
    let mut out_headers = HeaderMap::new();
    out_headers.insert(
        header::SET_COOKIE,
        auth::session_cookie_at("", 0, cookie_secure(&state), &state.cfg.cookie_path()),
    );
    Ok((out_headers, Json(json!({ "ok": true }))).into_response())
}

pub async fn me(State(state): State<SharedState>, user: AuthUser) -> Res<Json<Value>> {
    let u = state.db.find_user(&user.username)?;
    let totp_enabled = u.map(|(u, _)| u.totp_enabled).unwrap_or(false);
    Ok(Json(json!({
        "id": user.id,
        "username": user.username,
        "totp_enabled": totp_enabled,
    })))
}

#[derive(Deserialize)]
pub struct PasswordReq {
    pub current: String,
    pub new: String,
}

pub async fn change_password(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<PasswordReq>,
) -> Res<Json<Value>> {
    validate_password(&req.new)?;
    let Some((u, hash)) = state.db.find_user(&user.username)? else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "user not found"));
    };
    if !auth::verify_password(&req.current, &hash) {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "current password is incorrect",
        ));
    }
    let hash = auth::hash_password(&req.new)?;
    state.db.update_password(u.id, &hash)?;
    state.db.audit(&user.username, "password_changed", "")?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn totp_setup(State(state): State<SharedState>, user: AuthUser) -> Res<Json<Value>> {
    let secret = auth::generate_totp_secret();
    let Some((u, _)) = state.db.find_user(&user.username)? else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "user not found"));
    };
    if u.totp_enabled {
        return Err(AppError::bad("TOTP is already enabled; disable it first"));
    }
    state.db.set_totp(u.id, Some(&secret), false)?;
    let url = auth::otpauth_url("RSPanel", &user.username, &secret);
    let svg = qr_svg(&url)?;
    Ok(Json(json!({ "secret": secret, "otpauth_url": url, "qr_svg": svg })))
}

#[derive(Deserialize)]
pub struct TotpCodeReq {
    pub code: String,
}

pub async fn totp_enable(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<TotpCodeReq>,
) -> Res<Json<Value>> {
    let Some((u, _)) = state.db.find_user(&user.username)? else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "user not found"));
    };
    let Some(secret) = u.totp_secret.as_deref() else {
        return Err(AppError::bad("run totp/setup first"));
    };
    if !auth::verify_totp(secret, &req.code) {
        return Err(AppError::bad("invalid TOTP code"));
    }
    state.db.set_totp(u.id, Some(secret), true)?;
    state.db.audit(&user.username, "totp_enabled", "")?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct TotpDisableReq {
    pub password: String,
    pub code: String,
}

pub async fn totp_disable(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<TotpDisableReq>,
) -> Res<Json<Value>> {
    let Some((u, hash)) = state.db.find_user(&user.username)? else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "user not found"));
    };
    if !auth::verify_password(&req.password, &hash) {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "password is incorrect",
        ));
    }
    let Some(secret) = u.totp_secret.as_deref() else {
        return Err(AppError::bad("TOTP is not configured"));
    };
    if !auth::verify_totp(secret, &req.code) {
        return Err(AppError::bad("invalid TOTP code"));
    }
    state.db.set_totp(u.id, None, false)?;
    state.db.audit(&user.username, "totp_disabled", "")?;
    Ok(Json(json!({ "ok": true })))
}

fn qr_svg(data: &str) -> Res<String> {
    let code = qrcode::QrCode::new(data.as_bytes())
        .map_err(|e| AppError::bad(format!("qr: {e}")))?;
    let svg = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .dark_color(qrcode::render::svg::Color("#000"))
        .light_color(qrcode::render::svg::Color("#fff"))
        .build();
    Ok(svg)
}

// ---------------- system ----------------

pub async fn system_info(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let info = {
        let mut sampler = state.sampler.lock().unwrap();
        sampler.sample()
    };
    Ok(Json(json!({
        "info": info,
        "panel": {
            "version": env!("CARGO_PKG_VERSION"),
            "uptime": state.start.elapsed().as_secs(),
            "caddy": crate::caddy::status(&state).await,
            "docker": crate::docker::ping(&state).await,
        }
    })))
}

#[derive(Deserialize)]
pub struct MetricsQuery {
    #[serde(default = "default_minutes")]
    pub minutes: i64,
}

fn default_minutes() -> i64 {
    60
}

pub async fn metrics(
    State(state): State<SharedState>,
    _user: AuthUser,
    Query(q): Query<MetricsQuery>,
) -> Res<Json<Value>> {
    let minutes = q.minutes.clamp(1, 7 * 24 * 60);
    let since = chrono::Utc::now().timestamp() - minutes * 60;
    let rows = state.db.metric_history(since)?;
    Ok(Json(json!({ "metrics": rows, "minutes": minutes })))
}

pub async fn processes(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let processes = {
        let mut sampler = state.sampler.lock().unwrap();
        sampler.processes()
    };
    Ok(Json(json!({ "processes": processes })))
}

// ---------------- docker ----------------

pub async fn docker_status(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let up = crate::docker::ping(&state).await;
    Ok(Json(json!({ "available": up })))
}

pub async fn docker_containers(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let containers = crate::docker::list_containers(&state).await?;
    Ok(Json(json!({ "containers": containers })))
}

pub async fn docker_action(
    State(state): State<SharedState>,
    user: AuthUser,
    Path((id, action)): Path<(String, String)>,
) -> Res<Json<Value>> {
    crate::docker::container_action(&state, &id, &action).await?;
    state.db.audit(&user.username, "docker_action", &format!("{action} {id}"))?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct TailQuery {
    #[serde(default = "default_tail")]
    pub tail: u32,
}

fn default_tail() -> u32 {
    200
}

pub async fn docker_logs(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<TailQuery>,
) -> Res<Json<Value>> {
    let logs = crate::docker::container_logs(&state, &id, q.tail).await?;
    Ok(Json(json!({ "logs": logs })))
}

pub async fn docker_stats(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(id): Path<String>,
) -> Res<Json<Value>> {
    let stats = crate::docker::container_stats(&state, &id).await?;
    Ok(Json(json!({ "stats": stats })))
}

// ---------------- apps (compose projects) ----------------

pub async fn list_apps(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let projects = crate::docker::list_projects(&state).await?;
    Ok(Json(json!({ "apps": projects })))
}

#[derive(Deserialize)]
pub struct CreateAppReq {
    pub name: String,
    pub compose: String,
}

pub async fn create_app(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<CreateAppReq>,
) -> Res<Json<Value>> {
    if !crate::docker::valid_app_name(&req.name) {
        return Err(AppError::bad(
            "app name must be alphanumeric with -, _ or . (max 64 chars)",
        ));
    }
    let dir = PathBuf::from(&state.cfg.apps_dir).join(&req.name);
    if dir.exists() {
        return Err(AppError::bad("app already exists"));
    }
    // Reject obvious YAML bombs: limit size.
    if req.compose.len() > 200_000 {
        return Err(AppError::bad("compose file is too large"));
    }
    tokio::fs::create_dir_all(&dir).await?;
    tokio::fs::write(dir.join("docker-compose.yml"), &req.compose).await?;
    state
        .db
        .audit(&user.username, "app_create", &req.name)?;
    Ok(Json(json!({ "ok": true, "name": req.name })))
}

#[derive(Deserialize)]
pub struct AppComposeReq {
    pub compose: String,
}

pub async fn update_app(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
    Json(req): Json<AppComposeReq>,
) -> Res<Json<Value>> {
    if !crate::docker::valid_app_name(&name) {
        return Err(AppError::bad("invalid app name"));
    }
    let dir = PathBuf::from(&state.cfg.apps_dir).join(&name);
    if !dir.is_dir() {
        return Err(AppError::bad("app not found"));
    }
    let mut file = dir.join("docker-compose.yml");
    if !file.exists() && dir.join("compose.yml").exists() {
        file = dir.join("compose.yml");
    }
    tokio::fs::write(file, &req.compose).await?;
    state.db.audit(&user.username, "app_update", &name)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct AppActionReq {
    pub action: String,
}

pub async fn app_action(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
    Json(req): Json<AppActionReq>,
) -> Res<Json<Value>> {
    let args: Vec<&str> = match req.action.as_str() {
        "up" => vec!["up", "-d", "--remove-orphans"],
        "down" => vec!["down"],
        "restart" => vec!["restart"],
        "pull" => vec!["pull"],
        "stop" => vec!["stop"],
        "start" => vec!["start"],
        "ps" => vec!["ps"],
        "logs" => vec!["logs", "--tail=200"],
        _ => return Err(AppError::bad("unsupported app action")),
    };
    let out = crate::docker::compose(&state, &name, &args).await?;
    state.db.audit(&user.username, "app_action", &format!("{name}:{}", req.action))?;
    Ok(Json(json!({ "ok": true, "output": out })))
}

pub async fn get_app_compose(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    if !crate::docker::valid_app_name(&name) {
        return Err(AppError::bad("invalid app name"));
    }
    let dir = PathBuf::from(&state.cfg.apps_dir).join(&name);
    if !dir.is_dir() {
        return Err(AppError::new(StatusCode::NOT_FOUND, "app not found"));
    }
    let file = if dir.join("docker-compose.yml").exists() {
        dir.join("docker-compose.yml")
    } else if dir.join("compose.yml").exists() {
        dir.join("compose.yml")
    } else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "compose file not found"));
    };
    let content = tokio::fs::read_to_string(&file).await?;
    Ok(Json(json!({ "name": name, "content": content, "file": file.to_string_lossy() })))
}

pub async fn delete_app(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    if !crate::docker::valid_app_name(&name) {
        return Err(AppError::bad("invalid app name"));
    }
    let dir = PathBuf::from(&state.cfg.apps_dir).join(&name);
    if !dir.is_dir() {
        return Err(AppError::bad("app not found"));
    }
    let _ = crate::docker::compose(&state, &name, &["down"]).await;
    tokio::fs::remove_dir_all(&dir).await?;
    state.db.audit(&user.username, "app_delete", &name)?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------- domains ----------------

pub async fn list_domains(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let domains = state.db.list_domains()?;
    let checks = state.db.latest_checks()?;
    let mut by_id = std::collections::HashMap::new();
    for c in checks {
        by_id.insert(c.domain_id, c);
    }
    let items: Vec<Value> = domains
        .into_iter()
        .map(|d| {
            let check = by_id.get(&d.id);
            json!({
                "id": d.id,
                "host": d.host,
                "upstream": d.upstream,
                "tls": d.tls,
                "enabled": d.enabled,
                "created_at": d.created_at,
                "check": check,
            })
        })
        .collect();
    Ok(Json(json!({ "domains": items })))
}

#[derive(Deserialize)]
pub struct DomainReq {
    pub host: String,
    pub upstream: String,
    #[serde(default = "crate::api::default_true")]
    pub tls: bool,
}

pub fn default_true() -> bool {
    true
}

pub async fn add_domain(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<DomainReq>,
) -> Res<Json<Value>> {
    let host = req.host.trim().to_lowercase();
    if !crate::caddy::valid_host(&host) {
        return Err(AppError::bad("invalid domain name"));
    }
    if !crate::caddy::valid_upstream(&req.upstream) {
        return Err(AppError::bad("invalid upstream (expected host:port)"));
    }
    let d = state.db.add_domain(&host, &req.upstream, req.tls)?;
    let sync = crate::caddy::sync(&state).await;
    state
        .db
        .audit(&user.username, "domain_add", &format!("{host} -> {}", req.upstream))?;
    match sync {
        Ok(_) => Ok(Json(json!({ "domain": d, "caddy_synced": true }))),
        Err(e) => Ok(Json(json!({
            "domain": d,
            "caddy_synced": false,
            "caddy_error": e.msg,
        }))),
    }
}

#[derive(Deserialize)]
pub struct DomainUpdateReq {
    pub upstream: String,
    #[serde(default = "crate::api::default_true")]
    pub tls: bool,
    #[serde(default = "crate::api::default_true")]
    pub enabled: bool,
}

pub async fn update_domain(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(req): Json<DomainUpdateReq>,
) -> Res<Json<Value>> {
    if !crate::caddy::valid_upstream(&req.upstream) {
        return Err(AppError::bad("invalid upstream"));
    }
    if state.db.get_domain(id)?.is_none() {
        return Err(AppError::new(StatusCode::NOT_FOUND, "domain not found"));
    }
    state.db.update_domain(id, &req.upstream, req.tls, req.enabled)?;
    let _ = crate::caddy::sync(&state).await;
    state.db.audit(&user.username, "domain_update", &id.to_string())?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_domain(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> Res<Json<Value>> {
    if state.db.get_domain(id)?.is_none() {
        return Err(AppError::new(StatusCode::NOT_FOUND, "domain not found"));
    }
    state.db.delete_domain(id)?;
    let _ = crate::caddy::sync(&state).await;
    state.db.audit(&user.username, "domain_delete", &id.to_string())?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn domain_history(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(id): Path<i64>,
) -> Res<Json<Value>> {
    let history = state.db.domain_history(id, 500)?;
    Ok(Json(json!({ "history": history })))
}

pub async fn check_domain(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> Res<Json<Value>> {
    let Some(d) = state.db.get_domain(id)? else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "domain not found"));
    };
    let ck = crate::monitor::DomainMonitor::new(&state).check(d.id, &d.host, d.tls).await;
    state.db.insert_check(&ck)?;
    state.db.audit(&user.username, "domain_check", &d.host)?;
    Ok(Json(json!({ "check": ck })))
}

// ---------------- caddy ----------------

pub async fn caddy_status(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let status = crate::caddy::status(&state).await;
    let config = crate::caddy::render_caddyfile(&state).unwrap_or_default();
    Ok(Json(json!({ "status": status, "generated": config })))
}

pub async fn caddy_sync(State(state): State<SharedState>, user: AuthUser) -> Res<Json<Value>> {
    let ok = crate::caddy::sync(&state).await?;
    state.db.audit(&user.username, "caddy_sync", "")?;
    Ok(Json(json!({ "ok": ok })))
}

// ---------------- files ----------------

#[derive(Deserialize)]
pub struct PathQuery {
    #[serde(default)]
    pub path: String,
}

pub async fn files_list(
    State(state): State<SharedState>,
    _user: AuthUser,
    Query(q): Query<PathQuery>,
) -> Res<Json<Value>> {
    let entries = files::list(&state, &q.path).await?;
    Ok(Json(json!({ "path": q.path, "entries": entries })))
}

pub async fn files_tree_route(
    State(state): State<SharedState>,
    _user: AuthUser,
    Query(q): Query<PathQuery>,
) -> Res<Json<Value>> {
    let entries = files::tree(&state, &q.path, 3).await?;
    Ok(Json(json!({ "path": q.path, "entries": entries })))
}

pub async fn files_read(
    State(state): State<SharedState>,
    _user: AuthUser,
    Query(q): Query<PathQuery>,
) -> Res<Json<Value>> {
    let data = files::read_file(&state, &q.path, 2 * 1024 * 1024).await?;
    let is_utf8 = std::str::from_utf8(&data).is_ok();
    let content = String::from_utf8_lossy(&data).to_string();
    Ok(Json(json!({ "path": q.path, "content": content, "binary": !is_utf8 })))
}

#[derive(Deserialize)]
pub struct WriteReq {
    pub path: String,
    pub content: String,
}

pub async fn files_write(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<WriteReq>,
) -> Res<Json<Value>> {
    files::write_file(&state, &req.path, req.content.as_bytes()).await?;
    state.db.audit(&user.username, "file_write", &req.path)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn files_mkdir(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<PathQuery>,
) -> Res<Json<Value>> {
    files::mkdir(&state, &req.path).await?;
    state.db.audit(&user.username, "file_mkdir", &req.path)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn files_delete(
    State(state): State<SharedState>,
    user: AuthUser,
    Query(q): Query<PathQuery>,
) -> Res<Json<Value>> {
    files::delete(&state, &q.path).await?;
    state.db.audit(&user.username, "file_delete", &q.path)?;
    Ok(Json(json!({ "ok": true })))
}


#[derive(Deserialize)]
pub struct RenameReq {
    pub from: String,
    pub to: String,
}

pub async fn files_rename(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<RenameReq>,
) -> Res<Json<Value>> {
    files::rename(&state, &req.from, &req.to).await?;
    state.db.audit(&user.username, "file_rename", &format!("{} -> {}", req.from, req.to))?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct ChmodReq {
    pub path: String,
    pub mode: u32,
}

pub async fn files_chmod(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<ChmodReq>,
) -> Res<Json<Value>> {
    files::chmod(&state, &req.path, req.mode).await?;
    state.db.audit(&user.username, "file_chmod", &req.path)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn files_copy(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<RenameReq>,
) -> Res<Json<Value>> {
    files::copy_path(&state, &req.from, &req.to).await?;
    state.db.audit(&user.username, "file_copy", &format!("{} -> {}", req.from, req.to))?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn files_download(
    State(state): State<SharedState>,
    _user: AuthUser,
    Query(q): Query<PathQuery>,
) -> Res<Response> {
    let (_, path) = files::resolve(&state, &q.path)?;
    let data = tokio::fs::read(&path).await?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".into());
    let mime = mime_guess::from_path(&path)
        .first_raw()
        .unwrap_or("application/octet-stream");
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    // Sanitize the filename for the header.
    let safe_name: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect();
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{safe_name}\""))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    Ok((headers, data).into_response())
}

pub async fn files_upload(
    State(state): State<SharedState>,
    user: AuthUser,
    mut multipart: Multipart,
) -> Res<Json<Value>> {
    let mut dest_dir: Option<String> = None;
    let mut saved = Vec::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::bad(format!("upload: {e}")))?
    {
        let name = field.name().unwrap_or("").to_string();
        if name == "path" {
            dest_dir = Some(
                field
                    .text()
                    .await
                    .map_err(|e| AppError::bad(format!("upload: {e}")))?,
            );
            continue;
        }
        if name != "file" && name != "files" {
            continue;
        }
        let filename = field.file_name().unwrap_or("upload").to_string();
        let base = std::path::Path::new(&filename)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "upload".into());
        let dir = dest_dir.clone().unwrap_or_default();
        let rel = if dir.trim_matches('/').is_empty() {
            base.clone()
        } else {
            format!("{}/{}", dir.trim_matches('/'), base)
        };
        let (_, path) = files::resolve(&state, &rel)?;
        let mut f = tokio::fs::File::create(&path).await?;
        use tokio::io::AsyncWriteExt;
        let mut field = field;
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| AppError::bad(format!("upload: {e}")))?
        {
            f.write_all(&chunk).await?;
        }
        f.flush().await?;
        saved.push(rel);
    }
    state
        .db
        .audit(&user.username, "file_upload", &saved.join(", "))?;
    Ok(Json(json!({ "ok": true, "saved": saved })))
}

// ---------------- audit ----------------

pub async fn audit_list(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    // Return last 200 audit rows.
    let entries = state.db.audit_tail(200)?;
    Ok(Json(json!({ "entries": entries })))
}

// ---------------- terminal websocket ----------------

pub async fn ws_metrics(
    State(state): State<SharedState>,
    headers: HeaderMap,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> Response {
    if !auth::origin_ok(&headers, state.cfg.allowed_origin.as_deref()) {
        return (StatusCode::FORBIDDEN, "bad origin").into_response();
    }
    let Some(token) = auth::ws_token(&headers) else {
        return (StatusCode::UNAUTHORIZED, "authentication required").into_response();
    };
    if state.sessions.get(&token).is_none() {
        return (StatusCode::UNAUTHORIZED, "session expired").into_response();
    }
    ws.on_upgrade(move |socket| crate::terminal::ws_dashboard(socket))
}

pub async fn ws_terminal(
    State(state): State<SharedState>,
    headers: HeaderMap,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> Response {
    if !auth::origin_ok(&headers, state.cfg.allowed_origin.as_deref()) {
        return (StatusCode::FORBIDDEN, "bad origin").into_response();
    }
    let Some(token) = auth::ws_token(&headers) else {
        return (StatusCode::UNAUTHORIZED, "authentication required").into_response();
    };
    if state.sessions.get(&token).is_none() {
        return (StatusCode::UNAUTHORIZED, "session expired").into_response();
    }
    let user = state.terminal_user.clone();
    let username = state
        .sessions
        .get(&token)
        .map(|s| s.username)
        .unwrap_or_default();
    let _ = state.db.audit(&username, "terminal_open", "");
    ws.on_upgrade(move |socket| crate::terminal::ws_terminal(socket, user))
}
