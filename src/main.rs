mod model;
mod presenter;
mod view;

use std::net::SocketAddr;
use std::time::Duration;

use axum::extract::DefaultBodyLimit;
use axum::http::{header, HeaderValue, Request};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use tower_http::services::{ServeDir, ServeFile};

use crate::model::config::{AppState, Config};
use crate::model::err::Res;
use axum::extract::State;
use axum::response::IntoResponse;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // `rspanel <command>` runs the CLI; no arguments starts the server.
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if !argv.is_empty() {
        return view::cli::run(&argv).await;
    }

    // rustls needs a process-wide crypto provider because we use no-provider features.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let cfg = Config::load()?;
    println!(
        "rspanel {} starting: bind={} data_dir={} web_dir={} caddy={}",
        env!("CARGO_PKG_VERSION"),
        cfg.bind,
        cfg.data_dir,
        cfg.web_dir,
        cfg.caddyfile
    );
    let state = AppState::new(cfg).await?;

    // Background tasks.
    {
        let s = state.clone();
        tokio::spawn(async move { model::sysmon::run(s).await });
    }
    {
        let s = state.clone();
        tokio::spawn(async move { model::monitor::run(s).await });
    }
    {
        let s = state.clone();
        tokio::spawn(async move { model::alerts::run(s).await });
    }

    {
        let s = state.clone();
        tokio::spawn(async move { model::schedule::run(s).await });
    }

    let app = router(state.clone());

    if let Some(tls) = &state.cfg.tls {
        let addr: SocketAddr = state.cfg.bind.parse()?;
        let tls_config = axum_server::tls_rustls::RustlsConfig::from_pem_file(&tls.cert, &tls.key).await?;
        println!("serving HTTPS on {addr}");
        axum_server::bind_rustls(addr, tls_config)
            .serve(app.into_make_service_with_connect_info::<SocketAddr>())
            .await?;
    } else {
        let listener = tokio::net::TcpListener::bind(&state.cfg.bind).await?;
        let addr = listener.local_addr()?;
        println!("serving HTTP on {addr}");
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    }
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

fn router(state: crate::model::config::State) -> Router {
    // Public auth endpoints: rate limit / brute force handled in the handler.
    let public = Router::new()
        .route("/auth/status", get(view::api::auth_status))
        .route("/auth/bootstrap", post(view::api::bootstrap))
        .route("/auth/login", post(view::api::login))
        .route("/auth/logout", post(view::api::logout))
        .with_state(state.clone());
    let api = Router::new()
        // auth (protected)
        .route("/auth/me", get(view::api::me))
        .route("/auth/password", post(view::api::change_password))
        .route("/auth/totp/setup", post(view::api::totp_setup))
        .route("/auth/totp/enable", post(view::api::totp_enable))
        .route("/auth/totp/disable", post(view::api::totp_disable))
        // system
        .route("/health", get(view::api::health))
        .route("/system", get(view::api::system_info))
        .route("/metrics", get(view::api::metrics))
        .route("/processes", get(view::api::processes))
        // docker
        .route("/docker/status", get(view::api::docker_status))
        .route("/docker/containers", get(view::api::docker_containers))
        .route("/docker/containers/{id}/action/{action}", post(view::api::docker_action))
        .route("/docker/containers/{id}/logs", get(view::api::docker_logs))
        .route("/docker/containers/{id}/stats", get(view::api::docker_stats))
        // apps
        .route("/apps", get(view::api::list_apps).post(view::api::create_app))
        .route("/apps/{name}", axum::routing::delete(view::api::delete_app).put(view::api::update_app))
        .route("/apps/{name}/action", post(view::api::app_action))
        .route("/apps/{name}/compose", get(view::api::get_app_compose))
        // domains
        .route("/domains", get(view::api::list_domains).post(view::api::add_domain))
        .route(
            "/domains/{id}",
            axum::routing::put(view::api::update_domain).delete(view::api::delete_domain),
        )
        .route("/domains/{id}/history", get(view::api::domain_history))
        .route("/domains/{id}/check", post(view::api::check_domain))
        // caddy
        .route("/caddy/status", get(view::api::caddy_status))
        .route("/caddy/sync", post(view::api::caddy_sync))
        // hosting: sites, SSL, services, databases, cron, firewall, FTP
        .route("/sites", get(view::hosting_api::list_sites).post(view::hosting_api::create_site))
        .route("/sites/sync", post(view::hosting_api::nginx_sync))
        .route("/sites/logs/{name}", get(view::hosting_api::site_logs))
        .route(
            "/sites/{name}",
            get(view::hosting_api::site_detail)
                .put(view::hosting_api::update_site)
                .delete(view::hosting_api::delete_site),
        )
        .route("/sites/{name}/vhost", get(view::hosting_api::site_vhost))
        .route("/sites/{name}/state", axum::routing::put(view::hosting_api::site_set_state))
        .route("/sites/{name}/aliases", axum::routing::put(view::hosting_api::site_set_aliases))
        .route("/sites/{name}/ssl/issue", post(view::hosting_api::issue_cert))
        .route("/sites/{name}/ssl/cert", post(view::hosting_api::upload_cert))
        .route("/nginx/status", get(view::hosting_api::nginx_status))
        .route("/ssl", get(view::hosting_api::ssl_overview))
        .route("/ssl/renew", post(view::hosting_api::renew_certs))
        .route("/services", get(view::hosting_api::list_services))
        .route("/services/{name}/status", get(view::hosting_api::service_status))
        .route("/services/{name}/logs", get(view::hosting_api::service_logs))
        .route("/services/{name}/action/{action}", post(view::hosting_api::service_action))
        .route("/databases", get(view::hosting_api::list_databases))
        .route("/databases/backups", get(view::hosting_api::db_backups))
        .route("/databases/mysql", post(view::hosting_api::create_mysql_db))
        .route(
            "/databases/mysql/{name}",
            axum::routing::delete(view::hosting_api::drop_mysql_db),
        )
        .route("/databases/mysql/{name}/backup", post(view::hosting_api::backup_mysql_db))
        .route("/databases/postgres", post(view::hosting_api::create_pg_db))
        .route(
            "/databases/postgres/{name}",
            axum::routing::delete(view::hosting_api::drop_pg_db),
        )
        .route("/databases/postgres/{name}/backup", post(view::hosting_api::backup_pg_db))
        .route("/cron", get(view::hosting_api::list_cron).post(view::hosting_api::create_cron))
        .route("/cron", axum::routing::delete(view::hosting_api::delete_cron).put(view::system_api::cron_update))
        .route("/firewall", get(view::hosting_api::firewall_status))
        .route("/firewall/rules", post(view::hosting_api::firewall_add_rule))
        .route(
            "/firewall/rules/{number}",
            axum::routing::delete(view::hosting_api::firewall_delete_rule),
        )
        .route("/firewall/toggle", post(view::hosting_api::firewall_toggle))
        .route("/ftp", get(view::hosting_api::list_ftp).post(view::hosting_api::create_ftp))
        .route("/ftp/{login}/password", post(view::hosting_api::ftp_password))
        .route("/ftp/{login}", axum::routing::delete(view::hosting_api::delete_ftp))
        // plugins (software components) and security overview
        .route("/plugins", get(view::plugins_api::list_plugins))
        .route("/plugins/{id}", get(view::plugins_api::plugin_detail))
        .route("/plugins/{id}/action/{action}", post(view::plugins_api::plugin_action))
        .route("/plugins/{id}/test", post(view::plugins_api::plugin_test))
        .route(
            "/plugins/{id}/config",
            get(view::plugins_api::plugin_config_get).put(view::plugins_api::plugin_config_put),
        )
        .route("/plugins/{id}/config/test", post(view::plugins_api::plugin_config_test))
        .route("/security/overview", get(view::plugins_api::security_overview))
        .route("/security/ports", get(view::plugins_api::security_ports))
        .route("/security/connections", get(view::plugins_api::security_connections))
        .route("/security/ssh", get(view::plugins_api::security_ssh))
        .route("/security/fail2ban", get(view::plugins_api::security_fail2ban))
        .route("/security/ssh-attempts", get(view::plugins_api::security_ssh_attempts))
        .route("/security/firewall-events", get(view::plugins_api::security_firewall_events))
        .route("/security/access", get(view::plugins_api::security_access))
        .route("/security/accounts", get(view::plugins_api::security_accounts))
        // mail (MTA status, queue, aliases, hostnames)
        .route("/mail", get(view::plugins_api::mail_status))
        .route("/mail/queue", get(view::plugins_api::mail_queue))
        .route("/mail/aliases", get(view::plugins_api::mail_aliases).put(view::plugins_api::mail_alias_put))
        .route("/mail/aliases/{name}", axum::routing::delete(view::plugins_api::mail_alias_delete))
        .route("/mail/hostnames", get(view::plugins_api::mail_hostnames).post(view::plugins_api::mail_hostname_add))
        .route("/mail/hostnames/{hostname}", axum::routing::delete(view::plugins_api::mail_hostname_delete))
        .route("/mail/flush", post(view::plugins_api::mail_flush))
        .route("/mail/toggle", post(view::plugins_api::mail_toggle))
        .route("/mail/reload", post(view::plugins_api::mail_reload))
        .route("/mail/test", post(view::plugins_api::mail_test))
        // dns tools
        .route("/dns/lookup", get(view::plugins_api::dns_lookup))
        .route("/dns/propagate", get(view::plugins_api::dns_propagate))
        .route("/dns/hosts", get(view::plugins_api::dns_hosts).post(view::plugins_api::dns_hosts_add))
        .route("/dns/sites", get(view::plugins_api::dns_sites))
        // cloudflare dns management
        .route(
            "/cloudflare",
            get(view::plugins_api::cloudflare_status).delete(view::plugins_api::cloudflare_token_delete),
        )
        .route("/cloudflare/token", post(view::plugins_api::cloudflare_token_set))
        .route("/cloudflare/zones", get(view::plugins_api::cloudflare_zones))
        .route(
            "/cloudflare/records",
            get(view::plugins_api::cloudflare_records).post(view::plugins_api::cloudflare_record_create),
        )
        .route(
            "/cloudflare/records/{zone}/{record}",
            axum::routing::put(view::plugins_api::cloudflare_record_update)
                .delete(view::plugins_api::cloudflare_record_delete),
        )
        .route("/cloudflare/sites", get(view::plugins_api::cloudflare_sites))
        .route("/cloudflare/site/ensure", post(view::plugins_api::cloudflare_site_ensure))
        // alerting
        .route("/alerts", get(view::plugins_api::alerts_state).put(view::plugins_api::alerts_save))
        .route("/alerts/history", get(view::plugins_api::alerts_history))
        .route("/alerts/run", post(view::plugins_api::alerts_run))
        .route("/alerts/test", post(view::plugins_api::alerts_test))
        .route("/alerts/read", post(view::plugins_api::alerts_read))
        .route("/alerts/{key}/resolve", post(view::plugins_api::alerts_resolve))
        // entrance management from the web UI
        .route("/prefs", get(view::plugins_api::prefs_get).put(view::plugins_api::prefs_set))
        .route("/timezones", get(view::plugins_api::timezones))
        .route("/entrance", get(view::plugins_api::entrance_info))
        .route("/entrance/rotate", post(view::plugins_api::entrance_rotate))
        // panel backups (snapshot of the panel DB + metadata)
        .route(
            "/backups",
            get(view::plugins_api::backups_list).post(view::plugins_api::backups_create),
        )
        .route(
            "/backups/{name}",
            get(view::plugins_api::backups_download).delete(view::plugins_api::backups_delete),
        )
        .route("/backups/{name}/restore", post(view::plugins_api::backups_restore))
        // accounts
        .route(
            "/users",
            get(view::plugins_api::users_list).post(view::plugins_api::users_create),
        )
        .route(
            "/users/{username}",
            axum::routing::put(view::plugins_api::users_rename)
                .delete(view::plugins_api::users_delete),
        )
        .route(
            "/users/{username}/password",
            post(view::plugins_api::users_password),
        )
        // file archive / extract
        .route("/files/archive", post(view::plugins_api::files_archive))
        .route("/files/extract", post(view::plugins_api::files_extract))
        // files
        .route("/files/list", get(view::api::files_list))
        .route("/files/tree", get(view::api::files_tree_route))
        .route("/files/read", get(view::api::files_read))
        .route("/files/write", post(view::api::files_write))
        .route("/files/mkdir", post(view::api::files_mkdir))
        .route("/files/delete", post(view::api::files_delete))
        .route("/files/rename", post(view::api::files_rename))
        .route("/files/chmod", post(view::api::files_chmod))
        .route("/files/copy", post(view::api::files_copy))
        .route("/files/download", get(view::api::files_download))
        .route("/files/upload", post(view::api::files_upload))
        // jobs, host administration, logs
        .route("/jobs", get(view::system_api::jobs_list))
        .route("/jobs/{id}", get(view::system_api::job_get))
        .route("/jobs/{id}/cancel", post(view::system_api::job_cancel))
        .route("/processes/{pid}/signal", post(view::system_api::process_signal))
        .route("/host", get(view::system_api::host_info).put(view::system_api::host_put))
        .route("/host/swap", axum::routing::put(view::system_api::swap_put))
        .route("/host/power", post(view::system_api::power))
        .route("/software", get(view::software_api::list))
        .route("/php-versions", get(view::software_api::php))
        .route("/software/{id}", post(view::software_api::change))
        .route("/software/{id}/versions", get(view::software_api::versions))
        .route("/software/{id}/service/{action}", post(view::software_api::service))
        .route("/software/{id}/config", get(view::software_api::config_get).put(view::software_api::config_put))
        .route("/software/{id}/settings", get(view::software_api::settings_get).put(view::software_api::settings_put))
        .route("/node", get(view::software_api::node_list).post(view::software_api::node_change))
        .route("/wordpress", get(view::software_api::wp_list).post(view::software_api::wp_create))
        .route("/wordpress/{site}/version", post(view::software_api::wp_version))
        .route("/wordpress/{site}/settings", get(view::software_api::wp_settings_get).put(view::software_api::wp_settings_put))
        .route("/host/updates", get(view::system_api::updates).post(view::system_api::updates_install))
        .route("/host/updates/refresh", post(view::system_api::updates_refresh))
        .route("/host/updates/auto", axum::routing::put(view::system_api::updates_auto))
        .route("/host/disk-usage", get(view::system_api::disk_usage))
        .route("/host/cleanup", get(view::system_api::cleanup_get).post(view::system_api::cleanup_run))
        .route("/logs", get(view::system_api::logs_read))
        .route("/logs/sources", get(view::system_api::log_sources))
        // backup plans and restores
        .route("/backup-plans", get(view::system_api::plans_list).put(view::system_api::plan_save))
        .route("/backup-plans/{id}", axum::routing::delete(view::system_api::plan_delete))
        .route("/backup-plans/{id}/run", post(view::system_api::plan_run))
        .route(
            "/backup-upload",
            post(view::system_api::backup_upload).layer(DefaultBodyLimit::max(4 * 1024 * 1024 * 1024)),
        )
        .route("/sites/{name}/backup", post(view::system_api::site_backup))
        .route("/sites/{name}/restore", post(view::system_api::site_restore))
        .route("/sites/{name}/traffic", get(view::system_api::site_traffic))
        .route("/db/{engine}/{name}/tables", get(view::system_api::db_tables))
        .route("/db/{engine}/{name}/restore", post(view::system_api::db_restore))
        .route(
            "/db-users/{engine}",
            axum::routing::put(view::system_api::db_user_password).delete(view::system_api::db_user_delete),
        )
        .route("/cron/toggle", post(view::system_api::cron_toggle))
        .route("/cron/run", post(view::system_api::cron_run))
        .route("/docker/resources", get(view::system_api::docker_resources))
        .route("/docker/resources/{kind}/{name}", axum::routing::delete(view::system_api::docker_resource_delete))
        .route("/docker/prune/{kind}", post(view::system_api::docker_prune))
        .route("/docker/pull", post(view::system_api::docker_pull))
        .route(
            "/security/ssh-keys",
            get(view::system_api::ssh_keys).post(view::system_api::ssh_key_add).delete(view::system_api::ssh_key_delete),
        )
        .route("/security/fail2ban/{jail}", post(view::system_api::fail2ban_set))
        // audit
        .route("/audit", get(view::api::audit_list))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state(state.clone());

    let ws = Router::new()
        .route("/metrics", get(view::api::ws_metrics))
        .route("/terminal", get(view::api::ws_terminal))
        .with_state(state.clone());

    let public = public.layer(DefaultBodyLimit::max(1024 * 1024));

    let web_dir = state.cfg.web_dir.clone();
    let index = format!("{web_dir}/index.html");
    let static_service = ServeDir::new(&web_dir)
        .precompressed_gzip()
        .fallback(ServeFile::new(&index));

    let web_dir_index = state.cfg.web_dir.clone();
    let app = Router::new()
        .route(
            "/",
            get(move || {
                let path = format!("{web_dir_index}/index.html");
                async move {
                    match tokio::fs::read(&path).await {
                        Ok(body) => (
                            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                            body,
                        )
                            .into_response(),
                        Err(_) => {
                            (axum::http::StatusCode::INTERNAL_SERVER_ERROR, "index.html missing")
                                .into_response()
                        }
                    }
                }
            }),
        )
        .nest("/api", api.merge(public))
        .nest("/ws", ws)
        .fallback_service(static_service)
        .layer(middleware::from_fn_with_state(state.clone(), security_headers));

    // When an entrance path is configured, mount the whole application under
    // it. Nesting (rather than rewriting the URI in a middleware) keeps the
    // route matching correct: only "/<entrance>/..." reaches the panel, and
    // everything else falls through to Axum's plain 404.
    match state.cfg.entrance_path() {
        Some(prefix) => {
            let slash = format!("{prefix}/");
            let target = slash.clone();
            Router::new()
                .route(
                    &prefix,
                    get(move || {
                        let target = target.clone();
                        async move { axum::response::Redirect::permanent(&target) }
                    }),
                )
                .nest(&slash, app)
        }
        None => app,
    }
}

/// Adds strict security headers. The SPA is self-contained, so we do not need
/// any inline or remote script except the blob data we generate for terminal.
async fn security_headers(
    State(st): State<crate::model::config::State>,
    req: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let is_api = req.uri().path().starts_with("/api/");
    let is_hashed_asset = req.uri().path().starts_with("/assets/");
    // Reject cross-site state-changing API requests when an Origin is present.
    let method = req.method().clone();
    if is_api
        && !matches!(method, axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS)
        && !crate::view::http::origin_ok(req.headers(), st.cfg.allowed_origin.as_deref())
    {
        return (axum::http::StatusCode::FORBIDDEN, "cross-origin request rejected").into_response();
    }
    let mut res = next.run(req).await;
    let ok = res.status().is_success() || res.status() == axum::http::StatusCode::NOT_MODIFIED;
    let h = res.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(
        header::HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' ws: wss:; frame-ancestors 'none'; base-uri 'self'; form-action 'self'",
        ),
    );
    h.insert(
        header::HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=()"),
    );
    h.insert(
        header::HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static("max-age=31536000; includeSubDomains"),
    );
    // Build output under /assets is content-hashed; everything else must be
    // revalidated so a new release is picked up immediately.
    let html = h.get(header::CONTENT_TYPE).is_some_and(|v| v.as_bytes().starts_with(b"text/html"));
    let cache = match () {
        _ if is_api => "no-store",
        _ if is_hashed_asset && ok && !html => "public, max-age=31536000, immutable",
        _ => "no-cache",
    };
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    res
}

#[allow(dead_code)]
async fn _timeout_marker(_: Duration) -> Res<()> {
    Ok(())
}
