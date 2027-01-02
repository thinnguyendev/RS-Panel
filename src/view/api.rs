use std::net::SocketAddr;
use std::path::PathBuf;

use axum::extract::{ConnectInfo, Multipart, Path, Query, State};
use crate::model::config::State as SharedState;
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::auth::{self, SESSION_TTL};
use crate::view::http::{self, AuthUser, Portal, COOKIE_NAME};
use crate::model::err::{AppError, Res};
use crate::model::guard::{self, Policy};
use crate::model::second;
use crate::model::files::{self, Op};
use crate::presenter::{accounts, auth as auth_uc};

// ---------------- auth ----------------

#[derive(Deserialize)]
pub struct LoginReq {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub totp: Option<String>,
    /// Send a code by email now.
    #[serde(default)]
    pub send_email: bool,
    #[serde(default)]
    pub captcha: Option<String>,
}

pub async fn auth_status(
    State(state): State<SharedState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    portal: Option<Extension<Portal>>,
    headers: HeaderMap,
) -> Res<Json<Value>> {
    let has_users = state.db.user_count()? > 0;
    // Lets the UI skip the authenticated /auth/me call (and its 401) when the
    // visitor has no session yet.
    let account = http::get_cookie(&headers, COOKIE_NAME)
        .and_then(|t| state.sessions.get(&t))
        .and_then(|s| state.db.account(s.user_id).ok().flatten())
        .filter(|a| !a.profile.suspended && portal.as_ref().is_none_or(|p| p.0 .0 == a.id));
    let authenticated = account.is_some();
    let guard = &state.sessions.guard;
    let ip = http::client_ip(&headers, Some(addr.ip()), state.cfg.trust_proxy);
    Ok(Json(json!({
        "captcha": if authenticated { Value::Null } else { guard.captcha_json(&guard.sign_in_policy(&state.db), &ip) },
        "has_users": has_users,
        "authenticated": authenticated,
        "sub": account.is_some_and(|a| a.sub),
        "passkeys": crate::model::passkey::rp_id(&headers).is_some_and(|rp| state.db.has_passkeys(&rp).unwrap_or(false)),
        // Strangers need not know which release this is.
        "version": if authenticated { env!("CARGO_PKG_VERSION") } else { "" },
        "hostname": sysinfo::System::host_name().unwrap_or_default(),
        "timezone": crate::model::prefs::effective_timezone(&state),
    })))
}

/// Lightweight health snapshot for the UI top bar: Docker/Caddy availability
/// without the full system sampling done by `/api/system`.
pub async fn health(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let caddy = crate::model::caddy::status(&state).await;
    let docker = crate::model::docker::ping(&state).await;
    let hosting = state.cfg.hosting.as_ref();
    let nginx = if let Some(h) = hosting {
        let running = crate::model::cmd::run(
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
        "timezone": crate::model::prefs::effective_timezone(&state),
        "server_timezone": crate::model::prefs::server_timezone(),
        "docker": docker,
        "update": if crate::model::access::sub().is_none() { crate::model::update::offered(&state) } else { None },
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
    let login = auth_uc::bootstrap(&state, &req.username, &req.password)?;
    Ok(session_response(&state, login, None))
}

/// Build the Set-Cookie + JSON response shared by login and bootstrap.
pub fn session_response(state: &SharedState, login: auth_uc::Login, portal: Option<i64>) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::SET_COOKIE,
        http::session_cookie(
            &login.token,
            SESSION_TTL.as_secs() as i64,
            portal.is_some() || cookie_secure(state),
            &portal.map_or_else(|| state.cfg.cookie_path(), |_| "/".into()),
        ),
    );
    (
        headers,
        Json(json!({ "ok": true, "user": { "id": login.user.id, "username": login.user.username } })),
    )
        .into_response()
}

fn cookie_secure(state: &SharedState) -> bool {
    state.cfg.tls.is_some() || state.cfg.trust_proxy
}

pub async fn login(
    State(state): State<SharedState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    portal: Option<Extension<Portal>>,
    headers: HeaderMap,
    Json(req): Json<LoginReq>,
) -> Res<Response> {
    let portal = portal.map(|p| p.0 .0);
    let ip = http::client_ip(&headers, Some(addr.ip()), state.cfg.trust_proxy);
    let login = auth_uc::login(
        &state,
        &req.username,
        &req.password,
        req.totp.as_deref(),
        req.send_email,
        req.captcha.as_deref(),
        &ip,
        portal,
    )
    .await?;
    Ok(session_response(&state, login, portal))
}

/// Options for `navigator.credentials.get`.
pub async fn passkey_start(headers: HeaderMap) -> Res<Json<Value>> {
    Ok(Json(crate::model::passkey::start_login(&headers)?))
}

pub async fn passkey_login(
    State(state): State<SharedState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    portal: Option<Extension<Portal>>,
    headers: HeaderMap,
    Json(reply): Json<crate::model::passkey::Reply>,
) -> Res<Response> {
    let portal = portal.map(|p| p.0 .0);
    let ip = http::client_ip(&headers, Some(addr.ip()), state.cfg.trust_proxy);
    let login = auth_uc::login_passkey(&state, &headers, &reply, &ip, portal)?;
    Ok(session_response(&state, login, portal))
}

/// A picture for the panel's own captcha.
pub async fn captcha_picture(State(state): State<SharedState>) -> Json<Value> {
    Json(state.sessions.guard.new_picture())
}

pub async fn protection_get(
    State(state): State<SharedState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    _user: AuthUser,
) -> Json<Value> {
    let guard = &state.sessions.guard;
    let p = guard.policy(&state.db);
    let mut policy = json!(p);
    // The secret is never sent back, only whether there is one.
    policy["secret"] = json!("");
    policy["has_secret"] = json!(!p.secret.is_empty());
    Json(json!({
        "policy": policy,
        "blocked": guard.blocked(),
        "under_attack": guard.under_attack(),
        "your_address": http::client_ip(&headers, Some(addr.ip()), state.cfg.trust_proxy),
    }))
}

#[derive(Deserialize)]
pub struct ProtectionReq {
    pub policy: Policy,
    /// Solved with the new keys; proves that they work before they are saved.
    #[serde(default)]
    pub captcha_token: Option<String>,
}

pub async fn protection_set(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<ProtectionReq>,
) -> Res<Json<Value>> {
    let guard = &state.sessions.guard;
    let old = Policy::load(&state.db);
    let mut new = req.policy;
    new.site_key = new.site_key.trim().to_string();
    new.secret = new.secret.trim().to_string();
    if !new.captcha.external() {
        new.site_key.clear();
        new.secret.clear();
    } else if new.secret.is_empty() && new.captcha == old.captcha {
        new.secret = old.secret.clone();
    }
    new.validate()?;
    let keys_changed = (new.captcha, &new.site_key, &new.secret) != (old.captcha, &old.site_key, &old.secret);
    if new.captcha.external() && keys_changed {
        let token = req.captcha_token.as_deref().unwrap_or_default();
        if !guard::check_captcha(&state, &new, token).await? {
            return Err(AppError::bad("The provider rejected this captcha. Check that both keys belong together and allow this domain."));
        }
    }
    guard.store(&state.db, &new)?;
    state.db.audit(
        &user.username,
        "signin_protection",
        &format!("{} failures in {} min, block {} min, {} requests/min, captcha {:?}", new.max_failures, new.window_minutes, new.block_minutes, new.requests_per_minute, new.captcha),
    )?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct UnblockReq {
    pub address: String,
}

pub async fn protection_unblock(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<UnblockReq>,
) -> Res<Json<Value>> {
    if !state.sessions.guard.clear(&req.address) {
        return Err(AppError::new(StatusCode::NOT_FOUND, "this address is not blocked"));
    }
    state.db.audit(&user.username, "login_unblocked", &req.address)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn logout(State(state): State<SharedState>, headers: HeaderMap) -> Res<Response> {
    let token = http::get_cookie(&headers, COOKIE_NAME);
    auth_uc::logout(&state, token.as_deref());
    let mut out_headers = HeaderMap::new();
    out_headers.insert(
        header::SET_COOKIE,
        http::session_cookie("", 0, cookie_secure(&state), &state.cfg.cookie_path()),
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
    headers: HeaderMap,
    Json(req): Json<PasswordReq>,
) -> Res<Json<Value>> {
    // Guesses count here too: a borrowed session must not reveal the password.
    crate::view::accounts_api::confirm(&state, &user, &req.current)?;
    accounts::change_password(&state.db, &user.username, &req.current, &req.new)?;
    // Whoever else is signed in to this account has to know the new password.
    state.sessions.revoke_others(user.id, http::token_from_headers(&headers).as_deref());
    crate::model::link::cancel_open(&state, user.id);
    state.db.audit(&user.username, "password_changed", "")?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct TotpSetupReq {
    #[serde(default)]
    pub password: String,
}
pub async fn totp_setup(State(state): State<SharedState>, user: AuthUser, Json(r): Json<TotpSetupReq>) -> Res<Json<Value>> {
    // Otherwise a borrowed session could lock the owner out.
    crate::view::accounts_api::confirm(&state, &user, &r.password)?;
    let secret = accounts::totp_setup(&state.db, &user.username)?;
    let url = auth::otpauth_url("RSPanel", &user.username, &secret);
    let svg = qr_svg(&url)?;
    Ok(Json(json!({ "secret": secret, "otpauth_url": url, "qr_svg": svg })))
}

#[derive(Deserialize)]
pub struct TotpCodeReq {
    pub code: String,
}

pub async fn totp_enable(State(state): State<SharedState>, user: AuthUser, Json(req): Json<TotpCodeReq>) -> Res<Json<Value>> {
    accounts::totp_enable(&state.db, &user.username, &req.code)?;
    state.db.audit(&user.username, "totp_enabled", "")?;
    Ok(Json(json!({ "ok": true, "recovery": second::first_recovery(&state.db, user.id)? })))
}

/// The password and a code of any kind, before a second step is taken away.
#[derive(Deserialize)]
pub struct ProofReq {
    pub password: String,
    pub code: String,
}
fn proof(state: &SharedState, user: &AuthUser, r: &ProofReq) -> Res<crate::model::db::User> {
    crate::view::accounts_api::confirm(state, user, &r.password)?;
    let (u, _) = accounts::find(&state.db, &user.username)?;
    let key = format!("proof:{}", user.id);
    let guard = &state.sessions.guard;
    let policy = guard.policy(&state.db);
    if let Err(m) = guard.begin(&policy, &key, "") {
        return Err(AppError::new(StatusCode::TOO_MANY_REQUESTS, format!("Too many wrong codes. Try again in {m} min.")));
    }
    if second::check(state, &u, &r.code)?.is_none() {
        guard.fail(&policy, &key, "");
        return Err(AppError::bad("this code is not right, or it has expired"));
    }
    guard.clear(&key);
    Ok(u)
}

pub async fn totp_disable(State(state): State<SharedState>, user: AuthUser, Json(req): Json<ProofReq>) -> Res<Json<Value>> {
    let u = proof(&state, &user, &req)?;
    state.db.set_totp(u.id, None, false)?;
    second::dropped_app(&state.db, u.id)?;
    state.db.audit(&user.username, "totp_disabled", "")?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn second_get(State(state): State<SharedState>, user: AuthUser) -> Res<Json<Value>> {
    let (u, _) = accounts::find(&state.db, &user.username)?;
    Ok(Json(second::status(&state, &u)?))
}
/// A code to the address that is already confirmed, to prove it is still you.
pub async fn second_send(State(state): State<SharedState>, user: AuthUser) -> Res<Json<Value>> {
    let (u, _) = accounts::find(&state.db, &user.username)?;
    let s = state.db.second(u.id)?;
    if !s.email_on {
        return Err(AppError::bad("codes by email are not turned on"));
    }
    Ok(Json(json!({ "sent": second::send(&state, &u, &s.email).await? })))
}

#[derive(Deserialize)]
pub struct EmailReq {
    #[serde(default)]
    pub password: String,
    pub email: String,
    #[serde(default)]
    pub code: String,
}
pub async fn email_setup(State(state): State<SharedState>, user: AuthUser, Json(r): Json<EmailReq>) -> Res<Json<Value>> {
    crate::view::accounts_api::confirm(&state, &user, &r.password)?;
    let to = r.email.trim();
    if !to.contains('@') || !crate::model::alerts::valid_email(to) {
        return Err(AppError::bad("invalid email address"));
    }
    let (u, _) = accounts::find(&state.db, &user.username)?;
    if state.db.second(u.id)?.email_on {
        return Err(AppError::bad("codes by email are already on; turn them off first"));
    }
    Ok(Json(json!({ "sent": second::send(&state, &u, to).await? })))
}
pub async fn email_enable(State(state): State<SharedState>, user: AuthUser, Json(r): Json<EmailReq>) -> Res<Json<Value>> {
    let (u, _) = accounts::find(&state.db, &user.username)?;
    second::confirm_email(&state, &u, r.email.trim(), &r.code)?;
    state.db.audit(&user.username, "second_email_on", &second::mask(r.email.trim()))?;
    Ok(Json(json!({ "ok": true, "recovery": second::first_recovery(&state.db, u.id)? })))
}
pub async fn email_disable(State(state): State<SharedState>, user: AuthUser, Json(r): Json<ProofReq>) -> Res<Json<Value>> {
    let u = proof(&state, &user, &r)?;
    second::drop_email(&state.db, &u)?;
    state.db.audit(&user.username, "second_email_off", "")?;
    Ok(Json(json!({ "ok": true })))
}
pub async fn recovery_new(State(state): State<SharedState>, user: AuthUser, Json(r): Json<ProofReq>) -> Res<Json<Value>> {
    let u = proof(&state, &user, &r)?;
    let codes = second::new_recovery(&state.db, u.id)?;
    state.db.audit(&user.username, "recovery_codes", "")?;
    Ok(Json(json!({ "recovery": codes })))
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
            "caddy": crate::model::caddy::status(&state).await,
            "docker": crate::model::docker::ping(&state).await,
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
    let up = crate::model::docker::ping(&state).await;
    Ok(Json(json!({ "available": up })))
}

pub async fn docker_containers(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let containers = crate::model::docker::list_containers(&state).await?;
    Ok(Json(json!({ "containers": containers })))
}

pub async fn docker_action(
    State(state): State<SharedState>,
    user: AuthUser,
    Path((id, action)): Path<(String, String)>,
) -> Res<Json<Value>> {
    crate::model::docker::container_action(&state, &id, &action).await?;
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
    let logs = crate::model::docker::container_logs(&state, &id, q.tail).await?;
    Ok(Json(json!({ "logs": logs })))
}

pub async fn docker_stats(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(id): Path<String>,
) -> Res<Json<Value>> {
    let stats = crate::model::docker::container_stats(&state, &id).await?;
    Ok(Json(json!({ "stats": stats })))
}

// ---------------- apps (compose projects) ----------------

pub async fn list_apps(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let projects = crate::model::docker::list_projects(&state).await?;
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
    if !crate::model::docker::valid_app_name(&req.name) {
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
    if !crate::model::docker::valid_app_name(&name) {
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
    let out = crate::model::docker::compose(&state, &name, &args).await?;
    state.db.audit(&user.username, "app_action", &format!("{name}:{}", req.action))?;
    Ok(Json(json!({ "ok": true, "output": out })))
}

pub async fn get_app_compose(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    if !crate::model::docker::valid_app_name(&name) {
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
    if !crate::model::docker::valid_app_name(&name) {
        return Err(AppError::bad("invalid app name"));
    }
    let dir = PathBuf::from(&state.cfg.apps_dir).join(&name);
    if !dir.is_dir() {
        return Err(AppError::bad("app not found"));
    }
    let _ = crate::model::docker::compose(&state, &name, &["down"]).await;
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
    #[serde(default = "crate::view::api::default_true")]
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
    if !crate::model::caddy::valid_host(&host) {
        return Err(AppError::bad("invalid domain name"));
    }
    if !crate::model::caddy::valid_upstream(&req.upstream) {
        return Err(AppError::bad("invalid upstream (expected host:port)"));
    }
    let d = state.db.add_domain(&host, &req.upstream, req.tls)?;
    let sync = crate::model::caddy::sync(&state).await;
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
    #[serde(default = "crate::view::api::default_true")]
    pub tls: bool,
    #[serde(default = "crate::view::api::default_true")]
    pub enabled: bool,
}

pub async fn update_domain(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(req): Json<DomainUpdateReq>,
) -> Res<Json<Value>> {
    if !crate::model::caddy::valid_upstream(&req.upstream) {
        return Err(AppError::bad("invalid upstream"));
    }
    if state.db.get_domain(id)?.is_none() {
        return Err(AppError::new(StatusCode::NOT_FOUND, "domain not found"));
    }
    state.db.update_domain(id, &req.upstream, req.tls, req.enabled)?;
    let _ = crate::model::caddy::sync(&state).await;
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
    let _ = crate::model::caddy::sync(&state).await;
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
    let ck = crate::model::monitor::DomainMonitor::new(&state).check(d.id, &d.host, d.tls).await;
    state.db.insert_check(&ck)?;
    state.db.audit(&user.username, "domain_check", &d.host)?;
    Ok(Json(json!({ "check": ck })))
}

// ---------------- caddy ----------------

pub async fn caddy_status(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let status = crate::model::caddy::status(&state).await;
    let config = crate::model::caddy::render_caddyfile(&state).unwrap_or_default();
    Ok(Json(json!({ "status": status, "generated": config })))
}

pub async fn caddy_sync(State(state): State<SharedState>, user: AuthUser) -> Res<Json<Value>> {
    let ok = crate::model::caddy::sync(&state).await?;
    state.db.audit(&user.username, "caddy_sync", "")?;
    Ok(Json(json!({ "ok": ok })))
}

// ---------------- files ----------------

#[derive(Deserialize)]
pub struct PathQuery {
    #[serde(default)]
    pub path: String,
}

async fn file_op(state: &SharedState, user: &AuthUser, action: &str, detail: &str, op: Op) -> Res<Json<Value>> {
    let r = files::exec(state, op).await?;
    if !action.is_empty() {
        state.db.audit(&user.username, action, detail)?;
    }
    Ok(Json(r))
}

pub async fn files_list(State(st): State<SharedState>, u: AuthUser, Query(q): Query<PathQuery>) -> Res<Json<Value>> {
    file_op(&st, &u, "", "", Op::List { path: q.path }).await
}

pub async fn files_tree_route(State(st): State<SharedState>, u: AuthUser, Query(q): Query<PathQuery>) -> Res<Json<Value>> {
    file_op(&st, &u, "", "", Op::Tree { path: q.path }).await
}

pub async fn files_read(State(st): State<SharedState>, u: AuthUser, Query(q): Query<PathQuery>) -> Res<Json<Value>> {
    file_op(&st, &u, "", "", Op::Read { path: q.path }).await
}

#[derive(Deserialize)]
pub struct WriteReq {
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub create_only: bool,
}

pub async fn files_write(State(st): State<SharedState>, u: AuthUser, Json(r): Json<WriteReq>) -> Res<Json<Value>> {
    file_op(&st, &u, "file_write", &r.path.clone(), Op::Write { path: r.path, content: r.content, create_only: r.create_only }).await
}

pub async fn files_mkdir(State(st): State<SharedState>, u: AuthUser, Json(q): Json<PathQuery>) -> Res<Json<Value>> {
    file_op(&st, &u, "file_mkdir", &q.path.clone(), Op::Mkdir { path: q.path }).await
}

pub async fn files_delete(State(st): State<SharedState>, u: AuthUser, Query(q): Query<PathQuery>) -> Res<Json<Value>> {
    file_op(&st, &u, "file_delete", &q.path.clone(), Op::Delete { path: q.path }).await
}

#[derive(Deserialize)]
pub struct RenameReq {
    pub from: String,
    pub to: String,
}

pub async fn files_rename(State(st): State<SharedState>, u: AuthUser, Json(r): Json<RenameReq>) -> Res<Json<Value>> {
    file_op(&st, &u, "file_rename", &format!("{} -> {}", r.from, r.to), Op::Rename { from: r.from, to: r.to }).await
}

#[derive(Deserialize)]
pub struct ChmodReq {
    pub path: String,
    pub mode: u32,
}

pub async fn files_chmod(State(st): State<SharedState>, u: AuthUser, Json(r): Json<ChmodReq>) -> Res<Json<Value>> {
    file_op(&st, &u, "file_chmod", &r.path.clone(), Op::Chmod { path: r.path, mode: r.mode }).await
}

pub async fn files_copy(State(st): State<SharedState>, u: AuthUser, Json(r): Json<RenameReq>) -> Res<Json<Value>> {
    file_op(&st, &u, "file_copy", &format!("{} -> {}", r.from, r.to), Op::Copy { from: r.from, to: r.to }).await
}

#[derive(Deserialize)]
pub struct ArchiveReq {
    pub paths: Vec<String>,
    pub dest: String,
}

pub async fn files_archive(State(st): State<SharedState>, u: AuthUser, Json(r): Json<ArchiveReq>) -> Res<Json<Value>> {
    file_op(&st, &u, "file_archive", &r.dest.clone(), Op::Archive { paths: r.paths, dest: r.dest }).await
}

#[derive(Deserialize)]
pub struct ExtractReq {
    pub path: String,
    pub dest: String,
}

pub async fn files_extract(State(st): State<SharedState>, u: AuthUser, Json(r): Json<ExtractReq>) -> Res<Json<Value>> {
    file_op(&st, &u, "file_extract", &format!("{} -> {}", r.path, r.dest), Op::Extract { path: r.path, dest: r.dest }).await
}

pub async fn files_download(State(state): State<SharedState>, _user: AuthUser, Query(q): Query<PathQuery>) -> Res<Response> {
    let size = files::exec(&state, Op::Stat { path: q.path.clone() }).await?["size"].as_u64().unwrap_or(0);
    let fs = files::Fs::for_request(&state)?;
    let body = match crate::model::access::sub() {
        Some(a) => axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(crate::model::isolate::file_out(&state, &a, &fs, &q.path).await?)),
        None => axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(files::open_read(&files::resolve(&fs, &q.path)?.1)?))),
    };
    let name = q.path.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("download").to_string();
    let mime = mime_guess::from_path(&name).first_raw().unwrap_or("application/octet-stream");
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    // A file that grows or shrinks while it is sent must not break the reply.
    if crate::model::access::sub().is_none() {
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    }
    // Sanitize the filename for the header.
    let safe_name: String = name.chars().filter(|c| !c.is_control() && *c != '"' && *c != '\\').collect();
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{safe_name}\"")).unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    Ok((headers, body).into_response())
}

pub async fn files_upload(State(state): State<SharedState>, user: AuthUser, mut multipart: Multipart) -> Res<Json<Value>> {
    use tokio::io::AsyncWriteExt;
    let bad = |e: axum::extract::multipart::MultipartError| AppError::bad(format!("upload: {}", e.body_text()));
    let fs = files::Fs::for_request(&state)?;
    let own = crate::model::access::sub();
    let mut dir = String::new();
    let mut saved = Vec::new();
    while let Some(mut field) = multipart.next_field().await.map_err(bad)? {
        let name = field.name().unwrap_or("").to_string();
        if name == "path" {
            dir = field.text().await.map_err(bad)?.trim_matches('/').to_string();
            continue;
        }
        if name != "file" && name != "files" {
            continue;
        }
        let base = std::path::Path::new(field.file_name().unwrap_or("upload"))
            .file_name()
            .map_or_else(|| "upload".into(), |n| n.to_string_lossy().to_string());
        let rel = if dir.is_empty() { base } else { format!("{dir}/{base}") };
        match &own {
            Some(a) => {
                let mut to = crate::model::isolate::file_in(&state, a, &fs, &rel).await?;
                while let Some(chunk) = field.chunk().await.map_err(bad)? {
                    if to.write(&chunk).await.is_err() {
                        break; // the helper reports why
                    }
                }
                to.finish().await?;
            }
            None => {
                let mut f = tokio::fs::File::from_std(files::open_new(&files::resolve(&fs, &rel)?.1, false)?);
                while let Some(chunk) = field.chunk().await.map_err(bad)? {
                    f.write_all(&chunk).await?;
                }
                f.flush().await?;
            }
        }
        saved.push(rel);
    }
    state.db.audit(&user.username, "file_upload", &saved.join(", "))?;
    Ok(Json(json!({ "ok": true, "saved": saved })))
}

#[derive(Deserialize)]
pub struct FetchReq {
    pub url: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub name: String,
}

/// Download from an address on the internet into a folder.
pub async fn files_fetch(State(state): State<SharedState>, user: AuthUser, Json(r): Json<FetchReq>) -> Res<Json<Value>> {
    let out = crate::model::fetch::start(&state, &r.url, &r.path, &r.name).await?;
    // Without the full address: it may contain a token.
    state.db.audit(&user.username, "file_fetch", &format!("{} from {}", out["path"].as_str().unwrap_or(""), out["host"].as_str().unwrap_or("")))?;
    Ok(Json(out))
}
pub async fn files_fetches(_user: AuthUser) -> Json<Value> {
    Json(crate::model::fetch::list())
}
pub async fn files_fetch_stop(_user: AuthUser, Path(id): Path<u64>) -> Res<Json<Value>> {
    crate::model::fetch::remove(id)?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------- audit ----------------

pub async fn audit_list(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    let see = crate::model::access::user_scope(&state)?;
    let mut entries = state.db.audit_tail(3000)?;
    entries.retain(|e| see(e["user"].as_str().unwrap_or("")));
    entries.truncate(200);
    Ok(Json(json!({ "entries": entries })))
}

// ---------------- terminal websocket ----------------

/// Live sockets show the whole server, so they are for administrators.
fn ws_admin(state: &SharedState, headers: &HeaderMap) -> Result<AuthUser, Response> {
    if !http::origin_allowed(state, headers) {
        return Err((StatusCode::FORBIDDEN, "bad origin").into_response());
    }
    let session = http::token_from_headers(headers).and_then(|t| state.sessions.get(&t));
    let Some(s) = session else {
        return Err((StatusCode::UNAUTHORIZED, "authentication required").into_response());
    };
    match state.db.account(s.user_id) {
        Ok(Some(a)) if !a.sub => Ok(AuthUser { id: a.id, username: a.username }),
        _ => Err((StatusCode::FORBIDDEN, "administrators only").into_response()),
    }
}

/// Whether the session that opened a connection may still use it.
fn still_admin(state: &SharedState, headers: &HeaderMap) -> impl Fn() -> bool + use<> {
    let (state, token) = (state.clone(), http::token_from_headers(headers).unwrap_or_default());
    move || state.sessions.get(&token).is_some_and(|s| matches!(state.db.account(s.user_id), Ok(Some(a)) if !a.sub))
}

pub async fn ws_metrics(State(state): State<SharedState>, headers: HeaderMap, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    match ws_admin(&state, &headers) {
        Ok(_) => {
            let allowed = still_admin(&state, &headers);
            ws.on_upgrade(move |socket| crate::model::terminal::ws_dashboard(socket, allowed))
        }
        Err(r) => r,
    }
}

#[derive(Deserialize)]
pub struct TermQuery {
    id: String,
}

pub async fn ws_terminal(State(state): State<SharedState>, headers: HeaderMap, Query(q): Query<TermQuery>, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    let who = match ws_admin(&state, &headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let shell = match crate::model::terminal::attachable(who.id, &q.id) {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    let allowed = still_admin(&state, &headers);
    ws.on_upgrade(move |socket| crate::model::terminal::ws_terminal(socket, shell, allowed))
}

pub async fn terminals(user: AuthUser) -> Json<Value> {
    Json(crate::model::terminal::list(user.id))
}

#[derive(Deserialize)]
pub struct TermOpenReq {
    /// Folder to start in, as the file manager names it.
    dir: Option<String>,
    #[serde(default)]
    keep: bool,
}

pub async fn terminal_open(State(state): State<SharedState>, user: AuthUser, Json(r): Json<TermOpenReq>) -> Res<Json<Value>> {
    let t = crate::model::terminal::open(&state, user.id, r.dir, r.keep)?;
    let detail = [(t["root"] == true).then_some("root"), t["dir"].as_str()].into_iter().flatten().collect::<Vec<_>>().join(" in ");
    let _ = state.db.audit(&user.username, "terminal_open", &detail);
    Ok(Json(t))
}

pub async fn terminal_change(user: AuthUser, Path(id): Path<String>, Json(r): Json<crate::model::terminal::Change>) -> Res<Json<Value>> {
    Ok(Json(crate::model::terminal::change(user.id, &id, r)?))
}

pub async fn terminal_close(user: AuthUser, Path(id): Path<String>) -> Res<Json<Value>> {
    crate::model::terminal::close(user.id, &id).await?;
    Ok(Json(json!({ "ok": true })))
}
