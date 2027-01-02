//! Handlers for accounts and their addresses, and the sub accounts' own API
//! below `/api/my`. Every route there passes [`gate`] first.

use std::sync::Arc;

use axum::extract::{MatchedPath, Path, Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::access::{self, Actor, ACTOR};
use crate::model::config::State as SharedState;
use crate::model::db::{Account, Profile};
use crate::model::err::{AppError, Res};
use crate::model::hosting::{self, Site};
use crate::model::{auth, certs, databases, docker, gateway, isolate, pages, passkey, rootmode, update};
use crate::presenter::{accounts, members};
use crate::view::http::{token_from_headers, unauthorized, AuthUser, Portal};

type J = Res<Json<Value>>;

fn ok() -> J {
    Ok(Json(json!({ "ok": true })))
}
fn refuse(msg: &str) -> AppError {
    AppError::new(StatusCode::FORBIDDEN, msg)
}

// ---------------- in front of every request ----------------

/// Administrators work in a scope that hides private accounts.
pub async fn admin_scope(State(st): State<SharedState>, req: Request, next: Next) -> Response {
    let admin = token_from_headers(req.headers()).and_then(|t| st.sessions.get(&t)).and_then(|s| st.db.account(s.user_id).ok().flatten()).is_some_and(|a| !a.sub);
    let path = req.uri().path().to_string();
    ACTOR
        .scope(Actor::Admin, async move {
            // Everybody else is turned away by the handler itself.
            if admin {
                if let Err(e) = access::check_path(&st, &path).await {
                    return e.into_response();
                }
            }
            next.run(req).await
        })
        .await
}

/// Lets a sub account through to what it may use, and nothing else.
pub async fn gate(State(st): State<SharedState>, mut req: Request, next: Next) -> Response {
    let Some(a) = token_from_headers(req.headers()).and_then(|t| st.sessions.get(&t)).and_then(|s| st.db.account(s.user_id).ok().flatten()) else {
        return unauthorized("session expired");
    };
    let portal = req.extensions().get::<Portal>().copied();
    if !a.sub || a.profile.suspended || portal.is_some_and(|p| p.0 != a.id) {
        return unauthorized("session expired");
    }
    let matched = req.extensions().get::<MatchedPath>().map(|m| m.as_str().to_string()).unwrap_or_default();
    let route = matched.rsplit_once("/api/my").map_or("", |r| r.1).to_string();
    let Some(perm) = access::needs(req.method(), &route) else {
        return refuse("your account does not allow this").into_response();
    };
    if a.profile.must_change && !matches!(route.as_str(), "/health" | "/auth/me" | "/auth/password") {
        return refuse("choose a new password first").into_response();
    }
    if !perm.is_empty() && !a.can(perm) {
        return refuse("your account does not allow this").into_response();
    }
    if *req.method() == Method::POST {
        if let Err(e) = within_limit(&st, &a, &route) {
            return e.into_response();
        }
    }
    let path = req.uri().path().to_string();
    let path = path.split_once("/api/my").map_or(path.as_str(), |p| p.1).to_string();
    req.extensions_mut().insert(AuthUser { id: a.id, username: a.username.clone() });
    ACTOR
        .scope(Actor::Sub(Arc::new(a)), async move {
            match access::check_path(&st, &path).await {
                Ok(()) => next.run(req).await,
                Err(e) => e.into_response(),
            }
        })
        .await
}

fn usage(st: &SharedState, id: i64) -> Res<Value> {
    let owned = st.db.owned(id)?;
    let n = |k: &[&str]| owned.iter().filter(|o| k.contains(&o.0.as_str())).count();
    Ok(json!({ "site": n(&["site"]), "database": n(&["mysql", "postgres"]), "ftp": n(&["ftp"]), "backup": n(&["backup"]), "app": n(&["app", "container"]) }))
}

fn within_limit(st: &SharedState, a: &Account, route: &str) -> Res<()> {
    let kind = match route {
        "/sites" => "site",
        "/databases/{engine}" => "database",
        "/ftp" => "ftp",
        r if r.ends_with("/backup") || r == "/backup-upload" => "backup",
        _ => return Ok(()),
    };
    match a.profile.limits.get(kind) {
        Some(max) if usage(st, a.id)?[kind].as_u64().unwrap_or(0) >= *max as u64 => Err(refuse(&format!("your account is limited to {max} of these"))),
        _ => Ok(()),
    }
}

// ---------------- administrators: accounts ----------------

fn find(st: &SharedState, name: &str) -> Res<Account> {
    let (u, _) = accounts::find(&st.db, name)?;
    st.db.account(u.id)?.ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "user not found"))
}
/// For changes to the person's own data rather than to what they may use.
fn find_open(st: &SharedState, name: &str) -> Res<Account> {
    let a = find(st, name)?;
    if a.private {
        return Err(refuse("this account is private: only its owner can change this"));
    }
    Ok(a)
}
fn find_sub(st: &SharedState, name: &str) -> Res<Account> {
    let a = find(st, name)?;
    if !a.sub {
        return Err(AppError::bad("this is an administrator"));
    }
    Ok(a)
}

fn host(h: &HeaderMap) -> &str {
    h.get("host").and_then(|v| v.to_str().ok()).unwrap_or("localhost")
}

pub async fn users_list(State(st): State<SharedState>, u: AuthUser, h: HeaderMap) -> J {
    let mut rows = Vec::new();
    for a in st.db.accounts()? {
        let mut v = serde_json::to_value(&a)?;
        v["current"] = json!(a.id == u.id);
        v["url"] = json!(gateway::portal_url(&a.profile.domain, a.profile.port, host(&h)));
        if a.private {
            v["totp_enabled"] = Value::Null;
        } else if a.sub {
            v["usage"] = usage(&st, a.id)?;
        }
        rows.push(v);
    }
    Ok(Json(json!({
        "users": rows,
        "perms": access::PERMS.iter().map(|(id, group, label)| json!({ "id": id, "group": group, "label": label })).collect::<Vec<_>>(),
        "limits": access::LIMITS,
        "hosting": st.cfg.hosting.is_some(),
    })))
}

#[derive(Deserialize)]
pub struct AccessReq {
    #[serde(default)]
    pub perms: Vec<String>,
    #[serde(default)]
    pub limits: std::collections::BTreeMap<String, u32>,
    /// 0 chooses a free one; missing means the main address.
    pub port: Option<u16>,
}

fn checked(st: &SharedState, r: &AccessReq, id: Option<i64>) -> Res<(Vec<String>, std::collections::BTreeMap<String, u32>, Option<u16>)> {
    let perms: Vec<String> = access::PERMS.iter().map(|p| p.0.to_string()).filter(|p| r.perms.contains(p)).collect();
    if perms.len() != r.perms.iter().collect::<std::collections::HashSet<_>>().len() {
        return Err(AppError::bad("unknown permission"));
    }
    if r.limits.keys().any(|k| !access::LIMITS.contains(&k.as_str())) {
        return Err(AppError::bad("unknown limit"));
    }
    let port = match r.port {
        Some(0) => Some(gateway::free_port(st)?),
        Some(p) => {
            gateway::check_port(st, p, id)?;
            Some(p)
        }
        None => None,
    };
    Ok((perms, r.limits.clone(), port))
}

#[derive(Deserialize)]
pub struct CreateReq {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub sub: bool,
    #[serde(default)]
    pub private: bool,
    /// Your own password, for a new administrator.
    #[serde(default)]
    pub confirm: String,
    #[serde(flatten)]
    pub access: AccessReq,
}

pub async fn users_create(State(st): State<SharedState>, u: AuthUser, h: HeaderMap, Json(r): Json<CreateReq>) -> J {
    let name = r.username.trim();
    if !r.sub {
        if r.private {
            return Err(AppError::bad("only sub accounts can be private"));
        }
        // A borrowed session, or one from a linked panel, must not turn itself
        // into an account with a password of its own.
        confirm(&st, &u, &r.confirm)?;
        let c = accounts::create(&st.db, name, &r.password)?;
        st.db.audit(&u.username, "user_create", &format!("{} (id {})", c.username, c.id))?;
        return Ok(Json(json!({ "ok": true, "user": { "id": c.id, "username": c.username } })));
    }
    accounts::validate_username(name)?;
    accounts::validate_password(&r.password)?;
    if st.db.find_user(name)?.is_some() {
        return Err(AppError::bad("username already exists"));
    }
    let (perms, limits, port) = checked(&st, &r.access, None)?;
    let profile = Profile { perms, limits, port, must_change: true, ..Default::default() };
    let id = st.db.create_sub(name, &auth::hash_password(&r.password)?, r.private, &profile)?;
    st.db.audit(&u.username, "user_create", &format!("{name} (sub account{})", if r.private { ", private" } else { "" }))?;
    let opened = gateway::sync(&st).await;
    Ok(Json(json!({ "ok": true, "user": { "id": id, "username": name }, "port": port, "url": gateway::portal_url("", port, host(&h)), "warning": opened.err().map(|e| e.msg) })))
}

pub async fn users_access(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>, Json(r): Json<AccessReq>) -> J {
    let a = find_sub(&st, &name)?;
    let (perms, limits, port) = checked(&st, &r, Some(a.id))?;
    if port.is_none() && !a.profile.domain.is_empty() {
        return Err(AppError::bad("remove the account's domain before its port"));
    }
    st.db.edit_profile(a.id, |p| (p.perms, p.limits, p.port) = (perms, limits, port))?;
    if port != a.profile.port {
        st.sessions.revoke_user(a.id);
        gateway::sync(&st).await?;
        if !a.profile.domain.is_empty() {
            gateway::set_domain(&st, Some(a.id), &a.profile.domain).await?;
        }
    }
    st.db.audit(&u.username, "user_access", &name)?;
    Ok(Json(json!({ "ok": true, "port": port })))
}

#[derive(Deserialize)]
pub struct SuspendReq {
    pub suspended: bool,
}

pub async fn users_suspend(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>, Json(r): Json<SuspendReq>) -> J {
    let a = find_sub(&st, &name)?;
    members::suspend(&st, a.id, r.suspended).await?;
    st.db.audit(&u.username, if r.suspended { "user_suspend" } else { "user_resume" }, &name)?;
    ok()
}

#[derive(Deserialize)]
pub struct DomainReq {
    #[serde(default)]
    pub domain: String,
}

pub async fn users_domain(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>, Json(r): Json<DomainReq>) -> J {
    let a = find_sub(&st, &name)?;
    let v = gateway::set_domain(&st, Some(a.id), &r.domain).await?;
    st.db.audit(&u.username, "user_domain", &format!("{name}: {}", r.domain.trim()))?;
    Ok(Json(v))
}

pub async fn panel_domain_get(State(st): State<SharedState>, _u: AuthUser) -> J {
    let d = gateway::panel_domain(&st);
    let entrance = st.cfg.entrance_path().unwrap_or_default();
    Ok(Json(json!({ "domain": d, "hosting": st.cfg.hosting.is_some(), "url": if d.is_empty() { Value::Null } else { json!(format!("https://{d}{entrance}/")) }, "cert": certs::panel_view(&st) })))
}

#[derive(Deserialize)]
pub struct PanelCert {
    pub target: String,
    pub how: String,
    #[serde(default)]
    pub fullchain: String,
    #[serde(default)]
    pub key: String,
}
pub async fn panel_cert_set(State(st): State<SharedState>, u: AuthUser, Json(r): Json<PanelCert>) -> J {
    let v = certs::set_panel(&st, &r.target, &r.how, &r.fullchain, &r.key).await?;
    st.db.audit(&u.username, "panel_cert", &format!("{}: {}", r.target, r.how))?;
    Ok(Json(v))
}

// ---------------- new versions of the panel ----------------

pub async fn update_get(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(update::view(&st).await))
}
pub async fn update_check(State(st): State<SharedState>, _u: AuthUser) -> J {
    update::refresh(&st).await?;
    Ok(Json(update::view(&st).await))
}
#[derive(Deserialize)]
pub struct UpdateCheck {
    pub check: bool,
}
pub async fn update_set(State(st): State<SharedState>, u: AuthUser, Json(r): Json<UpdateCheck>) -> J {
    update::set_check(&st, r.check)?;
    st.db.audit(&u.username, "update_check", if r.check { "on" } else { "off" })?;
    Ok(Json(json!({ "ok": true })))
}
#[derive(Deserialize)]
pub struct UpdateStart {
    pub version: String,
}
pub async fn update_start(State(st): State<SharedState>, u: AuthUser, Json(r): Json<UpdateStart>) -> J {
    let job = update::start(&st, &r.version, &u.username).await?;
    st.db.audit(&u.username, "panel_update", &format!("{} -> {}", update::CURRENT, r.version))?;
    Ok(Json(json!({ "job": job })))
}

pub async fn panel_domain_set(State(st): State<SharedState>, u: AuthUser, Json(r): Json<DomainReq>) -> J {
    let v = gateway::set_domain(&st, None, &r.domain).await?;
    st.db.audit(&u.username, "panel_domain", r.domain.trim())?;
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct RenameReq {
    pub new_username: String,
}

pub async fn users_rename(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>, Json(r): Json<RenameReq>) -> J {
    let a = find_open(&st, &name)?;
    let new = r.new_username.trim();
    accounts::rename(&st.db, &name, new)?;
    crate::model::jobs::relabel(&st, &name, new);
    st.sessions.revoke_user(a.id);
    st.db.audit(&u.username, "user_rename", &format!("{name} -> {new}"))?;
    Ok(Json(json!({ "ok": true, "renamed_current": a.id == u.id })))
}

#[derive(Deserialize)]
pub struct PasswordReq {
    pub password: String,
    /// Your own password, when it is about another administrator.
    #[serde(default)]
    pub confirm: String,
}

/// Reset somebody else's password. Your own needs the current one (Settings).
pub async fn users_password(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>, Json(r): Json<PasswordReq>) -> J {
    let a = find_open(&st, &name)?;
    if a.id == u.id {
        return Err(AppError::bad("change your own password from Settings (current password required)"));
    }
    if !a.sub {
        confirm(&st, &u, &r.confirm)?;
    }
    accounts::reset_password(&st.db, &name, &r.password)?;
    if a.sub {
        st.db.edit_profile(a.id, |p| p.must_change = true)?;
    }
    st.sessions.revoke_user(a.id);
    crate::model::link::cancel_open(&st, a.id);
    st.db.audit(&u.username, "user_password_reset", &name)?;
    ok()
}

#[derive(Deserialize)]
pub struct DeleteQuery {
    #[serde(default)]
    pub purge: bool,
}

pub async fn users_delete(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>, Query(q): Query<DeleteQuery>) -> J {
    let a = find(&st, &name)?;
    if a.id == u.id {
        return Err(AppError::bad("you cannot delete the account you are signed in with"));
    }
    if a.sub {
        members::delete(&st, &a, q.purge).await?;
    } else {
        accounts::delete(&st.db, &name)?;
        st.sessions.revoke_user(a.id);
    }
    crate::model::jobs::relabel(&st, &name, &format!("{name} (deleted)"));
    st.db.audit(&u.username, "user_delete", &format!("{name}{}", if q.purge { " with its data" } else { "" }))?;
    ok()
}

/// Everything that can change hands, with its owner.
pub async fn resources(State(st): State<SharedState>, _u: AuthUser) -> J {
    let names: std::collections::HashMap<i64, String> = st.db.accounts()?.into_iter().map(|a| (a.id, a.username)).collect();
    let (dbs, apps, containers, ftp) = tokio::join!(databases::list(&st), docker::list_projects(&st), docker::list_containers(&st), crate::model::ftp::list(&st));
    let mut found: Vec<(&str, String, String)> = Vec::new();
    if st.cfg.hosting.is_some() {
        found.extend(hosting::list_sites(&st).await?.into_iter().map(|s| ("site", s.name, s.kind)));
    }
    let dbs = dbs.unwrap_or_default();
    for e in ["mysql", "postgres"] {
        found.extend(dbs[e]["databases"].as_array().into_iter().flatten().filter_map(|d| Some((e, d["name"].as_str()?.to_string(), String::new()))));
    }
    let apps: Vec<String> = apps.unwrap_or_default().into_iter().map(|a| a.name).collect();
    // Containers of a Compose app go with the app.
    found.extend(containers.unwrap_or_default().into_iter().filter(|c| !apps.contains(&c.project)).map(|c| ("container", c.name, c.image)));
    found.extend(apps.into_iter().map(|a| ("app", a, String::new())));
    found.extend(ftp.unwrap_or_default().into_iter().filter_map(|a| Some(("ftp", a["login"].as_str()?.to_string(), a["home"].as_str().unwrap_or("").to_string()))));
    let mut owners = std::collections::HashMap::new();
    for k in access::KINDS {
        owners.insert(*k, st.db.owners(k)?);
    }
    let rows: Vec<Value> = found.into_iter().map(|(kind, name, note)| json!({ "kind": kind, "owner": owners[kind].get(&name).and_then(|o| names.get(&o.0)), "name": name, "note": note })).collect();
    Ok(Json(json!({ "resources": rows })))
}

#[derive(Deserialize)]
pub struct Item {
    pub kind: String,
    pub name: String,
}
#[derive(Deserialize)]
pub struct TransferReq {
    pub items: Vec<Item>,
    /// Sub account, or empty for the administrators.
    #[serde(default)]
    pub to: String,
}

pub async fn transfer(State(st): State<SharedState>, u: AuthUser, Json(mut r): Json<TransferReq>) -> J {
    let to = if r.to.is_empty() { None } else { Some(find_sub(&st, &r.to)?) };
    if to.as_ref().is_some_and(|a| a.profile.suspended) {
        return Err(AppError::bad("this account is suspended"));
    }
    if r.items.is_empty() || r.items.len() > 200 {
        return Err(AppError::bad("choose what to hand over"));
    }
    r.items.sort_by_key(|i| i.kind != "site");
    let (mut moved, mut failed) = (0, Vec::new());
    for i in &r.items {
        match members::transfer(&st, &i.kind, &i.name, to.as_ref().map(|a| a.id)).await {
            Ok(()) => {
                moved += 1;
                st.db.audit(&u.username, "transfer", &format!("{} {} -> {}", i.kind, i.name, if r.to.is_empty() { "administrators" } else { &r.to }))?;
            }
            Err(e) => failed.push(json!({ "name": i.name, "error": e.msg })),
        }
    }
    Ok(Json(json!({ "moved": moved, "failed": failed })))
}

// ---------------- administrators: pages and root access ----------------

pub async fn pages_list(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(pages::list(&st)))
}
pub async fn page_get(State(st): State<SharedState>, _u: AuthUser, Path(id): Path<String>) -> J {
    Ok(Json(pages::get(&st, &id)?))
}
#[derive(Deserialize)]
pub struct PageReq {
    #[serde(default)]
    pub html: String,
}
pub async fn page_set(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>, Json(r): Json<PageReq>) -> J {
    pages::set(&st, &id, &r.html)?;
    st.db.audit(&u.username, "page_edit", &id)?;
    ok()
}
#[derive(Deserialize)]
pub struct OnReq {
    pub on: bool,
}
pub async fn pages_default(State(st): State<SharedState>, u: AuthUser, Json(r): Json<OnReq>) -> J {
    pages::set_default(&st, r.on).await?;
    st.db.audit(&u.username, "page_default", if r.on { "on" } else { "off" })?;
    ok()
}

pub async fn root_get(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(rootmode::view(&st)))
}
#[derive(Deserialize)]
pub struct RootReq {
    #[serde(flatten)]
    pub mode: rootmode::RootMode,
    pub password: String,
}
pub async fn root_set(State(st): State<SharedState>, u: AuthUser, Json(r): Json<RootReq>) -> J {
    confirm(&st, &u, &r.password)?;
    let restart = rootmode::save(&st, r.mode).await?;
    st.db.audit(&u.username, "root_access", &format!("files {}, terminal {}, service {}", r.mode.files, r.mode.terminal, r.mode.service))?;
    let restarting = restart && crate::view::plugins_api::restart_self().await;
    Ok(Json(json!({ "ok": true, "restart_needed": restart, "restarting": restarting })))
}

/// Ask for the password again, counted like a sign-in.
pub fn confirm(st: &SharedState, u: &AuthUser, password: &str) -> Res<()> {
    let (_, hash) = accounts::find(&st.db, &u.username)?;
    let key = format!("confirm:{}", u.id);
    let guard = &st.sessions.guard;
    let policy = guard.policy(&st.db);
    if let Err(m) = guard.begin(&policy, &key, "") {
        return Err(AppError::new(StatusCode::TOO_MANY_REQUESTS, format!("Too many wrong passwords. Try again in {m} min.")));
    }
    if !auth::verify_password(password, &hash) {
        guard.fail(&policy, &key, "");
        return Err(refuse("the password is incorrect"));
    }
    guard.clear(&key);
    Ok(())
}

// ---------------- passkeys (every account) ----------------

pub async fn passkeys_list(State(st): State<SharedState>, u: AuthUser, h: HeaderMap) -> J {
    Ok(Json(json!({ "passkeys": st.db.passkeys(u.id)?, "rp_id": passkey::rp_id(&h) })))
}
pub async fn passkey_start(State(st): State<SharedState>, u: AuthUser, h: HeaderMap, Json(r): Json<PasswordReq>) -> J {
    confirm(&st, &u, &r.password)?;
    Ok(Json(passkey::start_register(&st, &h, u.id, &u.username)?))
}
#[derive(Deserialize)]
pub struct PasskeyReq {
    #[serde(default)]
    pub name: String,
    #[serde(flatten)]
    pub reply: passkey::Reply,
}
pub async fn passkey_add(State(st): State<SharedState>, u: AuthUser, h: HeaderMap, Json(r): Json<PasskeyReq>) -> J {
    passkey::finish_register(&st, &h, u.id, &r.name, &r.reply)?;
    st.db.audit(&u.username, "passkey_add", r.name.trim())?;
    ok()
}
pub async fn passkey_delete(State(st): State<SharedState>, u: AuthUser, Path(id): Path<i64>) -> J {
    if !st.db.delete_passkey(u.id, id)? {
        return Err(AppError::new(StatusCode::NOT_FOUND, "passkey not found"));
    }
    st.db.audit(&u.username, "passkey_delete", "")?;
    ok()
}

// ---------------- sub accounts: /api/my ----------------

fn me_sub() -> Res<Arc<Account>> {
    access::sub().ok_or_else(|| refuse("only for sub accounts"))
}

pub async fn my_health(State(st): State<SharedState>, _u: AuthUser) -> J {
    let a = me_sub()?;
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "hostname": if a.profile.domain.is_empty() { sysinfo::System::host_name().unwrap_or_default() } else { a.profile.domain.clone() },
        "timezone": crate::model::prefs::effective_timezone(&st),
        "server_timezone": crate::model::prefs::server_timezone(),
        "docker": a.can("docker.view"),
        "hosting": st.cfg.hosting.is_some(),
        "nginx": { "running": true },
        "caddy": { "running": false, "installed": false },
        "account": { "perms": a.profile.perms, "limits": a.profile.limits, "usage": usage(&st, a.id)?, "private": a.private, "must_change": a.profile.must_change },
        "public_ip": st.cfg.public_ip,
    })))
}

#[derive(Deserialize)]
pub struct MySite {
    #[serde(default)]
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub php_version: String,
    #[serde(default)]
    pub proxy_target: String,
    #[serde(default)]
    pub redirect_url: String,
    #[serde(default)]
    pub aliases: Vec<String>,
}

fn my_domain(d: &str) -> Res<String> {
    let d = d.trim().to_lowercase();
    if !hosting::valid_domain(&d) || !d.contains('.') || d.contains('*') || d.parse::<std::net::IpAddr>().is_ok() {
        return Err(AppError::bad(format!("{d} is not a full domain name")));
    }
    Ok(d)
}

/// A sub account may only publish its own containers, not whatever else
/// listens on this server.
async fn my_target(st: &SharedState, t: &str) -> Res<String> {
    let bad = || AppError::bad("choose a port one of your containers publishes, for example 127.0.0.1:3000");
    let port: u16 = t.trim().trim_start_matches("http://").trim_end_matches('/').rsplit_once(':').filter(|(h, _)| matches!(*h, "127.0.0.1" | "localhost")).and_then(|(_, p)| p.parse().ok()).ok_or_else(bad)?;
    let open = docker::list_containers(st).await.unwrap_or_default().iter().flat_map(|c| c.ports.clone()).any(|p| p.split("->").next().filter(|_| p.contains("->")).and_then(|b| b.rsplit(':').next()) == Some(port.to_string().as_str()));
    if open { Ok(format!("http://127.0.0.1:{port}")) } else { Err(bad()) }
}

pub async fn my_site_create(State(st): State<SharedState>, u: AuthUser, Json(r): Json<MySite>) -> J {
    let a = me_sub()?;
    let h = st.cfg.hosting.as_ref().ok_or_else(|| AppError::bad("websites are not available"))?;
    let name = my_domain(&r.name)?;
    let root = std::path::Path::new(&h.sites_root).join(&name);
    if root.symlink_metadata().is_ok() {
        return Err(AppError::bad("a folder for this domain already exists on the server; ask your administrator"));
    }
    let site = Site {
        name: name.clone(),
        root: root.to_string_lossy().to_string(),
        proxy_target: if r.kind == "proxy" { my_target(&st, &r.proxy_target).await? } else { String::new() },
        kind: r.kind,
        php_version: r.php_version,
        redirect_url: r.redirect_url.trim().to_string(),
        ssl: false,
        ssl_mode: "none".into(),
        aliases: r.aliases.iter().map(|d| my_domain(d)).collect::<Res<_>>()?,
        extra: String::new(),
        managed: true,
        created_at: String::new(),
        state: "active".into(),
        maintenance_message: String::new(),
    };
    // One at a time, so that a name is not given to two accounts.
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    if hosting::domain_in_use(&st, &name, "")? {
        return Err(AppError::bad(format!("{name} is already used on this server")));
    }
    access::claim(&st, "site", &name)?;
    hosting::drop_logs(&st, &name);
    let mut ours = false;
    let made: Res<Site> = async {
        let s = hosting::create_site(&st, site, true).await?;
        ours = true;
        isolate::hand_over(&st, &s, Some(a.id)).await?;
        isolate::sync_php(&st).await?;
        hosting::nginx_reload(&st).await?;
        Ok(s)
    }
    .await;
    match made {
        Ok(s) => {
            st.db.audit(&u.username, "site_create", &name)?;
            Ok(Json(json!({ "site": s, "status": hosting::site_status(&st, &s) })))
        }
        Err(e) => {
            if !ours && hosting::all_sites(&st)?.iter().any(|s| s.name == name) {
                // An administrator took the name at the same moment: it is theirs.
                st.db.set_owner("site", &name, None)?;
                return Err(e);
            }
            // Nothing existed under this name before, so nothing is lost.
            if hosting::delete_site(&st, &name, true).await.is_err() {
                let _ = tokio::fs::remove_dir_all(&root).await;
                st.db.set_owner("site", &name, None)?;
            }
            Err(e)
        }
    }
}

pub async fn my_site_update(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>, Json(r): Json<MySite>) -> J {
    let a = me_sub()?;
    let mut s = hosting::get_site(&st, &name)?;
    if r.kind == "proxy" {
        s.proxy_target = my_target(&st, &r.proxy_target).await?;
    }
    s.kind = r.kind;
    s.php_version = r.php_version;
    s.redirect_url = r.redirect_url.trim().to_string();
    let s = hosting::update_site(&st, &name, s).await?;
    isolate::hand_over(&st, &s, Some(a.id)).await?;
    hosting::nginx_reload(&st).await?;
    st.db.audit(&u.username, "site_update", &name)?;
    Ok(Json(json!({ "site": s, "status": hosting::site_status(&st, &s) })))
}

#[derive(Deserialize)]
pub struct StateReq {
    pub state: String,
    #[serde(default)]
    pub message: String,
}

pub async fn my_site_state(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>, Json(r): Json<StateReq>) -> J {
    if !matches!(r.state.as_str(), "active" | "maintenance") {
        return Err(AppError::bad("invalid site state"));
    }
    if hosting::get_site(&st, &name)?.state == "suspended" {
        return Err(refuse("this website was suspended by an administrator"));
    }
    let s = hosting::set_state(&st, &name, &r.state, &r.message).await?;
    st.db.audit(&u.username, "site_state", &format!("{name} -> {}", r.state))?;
    Ok(Json(json!({ "site": s })))
}

#[derive(Deserialize)]
pub struct AliasReq {
    #[serde(default)]
    pub aliases: Vec<String>,
}

pub async fn my_site_aliases(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>, Json(r): Json<AliasReq>) -> J {
    let list = r.aliases.iter().map(|d| my_domain(d)).collect::<Res<Vec<_>>>()?;
    let s = hosting::set_aliases(&st, &name, list).await?;
    st.db.audit(&u.username, "site_aliases", &name)?;
    Ok(Json(json!({ "site": s })))
}

/// Files always go with the site: they belong to the account's Linux user.
pub async fn my_site_delete(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>) -> J {
    let r = hosting::delete_site(&st, &name, true).await?;
    let _ = hosting::nginx_reload(&st).await;
    st.db.audit(&u.username, "site_delete", &name)?;
    Ok(Json(r))
}

pub async fn my_db_create(State(st): State<SharedState>, u: AuthUser, Path(engine): Path<String>, Json(r): Json<databases::CreateDbReq>) -> J {
    let v = databases::create_new(&st, &engine, r).await?;
    st.db.audit(&u.username, "db_create", &format!("{engine}:{}", v["name"].as_str().unwrap_or("")))?;
    Ok(Json(v))
}

pub async fn my_docker_action(State(st): State<SharedState>, u: AuthUser, Path((id, action)): Path<(String, String)>) -> J {
    if !matches!(action.as_str(), "start" | "stop" | "restart") {
        return Err(refuse("your account does not allow this"));
    }
    docker::container_action(&st, &id, &action).await?;
    st.db.audit(&u.username, "docker_action", &format!("{action} {id}"))?;
    ok()
}

#[derive(Deserialize)]
pub struct ActionReq {
    pub action: String,
}

pub async fn my_app_action(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>, Json(r): Json<ActionReq>) -> J {
    let args: &[&str] = match r.action.as_str() {
        "start" => &["up", "-d"],
        "stop" => &["stop"],
        "restart" => &["restart"],
        _ => return Err(refuse("your account does not allow this")),
    };
    docker::compose(&st, &name, args).await?;
    st.db.audit(&u.username, "app_action", &format!("{name}:{}", r.action))?;
    ok()
}

/// Hand something back to the administrators.
pub async fn my_release(State(st): State<SharedState>, u: AuthUser, Json(i): Json<Item>) -> J {
    if !access::KINDS.contains(&i.kind.as_str()) {
        return Err(AppError::bad("this cannot be handed over"));
    }
    let paused = members::hand_back(&st, &i.kind, &i.name).await?;
    st.db.audit(&u.username, "transfer", &format!("{} {} -> administrators", i.kind, i.name))?;
    Ok(Json(json!({ "ok": true, "paused": paused })))
}

pub async fn my_prefs(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(json!({ "timezone": crate::model::prefs::effective_timezone(&st), "server_timezone": crate::model::prefs::server_timezone() })))
}
