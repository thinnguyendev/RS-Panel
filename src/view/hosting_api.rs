//! HTTP handlers for the hosting features (sites, SSL, services, databases,
//! cron, firewall, FTP).

use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::view::http::AuthUser;
use crate::model::config::State as SharedState;
use crate::model::err::{AppError, Res};
use crate::model::hosting::{self, Site};
use crate::model::{cloudflare, files, firewall, shield, waf};

fn hosting_required(state: &SharedState) -> Res<()> {
    if state.cfg.hosting.is_some() {
        Ok(())
    } else {
        Err(AppError::new(
            StatusCode::NOT_IMPLEMENTED,
            "hosting integration is not configured",
        ))
    }
}

fn require_hosting(state: &SharedState) -> Res<&crate::model::config::HostingCfg> {
    state
        .cfg
        .hosting
        .as_ref()
        .ok_or_else(|| AppError::new(StatusCode::NOT_IMPLEMENTED, "hosting integration is not configured"))
}

// ---------------- sites ----------------

#[derive(Deserialize)]
pub struct SiteReq {
    pub name: String,
    #[serde(default)]
    pub root: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub proxy_target: String,
    #[serde(default)]
    pub php_version: String,
    #[serde(default)]
    pub redirect_url: String,
    #[serde(default)]
    pub ssl: bool,
    #[serde(default)]
    pub ssl_mode: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub extra: String,
    /// Create address records at Cloudflare for names that have none.
    #[serde(default)]
    pub dns: bool,
    #[serde(default)]
    pub dns_proxied: bool,
}

fn default_kind() -> String {
    "static".into()
}

impl SiteReq {
    fn into_site(self) -> Site {
        let ssl_mode = if self.ssl_mode.is_empty() {
            if self.ssl { "acme".into() } else { "none".into() }
        } else {
            self.ssl_mode
        };
        Site {
            name: self.name,
            root: self.root,
            kind: self.kind,
            proxy_target: self.proxy_target,
            php_version: self.php_version,
            redirect_url: self.redirect_url,
            ssl: self.ssl || ssl_mode != "none",
            ssl_mode,
            aliases: self.aliases,
            extra: self.extra,
            managed: true,
            created_at: String::new(),
            state: "active".into(),
            maintenance_message: String::new(),
        }
    }
}

#[derive(Deserialize)]
pub struct CreateSiteQuery {
    #[serde(default = "default_true")]
    pub create_root: bool,
}
fn default_true() -> bool {
    true
}

pub async fn list_sites(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let sites = hosting::list_sites(&state).await?;
    let owners = state.db.owners("site")?;
    let names: std::collections::HashMap<i64, String> = state.db.accounts()?.into_iter().map(|a| (a.id, a.username)).collect();
    let fs = files::Fs::for_request(&state)?;
    let items: Vec<Value> = sites
        .iter()
        .map(|s| {
            let mut v = serde_json::to_value(s).unwrap_or(json!({}));
            if let Value::Object(ref mut m) = v {
                m.insert("status".into(), hosting::site_status(&state, s));
                m.insert("root_exists".into(), json!(hosting::root_exists(s)));
                m.insert("folder".into(), json!(files::folder_of(&fs, &s.name, &s.root)));
                m.insert("owner".into(), json!(owners.get(&s.name).and_then(|o| names.get(&o.0))));
            }
            v
        })
        .collect();
    Ok(Json(json!({ "sites": items })))
}

pub async fn create_site(
    State(state): State<SharedState>,
    user: AuthUser,
    Query(q): Query<CreateSiteQuery>,
    Json(req): Json<SiteReq>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let name = req.name.trim().to_lowercase();
    let (dns, proxied) = (req.dns, req.dns_proxied);
    let site = req.into_site();
    let created = hosting::create_site(&state, Site { name: name.clone(), ..site }, q.create_root).await?;
    hosting::nginx_reload(&state).await?;
    state.db.audit(&user.username, "site_create", &name)?;
    // The website exists now; trouble with DNS is reported, not fatal.
    let dns = if dns { records_for(&state, &user.username, &created.name, &created.aliases, proxied).await? } else { vec![] };
    Ok(Json(json!({ "site": created, "status": hosting::site_status(&state, &created), "dns": dns })))
}

pub async fn records_for(state: &SharedState, user: &str, name: &str, aliases: &[String], proxied: bool) -> Res<Vec<Value>> {
    let names: Vec<String> = std::iter::once(name.to_string()).chain(aliases.iter().cloned()).filter(|n| n.parse::<std::net::IpAddr>().is_err()).collect();
    let out = cloudflare::add_missing(state, &names, proxied).await;
    let made: Vec<&str> = out.iter().filter(|r| r["result"] == "created").filter_map(|r| r["name"].as_str()).collect();
    if !made.is_empty() {
        state.db.audit(user, "cloudflare_record", &format!("created {}", made.join(", ")))?;
    }
    Ok(out)
}

pub async fn update_site(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
    Json(req): Json<SiteReq>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let updated = hosting::update_site(&state, &name, req.into_site()).await?;
    hosting::nginx_reload(&state).await?;
    state.db.audit(&user.username, "site_update", &name)?;
    Ok(Json(json!({ "site": updated, "status": hosting::site_status(&state, &updated) })))
}

#[derive(Deserialize)]
pub struct DeleteSiteQuery {
    #[serde(default)]
    pub delete_files: bool,
}

pub async fn delete_site(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
    Query(q): Query<DeleteSiteQuery>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let result = hosting::delete_site(&state, &name, q.delete_files).await?;
    let _ = hosting::nginx_reload(&state).await;
    state.db.audit(&user.username, "site_delete", &format!("{name} delete_files={}", q.delete_files))?;
    Ok(Json(result))
}

pub async fn nginx_sync(
    State(state): State<SharedState>,
    user: AuthUser,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let sites = hosting::list_sites(&state).await?;
    // Rewrite only sites that RSPanel already manages; imported/unknown
    // vhosts are left untouched to avoid breaking custom configuration.
    let mut rewritten = 0;
    for s in &sites {
        if s.managed {
            if hosting::write_vhost(&state, s).await.is_ok() {
                rewritten += 1;
            }
        }
    }
    hosting::nginx_reload(&state).await?;
    state.db.audit(&user.username, "site_sync", &format!("{rewritten} sites"))?;
    Ok(Json(json!({ "ok": true, "rewritten": rewritten, "total": sites.len() })))
}

pub async fn nginx_status(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let test = hosting::nginx_test(&state).await;
    let version = crate::model::cmd::run_ok(
        &require_hosting(&state)?.nginx_bin,
        &["-v"],
        std::time::Duration::from_secs(10),
    )
    .await
    .map(|o| format!("{}{}", o.stdout, o.stderr).trim().to_string())
    .unwrap_or_default();
    Ok(Json(json!({
        "version": version,
        "test_ok": test.is_ok(),
        "test_output": test.as_ref().map(|s| s.clone()).unwrap_or_else(|e| e.msg.clone()),
    })))
}

// ---------------- sites: logs ----------------

#[derive(Deserialize)]
pub struct LogQuery {
    #[serde(default = "default_tail")]
    pub tail: usize,
    #[serde(default)]
    pub error: bool,
}

fn default_tail() -> usize {
    200
}

pub async fn site_logs(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(name): Path<String>,
    Query(q): Query<LogQuery>,
) -> Res<Json<Value>> {
    let h = require_hosting(&state)?;
    let name = name.trim().to_lowercase();
    if !crate::model::caddy::valid_host(&name) {
        return Err(AppError::bad("invalid site name"));
    }
    let file = if q.error {
        format!("{}/{}.error.log", h.logs_dir, name)
    } else {
        format!("{}/{}.log", h.logs_dir, name)
    };
    let meta = tokio::fs::metadata(&file).await;
    let Ok(meta) = meta else {
        return Ok(Json(json!({ "lines": [], "size": 0, "file": file })));
    };
    let read_from = if meta.len() > 256 * 1024 {
        meta.len() - 256 * 1024
    } else {
        0
    };
    let content = {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let mut f = tokio::fs::File::open(&file).await?;
        f.seek(std::io::SeekFrom::Start(read_from)).await?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).await?;
        String::from_utf8_lossy(&buf).to_string()
    };
    let lines: Vec<&str> = content.lines().rev().take(q.tail.min(2000)).collect();
    let mut lines: Vec<String> = lines.into_iter().map(|s| s.to_string()).collect();
    lines.reverse();
    Ok(Json(json!({ "lines": lines, "size": meta.len(), "file": file })))
}

// ---------------- SSL ----------------

pub async fn ssl_overview(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let sites = hosting::list_sites(&state).await?;
    let acme = crate::model::ssl::acme_list(&state).await.unwrap_or_default();
    let entries: Vec<Value> = sites
        .iter()
        .map(|s| {
            let st = hosting::site_status(&state, s);
            json!({
                "name": s.name,
                "ssl": s.ssl,
                "ssl_mode": s.ssl_mode,
                "managed": s.managed,
                "status": st,
            })
        })
        .collect();
    Ok(Json(json!({ "sites": entries, "acme": acme })))
}

#[derive(Deserialize)]
pub struct SslIssueReq {
    #[serde(default)]
    pub ssl_mode: Option<String>,
    #[serde(default)]
    pub aliases: Option<Vec<String>>,
}

pub async fn issue_cert(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
    Json(req): Json<SslIssueReq>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let sites = hosting::list_sites(&state).await?;
    let Some(mut site) = sites.into_iter().find(|s| s.name.eq_ignore_ascii_case(&name)) else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "site not found"));
    };
    // Sub accounts change names on their own route, which checks each one.
    if let Some(aliases) = req.aliases.filter(|_| crate::model::access::sub().is_none()) {
        site.aliases = aliases;
    }
    if !site.ssl {
        if !site.managed {
            return Err(AppError::bad(
                "this site is imported and has no HTTPS configuration; RSPanel will not rewrite its vhost",
            ));
        }
        site.ssl = true;
        site.ssl_mode = "acme".into();
        // Write the vhost with a temporary self-signed cert so the challenge
        // location exists before the real certificate is issued.
        let h = require_hosting(&state)?;
        let cert_dir = std::path::Path::new(&h.cert_dir).join(&site.name);
        let has_cert = cert_dir.join("fullchain.pem").exists() && cert_dir.join("privkey.pem").exists();
        if !has_cert {
            tokio::fs::create_dir_all(&cert_dir).await?;
            crate::model::ssl::ensure_self_signed(&cert_dir, &site.name).await?;
        }
        // Persist the ssl flag before writing.
        let sname = site.name.clone();
        hosting::update_site(&state, &sname, site.clone()).await?;
        let _ = hosting::nginx_reload(&state).await;
    }
    let result = crate::model::ssl::issue(&state, &site).await?;
    state.db.audit(&user.username, "ssl_issue", &format!("{} ({})", site.name, site.ssl_mode))?;
    // Re-mark the site as acme-managed and save.
    if site.ssl_mode.is_empty() || site.ssl_mode == "none" {
        site.ssl_mode = "acme".into();
    }
    if site.managed {
        let sname = site.name.clone();
        let _ = hosting::update_site(&state, &sname, site.clone()).await;
    }
    Ok(Json(json!({ "ok": true, "result": result, "status": hosting::site_status(&state, &site) })))
}

pub async fn renew_certs(
    State(state): State<SharedState>,
    user: AuthUser,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let output = crate::model::ssl::renew_all(&state).await?;
    let _ = hosting::nginx_reload(&state).await;
    state.db.audit(&user.username, "ssl_renew", "acme.sh --cron")?;
    Ok(Json(json!({ "ok": true, "output": output })))
}

#[derive(Deserialize)]
pub struct CustomCertReq {
    pub fullchain: String,
    pub key: String,
}

pub async fn upload_cert(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
    Json(req): Json<CustomCertReq>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    if !req.fullchain.contains("BEGIN CERTIFICATE") || !req.key.contains("PRIVATE KEY") {
        return Err(AppError::bad("expected PEM encoded certificate and private key"));
    }
    let sites = hosting::list_sites(&state).await?;
    let Some(mut site) = sites.into_iter().find(|s| s.name.eq_ignore_ascii_case(&name)) else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "site not found"));
    };
    hosting::save_cert(&state, &site.name, &req.fullchain, &req.key).await?;
    site.ssl = true;
    site.ssl_mode = "custom".into();
    let sname = site.name.clone();
    let updated = hosting::update_site(&state, &sname, site).await?;
    hosting::nginx_reload(&state).await?;
    state.db.audit(&user.username, "ssl_upload", &name)?;
    Ok(Json(json!({ "ok": true, "site": updated, "status": hosting::site_status(&state, &updated) })))
}

// ---------------- services ----------------

pub async fn list_services(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    let services = crate::model::services::list(&state).await?;
    Ok(Json(json!({ "services": services })))
}

pub async fn service_action(
    State(state): State<SharedState>,
    user: AuthUser,
    Path((name, action)): Path<(String, String)>,
) -> Res<Json<Value>> {
    let r = crate::model::services::action(&state, &name, &action).await?;
    state.db.audit(&user.username, "service_action", &format!("{name}:{action}"))?;
    Ok(Json(r))
}

pub async fn service_status(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    Ok(Json(crate::model::services::status(&state, &name).await?))
}

pub async fn service_logs(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(name): Path<String>,
    Query(q): Query<ServiceLogQuery>,
) -> Res<Json<Value>> {
    Ok(Json(
        crate::model::services::logs(&state, &name, q.lines.unwrap_or(200)).await?,
    ))
}

#[derive(Deserialize)]
pub struct ServiceLogQuery {
    #[serde(default)]
    pub lines: Option<usize>,
}

// ---------------- databases ----------------

pub async fn list_databases(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(crate::model::databases::list(&state).await?))
}

#[derive(Deserialize)]
pub struct MysqlDbReq {
    pub name: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: String,
}

pub async fn create_mysql_db(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<MysqlDbReq>,
) -> Res<Json<Value>> {
    let r = crate::model::databases::create(&state, crate::model::databases::CreateDbReq { name: req.name, user: req.user, password: req.password }).await?;
    state.db.audit(&user.username, "db_create", &format!("mysql:{}", r["name"].as_str().unwrap_or("")))?;
    Ok(Json(r))
}

pub async fn drop_mysql_db(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    let r = crate::model::databases::drop_db(&state, &name).await?;
    state.db.audit(&user.username, "db_delete", &format!("mysql:{name}"))?;
    Ok(Json(r))
}

pub async fn backup_mysql_db(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    let r = crate::model::databases::backup(&state, &name).await?;
    state.db.audit(&user.username, "db_backup", &format!("mysql:{name}"))?;
    Ok(Json(r))
}

#[derive(Deserialize)]
pub struct PgDbReq {
    pub name: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: String,
}

pub async fn create_pg_db(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<PgDbReq>,
) -> Res<Json<Value>> {
    let r = crate::model::databases::create_pg(&state, crate::model::databases::CreateDbReq { name: req.name, user: req.user, password: req.password }).await?;
    state.db.audit(&user.username, "db_create", "postgres")?;
    Ok(Json(r))
}

pub async fn drop_pg_db(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    let r = crate::model::databases::drop_pg(&state, &name).await?;
    state.db.audit(&user.username, "db_delete", &format!("postgres:{name}"))?;
    Ok(Json(r))
}

pub async fn backup_pg_db(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    let r = crate::model::databases::backup_pg(&state, &name).await?;
    state.db.audit(&user.username, "db_backup", &format!("postgres:{name}"))?;
    Ok(Json(r))
}

pub async fn db_backups(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    let files = crate::model::databases::backups(&state).await?;
    Ok(Json(json!({ "backups": files })))
}

// ---------------- cron ----------------

pub async fn list_cron(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    let jobs = crate::model::cron::list(&state).await?;
    Ok(Json(json!({ "jobs": jobs, "presets": crate::model::cron::presets() })))
}

#[derive(Deserialize)]
pub struct CronCreateReq {
    pub schedule: String,
    pub command: String,
    #[serde(default)]
    pub comment: String,
}

pub async fn create_cron(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<CronCreateReq>,
) -> Res<Json<Value>> {
    crate::model::cron::add(&state, crate::model::cron::CronReq { schedule: req.schedule, command: req.command, comment: req.comment }).await?;
    state.db.audit(&user.username, "cron_add", "crontab")?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct CronDeleteQuery {
    pub line: String,
}

pub async fn delete_cron(
    State(state): State<SharedState>,
    user: AuthUser,
    Query(q): Query<CronDeleteQuery>,
) -> Res<Json<Value>> {
    let r = crate::model::cron::delete(&state, &q.line).await?;
    state.db.audit(&user.username, "cron_delete", &q.line.chars().take(120).collect::<String>())?;
    Ok(Json(r))
}

// ---------------- firewall ----------------

fn caller(state: &SharedState, headers: &axum::http::HeaderMap, addr: std::net::SocketAddr) -> Option<std::net::IpAddr> {
    crate::view::http::client_ip(headers, Some(addr.ip()), state.cfg.trust_proxy).parse().ok()
}

pub async fn firewall_status(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(firewall::status(&state).await?))
}

pub async fn firewall_add_rule(State(state): State<SharedState>, user: AuthUser, ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>, headers: axum::http::HeaderMap, Json(req): Json<firewall::RuleReq>) -> Res<Json<Value>> {
    let r = firewall::add_rule(&req, caller(&state, &headers, addr)).await?;
    let or = |s: &str, d: &str| if s.trim().is_empty() { d.to_string() } else { s.trim().to_string() };
    state.db.audit(&user.username, "firewall_add", &format!("{} {} port {} from {} to {}", or(&req.action, "allow"), or(&req.direction, "in"), or(&req.port, "any"), or(&req.from, "any"), or(&req.to, "any")))?;
    Ok(Json(r))
}

#[derive(Deserialize)]
pub struct FirewallBlockReq {
    pub addresses: Vec<String>,
    #[serde(default)]
    pub comment: String,
}
pub async fn firewall_block(State(state): State<SharedState>, user: AuthUser, ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>, headers: axum::http::HeaderMap, Json(req): Json<FirewallBlockReq>) -> Res<Json<Value>> {
    let r = firewall::block(&req.addresses, &req.comment, caller(&state, &headers, addr)).await?;
    state.db.audit(&user.username, "firewall_block", &req.addresses.join(", "))?;
    Ok(Json(r))
}

pub async fn firewall_delete_rule(State(state): State<SharedState>, user: AuthUser, Path(number): Path<i64>, Json(expect): Json<Value>) -> Res<Json<Value>> {
    let r = firewall::delete_rule(number, &expect).await?;
    let t = |k: &str| expect[k].as_str().unwrap_or("").to_string();
    state.db.audit(&user.username, "firewall_delete", &format!("{} {} from {}", t("action"), t("to"), t("from")))?;
    Ok(Json(r))
}

pub async fn firewall_policy(State(state): State<SharedState>, user: AuthUser, Json(req): Json<firewall::PolicyReq>) -> Res<Json<Value>> {
    let r = firewall::set_policy(&state, &req).await?;
    state.db.audit(&user.username, "firewall_policy", &format!("incoming {}, outgoing {}, log {}", req.incoming, req.outgoing, req.logging))?;
    Ok(Json(r))
}

#[derive(Deserialize)]
pub struct FirewallToggleReq {
    pub enabled: bool,
}

pub async fn firewall_toggle(State(state): State<SharedState>, user: AuthUser, Json(req): Json<FirewallToggleReq>) -> Res<Json<Value>> {
    let r = firewall::set_enabled(&state, req.enabled).await?;
    state.db.audit(&user.username, "firewall_toggle", &req.enabled.to_string())?;
    Ok(Json(r))
}

pub async fn shield_get(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(shield::view(&state).await?))
}

pub async fn shield_put(State(state): State<SharedState>, user: AuthUser, Json(req): Json<shield::Shield>) -> Res<Json<Value>> {
    let text = serde_json::to_string(&req).unwrap_or_default();
    shield::save(&state, req).await?;
    state.db.audit(&user.username, "attack_protection", &text)?;
    Ok(Json(shield::view(&state).await?))
}

pub async fn waf_get(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(waf::view(&state).await?))
}

pub async fn waf_put(State(state): State<SharedState>, user: AuthUser, Json(req): Json<waf::Waf>) -> Res<Json<Value>> {
    let text = serde_json::to_string(&req).unwrap_or_default();
    waf::save(&state, req).await?;
    state.db.audit(&user.username, "website_protection", &text)?;
    Ok(Json(waf::view(&state).await?))
}

pub async fn waf_site_get(State(state): State<SharedState>, _user: AuthUser, Path(name): Path<String>) -> Res<Json<Value>> {
    Ok(Json(waf::view_site(&state, &name).await?))
}

pub async fn waf_site_put(State(state): State<SharedState>, user: AuthUser, Path(name): Path<String>, Json(req): Json<waf::Site>) -> Res<Json<Value>> {
    crate::model::hosting::get_site(&state, &name)?;
    let text = serde_json::to_string(&req).unwrap_or_default();
    waf::save_site(&state, &name, req).await?;
    state.db.audit(&user.username, "website_protection", &format!("{name}: {text}"))?;
    Ok(Json(waf::view_site(&state, &name).await?))
}

pub async fn waf_guard(State(state): State<SharedState>, user: AuthUser, Path(name): Path<String>, Json(req): Json<waf::traffic::GuardReq>) -> Res<Json<Value>> {
    crate::model::hosting::get_site(&state, &name)?;
    waf::traffic::guard(&state, &name, &req)?;
    state.db.audit(&user.username, "waf_guard", &format!("{name}: {:?}, {} min", req.kind, req.minutes))?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn waf_ban(State(state): State<SharedState>, user: AuthUser, ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>, headers: axum::http::HeaderMap, Json(req): Json<waf::traffic::BanReq>) -> Res<Json<Value>> {
    waf::traffic::add_ban(&state, &req, caller(&state, &headers, addr))?;
    state.db.audit(&user.username, "waf_ban", &format!("{} on {}, {} min", req.address, req.site, req.minutes))?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn waf_unban(State(state): State<SharedState>, user: AuthUser, Json(req): Json<waf::traffic::BanReq>) -> Res<Json<Value>> {
    waf::traffic::remove_ban(&state, &req)?;
    state.db.audit(&user.username, "waf_unban", &format!("{} on {}", req.address, req.site))?;
    Ok(Json(json!({ "ok": true })))
}

/// The two programs the firewall pages need.
pub async fn protect_install(State(state): State<SharedState>, user: AuthUser, Path(name): Path<String>) -> Res<Json<Value>> {
    let (title, pkgs) = match name.as_str() {
        "ufw" => ("Install UFW", "ufw"),
        "fail2ban" => ("Install Fail2Ban", "fail2ban python3-systemd"),
        _ => return Err(AppError::new(StatusCode::NOT_FOUND, "unknown package")),
    };
    // Without a classic log file the stock SSH jail stops the whole service.
    let after = if name == "fail2ban" { "[ -e /var/log/auth.log ] || { printf '[sshd]\nbackend = systemd\n' > /etc/fail2ban/jail.d/rspanel-systemd.local; systemctl restart fail2ban; }\nsystemctl is-active fail2ban\n" } else { "" };
    let job = crate::model::jobs::start(&state, "software", title, &user.username, &format!("set -eu\nexport DEBIAN_FRONTEND=noninteractive\napt-get update\napt-get install -y {pkgs}\n{after}")).await?;
    state.db.audit(&user.username, "software_install", pkgs)?;
    Ok(Json(json!({ "job": job })))
}

pub async fn sites_traffic(State(state): State<SharedState>, _user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(crate::model::traffic::overview(&state).await?))
}

// ---------------- FTP ----------------

pub async fn list_ftp(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let accounts = crate::model::ftp::list(&state).await?;
    Ok(Json(json!({ "accounts": accounts })))
}

#[derive(Deserialize)]
pub struct FtpCreateReq {
    pub login: String,
    pub password: String,
    pub home: String,
}

pub async fn create_ftp(
    State(state): State<SharedState>,
    user: AuthUser,
    Json(req): Json<FtpCreateReq>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let r = crate::model::ftp::create(
        &state,
        crate::model::ftp::FtpCreateReq {
            login: req.login.trim().to_string(),
            password: req.password,
            home: req.home.trim().to_string(),
        },
    )
    .await?;
    state.db.audit(&user.username, "ftp_create", &req.login)?;
    Ok(Json(r))
}

#[derive(Deserialize)]
pub struct FtpPasswordReq {
    pub password: String,
}

pub async fn ftp_password(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(login): Path<String>,
    Json(req): Json<FtpPasswordReq>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let r = crate::model::ftp::set_password(&state, &login, crate::model::ftp::FtpPasswordReq { password: req.password }).await?;
    state.db.audit(&user.username, "ftp_password", &login)?;
    Ok(Json(r))
}

pub async fn delete_ftp(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(login): Path<String>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let r = crate::model::ftp::delete(&state, &login).await?;
    state.db.audit(&user.username, "ftp_delete", &login)?;
    Ok(Json(r))
}

// ---------------- site detail / availability ----------------

/// Everything the per-site settings page needs.
pub async fn site_detail(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let site = hosting::get_site(&state, &name)?;
    let h = require_hosting(&state)?;
    let vhost = std::path::Path::new(&h.vhost_dir).join(format!("{}.conf", site.name));
    let meta = std::fs::metadata(&vhost).ok();
    let backup_dir = state.cfg.data_path("vhost-backups");
    let backups: Vec<String> = std::fs::read_dir(&backup_dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.starts_with(&format!("{}-", site.name)))
                .collect()
        })
        .unwrap_or_default();
    Ok(Json(json!({
        "site": site,
        "status": hosting::site_status(&state, &site),
        "root_exists": hosting::root_exists(&site),
        "folder": files::folder_of(&files::Fs::for_request(&state)?, &site.name, &site.root),
        "vhost": {
            "path": vhost,
            "exists": meta.is_some(),
            "size": meta.as_ref().map(|m| m.len()),
            "modified": meta.as_ref().and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()),
        },
        "log_path": format!("{}/{}.log", h.logs_dir, site.name),
        "error_log_path": format!("{}/{}.error.log", h.logs_dir, site.name),
        "vhost_backups": backups,
        "public_ip": state.cfg.public_ip.clone(),
    })))
}

#[derive(Deserialize)]
pub struct SiteStateReq {
    pub state: String,
    #[serde(default)]
    pub message: String,
}

/// Suspend, enable maintenance mode or reactivate a site.
pub async fn site_set_state(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
    Json(req): Json<SiteStateReq>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let updated = hosting::set_state(&state, &name, &req.state, &req.message).await?;
    state.db.audit(&user.username, "site_state", &format!("{name} -> {}", req.state))?;
    Ok(Json(json!({
        "site": updated,
        "status": hosting::site_status(&state, &updated),
    })))
}

#[derive(Deserialize)]
pub struct SiteAliasesReq {
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// Edit the hostnames a site answers on (works for imported sites too).
pub async fn site_set_aliases(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(name): Path<String>,
    Json(req): Json<SiteAliasesReq>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let updated = hosting::set_aliases(&state, &name, req.aliases).await?;
    state.db.audit(&user.username, "site_aliases", &format!("{name} -> {}", updated.aliases.join(", ")))?;
    Ok(Json(json!({
        "site": updated,
        "status": hosting::site_status(&state, &updated),
    })))
}

/// Read-only Nginx vhost content for the site settings page.
pub async fn site_vhost(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(name): Path<String>,
) -> Res<Json<Value>> {
    hosting_required(&state)?;
    let site = hosting::get_site(&state, &name)?;
    let h = require_hosting(&state)?;
    let path = std::path::Path::new(&h.vhost_dir).join(format!("{}.conf", site.name));
    let content = tokio::fs::read_to_string(&path).await.map_err(|_| {
        AppError::new(StatusCode::NOT_FOUND, "the site's Nginx configuration file is missing")
    })?;
    Ok(Json(json!({ "path": path, "content": content })))
}
