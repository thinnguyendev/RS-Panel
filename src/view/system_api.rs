//! HTTP handlers for host administration: updates, processes, logs, jobs,
//! backup plans, SSH keys and Docker resources.

use axum::extract::{ConnectInfo, Multipart, Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::config::State as SharedState;
use crate::model::err::{AppError, Res};
use crate::model::{backup, cron, databases, docker, gdrive, host, jobs, logs, schedule, security, sshkeys};
use crate::view::http::{client_ip, AuthUser};

type J = Res<Json<Value>>;

fn ok() -> J {
    Ok(Json(json!({ "ok": true })))
}

// ---------------- jobs ----------------

pub async fn jobs_list(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(json!({ "jobs": jobs::list(&st, 30).await? })))
}

pub async fn job_get(State(st): State<SharedState>, _u: AuthUser, Path(id): Path<String>) -> J {
    let (job, log) = jobs::get(&st, &id).await?;
    Ok(Json(json!({ "job": job, "log": log })))
}

pub async fn job_cancel(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>) -> J {
    jobs::cancel(&st, &id).await?;
    st.db.audit(&u.username, "job_cancel", &id)?;
    ok()
}

// ---------------- host ----------------

pub async fn host_info(_u: AuthUser) -> J {
    Ok(Json(host::info().await?))
}

#[derive(Deserialize)]
pub struct HostReq {
    pub hostname: Option<String>,
    pub timezone: Option<String>,
}

pub async fn host_put(State(st): State<SharedState>, u: AuthUser, Json(r): Json<HostReq>) -> J {
    if let Some(h) = r.hostname.as_deref().map(str::trim) {
        host::set_hostname(h).await?;
        st.db.audit(&u.username, "host_name", h)?;
    }
    if let Some(tz) = r.timezone.as_deref() {
        host::set_timezone(tz).await?;
        st.db.audit(&u.username, "host_timezone", tz)?;
    }
    Ok(Json(host::info().await?))
}

#[derive(Deserialize)]
pub struct SwapReq {
    pub size_mb: u64,
}

pub async fn swap_put(State(st): State<SharedState>, u: AuthUser, Json(r): Json<SwapReq>) -> J {
    let job = host::set_swap(&st, &u.username, r.size_mb).await?;
    st.db.audit(&u.username, "host_swap", &format!("{} MB", r.size_mb))?;
    Ok(Json(json!({ "job": job })))
}

#[derive(Deserialize)]
pub struct PowerReq {
    pub action: String,
    /// The hostname, typed by the operator.
    pub confirm: String,
}

pub async fn power(State(st): State<SharedState>, u: AuthUser, Json(r): Json<PowerReq>) -> J {
    if r.confirm.trim() != sysinfo::System::host_name().unwrap_or_default() {
        return Err(AppError::bad("type the exact hostname to confirm"));
    }
    st.db.audit(&u.username, "host_power", &r.action)?;
    host::power(&r.action).await?;
    ok()
}

pub async fn updates(_u: AuthUser) -> J {
    Ok(Json(host::updates().await?))
}

pub async fn updates_refresh(State(st): State<SharedState>, u: AuthUser) -> J {
    Ok(Json(json!({ "job": host::refresh_updates(&st, &u.username).await? })))
}

#[derive(Deserialize)]
pub struct UpgradeReq {
    #[serde(default)]
    pub packages: Vec<String>,
}

pub async fn updates_install(State(st): State<SharedState>, u: AuthUser, Json(r): Json<UpgradeReq>) -> J {
    let job = host::upgrade(&st, &u.username, &r.packages).await?;
    let what = if r.packages.is_empty() { "all".into() } else { r.packages.join(", ") };
    st.db.audit(&u.username, "packages_upgrade", &what)?;
    Ok(Json(json!({ "job": job })))
}

#[derive(Deserialize)]
pub struct EnabledReq {
    pub enabled: bool,
}

pub async fn updates_auto(State(st): State<SharedState>, u: AuthUser, Json(r): Json<EnabledReq>) -> J {
    host::set_auto_upgrades(r.enabled).await?;
    st.db.audit(&u.username, "packages_auto", if r.enabled { "on" } else { "off" })?;
    ok()
}

#[derive(Deserialize)]
pub struct SignalReq {
    pub name: String,
    pub signal: String,
}

pub async fn process_signal(State(st): State<SharedState>, u: AuthUser, Path(pid): Path<i32>, Json(r): Json<SignalReq>) -> J {
    host::signal(pid, &r.name, &r.signal)?;
    st.db.audit(&u.username, "process_signal", &format!("{} {} ({pid})", r.signal, r.name))?;
    ok()
}

#[derive(Deserialize)]
pub struct DirQuery {
    pub path: String,
}

pub async fn disk_usage(State(st): State<SharedState>, _u: AuthUser, Query(q): Query<DirQuery>) -> J {
    Ok(Json(host::disk_usage(&crate::model::access::private_roots(&st)?, &q.path).await?))
}

pub async fn cleanup_get(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(host::cleanup_summary(&st).await?))
}

#[derive(Deserialize)]
pub struct CleanupReq {
    pub items: Vec<String>,
}

pub async fn cleanup_run(State(st): State<SharedState>, u: AuthUser, Json(r): Json<CleanupReq>) -> J {
    let job = host::cleanup(&st, &u.username, &r.items).await?;
    st.db.audit(&u.username, "host_cleanup", &r.items.join(", "))?;
    Ok(Json(json!({ "job": job })))
}

// ---------------- logs ----------------

pub async fn log_sources(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(json!({ "sources": logs::sources(&st).await })))
}

#[derive(Deserialize)]
pub struct LogQuery {
    pub source: String,
    #[serde(default)]
    pub q: String,
    pub lines: Option<usize>,
    pub priority: Option<u8>,
}

pub async fn logs_read(State(st): State<SharedState>, _u: AuthUser, Query(q): Query<LogQuery>) -> J {
    Ok(Json(logs::read(&st, &q.source, &q.q, q.lines.unwrap_or(300), q.priority).await?))
}

// ---------------- backup plans ----------------

pub async fn plans_list(State(st): State<SharedState>, _u: AuthUser) -> J {
    // The server's rclone remotes belong to the administrators.
    let rclone = if crate::model::access::sub().is_some() { json!({ "installed": false, "remotes": [] }) } else { json!(schedule::remotes().await) };
    Ok(Json(json!({ "plans": schedule::list(&st), "rclone": rclone, "timezone": crate::model::prefs::server_timezone() })))
}

pub async fn plan_save(State(st): State<SharedState>, u: AuthUser, Json(p): Json<schedule::Plan>) -> J {
    let p = schedule::save(&st, p).await?;
    st.db.audit(&u.username, "backup_plan", format!("{} {} {}", p.frequency, p.kind, p.target).trim())?;
    Ok(Json(json!({ "plan": p })))
}

pub async fn plan_delete(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>) -> J {
    schedule::remove(&st, &id).await?;
    st.db.audit(&u.username, "backup_plan_delete", &id)?;
    ok()
}

pub async fn plan_run(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>) -> J {
    let plan = schedule::find(&st, &id)?;
    if plan.last_status == "running" {
        return Err(AppError::bad("this backup is already running"));
    }
    st.db.audit(&u.username, "backup_run", format!("{} {}", plan.kind, plan.target).trim())?;
    tokio::spawn(async move {
        let _ = schedule::run_plan(&st, &id).await;
    });
    ok()
}

pub async fn site_backup(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>) -> J {
    let r = schedule::backup_site(&st, &name).await?;
    st.db.audit(&u.username, "backup_run", &format!("site {name}"))?;
    Ok(Json(r))
}

#[derive(Deserialize)]
pub struct RestoreReq {
    pub file: String,
}

pub async fn site_restore(State(st): State<SharedState>, u: AuthUser, Path(name): Path<String>, Json(r): Json<RestoreReq>) -> J {
    let job = backup::restore_site(&st, &u.username, &r.file, &name).await?;
    st.db.audit(&u.username, "site_restore", &format!("{name} from {}", r.file))?;
    Ok(Json(json!({ "job": job })))
}

/// Upload one SQL dump, streamed to disk.
pub async fn backup_upload(State(st): State<SharedState>, u: AuthUser, mut form: Multipart) -> J {
    use tokio::io::AsyncWriteExt;
    let bad = |e: axum::extract::multipart::MultipartError| AppError::bad(e.body_text());
    let mut field = form.next_field().await.map_err(bad)?.ok_or_else(|| AppError::bad("no file in the request"))?;
    let raw = field.file_name().unwrap_or("").to_string();
    let stem: String = raw
        .strip_suffix(".sql")
        .ok_or_else(|| AppError::bad("only .sql files can be uploaded"))?
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
        .take(80)
        .collect();
    // Unique, or two accounts could get the same name within one second.
    let name = format!("upload-{stem}-{}-{:08x}.sql", chrono::Utc::now().format("%Y%m%d-%H%M%S"), rand::random::<u32>());
    crate::model::access::claim(&st, "backup", &name)?;
    let path = backup::resolve(&st, &name)?;
    let dir = st.cfg.data_path("backups");
    tokio::fs::create_dir_all(&dir).await?;
    let tmp = dir.join(format!(".{name}.tmp"));
    let mut out = tokio::fs::File::create(&tmp).await?;
    let result: Res<()> = async {
        while let Some(chunk) = field.chunk().await.map_err(bad)? {
            out.write_all(&chunk).await?;
        }
        out.flush().await?;
        Ok(())
    }
    .await;
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&tmp).await;
        st.db.set_owner("backup", &name, None)?;
        return Err(e);
    }
    tokio::fs::rename(&tmp, &path).await?;
    st.db.audit(&u.username, "backup_upload", &name)?;
    Ok(Json(json!({ "name": name })))
}

// ---------------- databases ----------------

pub async fn db_tables(State(st): State<SharedState>, _u: AuthUser, Path((engine, name)): Path<(String, String)>) -> J {
    Ok(Json(json!({ "tables": databases::tables(&st, &engine, &name).await? })))
}

pub async fn db_restore(State(st): State<SharedState>, u: AuthUser, Path((engine, name)): Path<(String, String)>, Json(r): Json<RestoreReq>) -> J {
    let job = databases::restore(&st, &u.username, &engine, &name, &r.file).await?;
    st.db.audit(&u.username, "db_restore", &format!("{engine}:{name} from {}", r.file))?;
    Ok(Json(json!({ "job": job })))
}

#[derive(Deserialize)]
pub struct DbUserReq {
    pub user: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub password: String,
}

pub async fn db_user_password(State(st): State<SharedState>, u: AuthUser, Path(engine): Path<String>, Json(r): Json<DbUserReq>) -> J {
    databases::set_user_password(&st, &engine, &r.user, &r.host, &r.password).await?;
    st.db.audit(&u.username, "db_user_password", &format!("{engine}:{}", r.user))?;
    ok()
}

pub async fn db_user_delete(State(st): State<SharedState>, u: AuthUser, Path(engine): Path<String>, Json(r): Json<DbUserReq>) -> J {
    databases::drop_user(&st, &engine, &r.user, &r.host).await?;
    st.db.audit(&u.username, "db_user_delete", &format!("{engine}:{}", r.user))?;
    ok()
}

// ---------------- cron ----------------

#[derive(Deserialize)]
pub struct CronUpdateReq {
    pub line: String,
    #[serde(flatten)]
    pub job: cron::CronReq,
}

pub async fn cron_update(State(st): State<SharedState>, u: AuthUser, Json(r): Json<CronUpdateReq>) -> J {
    cron::update(&r.line, r.job).await?;
    st.db.audit(&u.username, "cron_update", "crontab")?;
    ok()
}

#[derive(Deserialize)]
pub struct CronLineReq {
    pub line: String,
    #[serde(default)]
    pub enabled: bool,
}

pub async fn cron_toggle(State(st): State<SharedState>, u: AuthUser, Json(r): Json<CronLineReq>) -> J {
    cron::set_enabled(&r.line, r.enabled).await?;
    st.db.audit(&u.username, "cron_toggle", if r.enabled { "on" } else { "off" })?;
    ok()
}

pub async fn cron_run(State(st): State<SharedState>, u: AuthUser, Json(r): Json<CronLineReq>) -> J {
    let job = cron::run_now(&st, &u.username, &r.line).await?;
    st.db.audit(&u.username, "cron_run", &job.title)?;
    Ok(Json(json!({ "job": job })))
}

// ---------------- docker ----------------

pub async fn docker_resources(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(docker::resources(&st).await?))
}

pub async fn docker_resource_delete(State(st): State<SharedState>, u: AuthUser, Path((kind, name)): Path<(String, String)>) -> J {
    docker::remove_resource(&st, &kind, &name).await?;
    st.db.audit(&u.username, "docker_remove", &format!("{kind} {name}"))?;
    ok()
}

pub async fn docker_prune(State(st): State<SharedState>, u: AuthUser, Path(kind): Path<String>) -> J {
    let reclaimed = docker::prune(&st, &kind).await?;
    st.db.audit(&u.username, "docker_prune", &kind)?;
    Ok(Json(json!({ "reclaimed": reclaimed })))
}

#[derive(Deserialize)]
pub struct PullReq {
    pub image: String,
}

pub async fn docker_pull(State(st): State<SharedState>, u: AuthUser, Json(r): Json<PullReq>) -> J {
    let job = docker::pull(&st, &u.username, &r.image).await?;
    st.db.audit(&u.username, "docker_pull", &r.image)?;
    Ok(Json(json!({ "job": job })))
}

// ---------------- security ----------------

pub async fn ssh_keys(_u: AuthUser) -> J {
    Ok(Json(sshkeys::list().await?))
}

#[derive(Deserialize)]
pub struct SshKeyReq {
    pub user: String,
    pub key: String,
}

pub async fn ssh_key_add(State(st): State<SharedState>, u: AuthUser, Json(r): Json<SshKeyReq>) -> J {
    sshkeys::add(&r.user, &r.key).await?;
    st.db.audit(&u.username, "ssh_key_add", &r.user)?;
    ok()
}

pub async fn ssh_key_delete(State(st): State<SharedState>, u: AuthUser, Json(r): Json<SshKeyReq>) -> J {
    sshkeys::remove(&r.user, &r.key).await?;
    st.db.audit(&u.username, "ssh_key_delete", &r.user)?;
    ok()
}

#[derive(Deserialize)]
pub struct BanReq {
    pub ip: String,
    pub ban: bool,
}

pub async fn fail2ban_set(
    State(st): State<SharedState>,
    u: AuthUser,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    headers: HeaderMap,
    Path(jail): Path<String>,
    Json(r): Json<BanReq>,
) -> J {
    if r.ban && r.ip.trim() == client_ip(&headers, Some(addr.ip()), st.cfg.trust_proxy) {
        return Err(AppError::bad("that is your own address; banning it would lock you out"));
    }
    security::fail2ban_set(&jail, &r.ip, r.ban).await?;
    st.db.audit(&u.username, if r.ban { "ip_ban" } else { "ip_unban" }, &format!("{jail}: {}", r.ip))?;
    ok()
}

// ---------------- traffic ----------------

pub async fn site_traffic(State(st): State<SharedState>, _u: AuthUser, Path(name): Path<String>, Query(q): Query<crate::model::analytics::Range>) -> J {
    Ok(Json(crate::model::analytics::report(&st, &name, &q).await?))
}

// ---------------- Google Drive ----------------

/// Administrators share one connection; every sub account has its own.
fn drive_owner() -> i64 {
    crate::model::access::sub().map_or(0, |a| a.id)
}

pub async fn drive_get(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(gdrive::view(&st, drive_owner())))
}

#[derive(Deserialize)]
pub struct DriveReq {
    pub client_id: String,
    #[serde(default)]
    pub client_secret: String,
}

pub async fn drive_connect(State(st): State<SharedState>, _u: AuthUser, Json(r): Json<DriveReq>) -> J {
    Ok(Json(gdrive::connect(&st, drive_owner(), &r.client_id, &r.client_secret).await?))
}

pub async fn drive_poll(State(st): State<SharedState>, u: AuthUser) -> J {
    let r = gdrive::poll(&st, drive_owner()).await?;
    if r["connected"] == true {
        st.db.audit(&u.username, "drive_connect", r["email"].as_str().unwrap_or(""))?;
    }
    Ok(Json(r))
}

pub async fn drive_test(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(gdrive::test(&st, drive_owner()).await?))
}

pub async fn drive_disconnect(State(st): State<SharedState>, u: AuthUser) -> J {
    gdrive::disconnect(&st, drive_owner()).await?;
    st.db.audit(&u.username, "drive_disconnect", "")?;
    ok()
}

// ---------------- known vulnerabilities ----------------

pub async fn cve_get(State(st): State<SharedState>, _u: AuthUser) -> Json<Value> {
    Json(crate::model::cve::view(&st))
}
pub async fn cve_put(State(st): State<SharedState>, u: AuthUser, Json(r): Json<crate::model::cve::Settings>) -> Res<Json<Value>> {
    crate::model::cve::save_settings(&st, &r)?;
    st.db.audit(&u.username, "vulnerability_check", &format!("{}, {} ignored", if r.enabled { "on" } else { "off" }, r.ignored.len()))?;
    Ok(Json(crate::model::cve::view(&st)))
}
pub async fn cve_scan(State(st): State<SharedState>, _u: AuthUser) -> Json<Value> {
    Json(json!({ "started": crate::model::cve::scan(&st) }))
}
