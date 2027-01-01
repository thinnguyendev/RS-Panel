//! Nginx site management (the pieces aaPanel used for "Websites").
//!
//! Sites are persisted in a small JSON index; Nginx vhosts are generated from
//! it. Existing aaPanel vhosts are imported on first run and are only rewritten
//! when the site is edited through RSPanel.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::{HostingCfg, State};
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Site {
    pub name: String,
    pub root: String,
    /// "static", "php", "proxy" or "redirect"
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
    /// "acme" (Let's Encrypt), "custom", "letsencrypt_manual" or "none"
    #[serde(default)]
    pub ssl_mode: String,
    /// Domains served by this site (the site name is always included).
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Extra raw Nginx snippet included inside the server block.
    #[serde(default)]
    pub extra: String,
    /// True when this site was created/taken over by RSPanel.
    #[serde(default)]
    pub managed: bool,
    #[serde(default)]
    pub created_at: String,
    /// "active", "suspended" or "maintenance". Non-active states serve a 503
    /// state page instead of the site (with Retry-After for maintenance).
    #[serde(default = "default_state")]
    pub state: String,
    /// Optional text shown on the maintenance/suspended page.
    #[serde(default)]
    pub maintenance_message: String,
}

fn default_state() -> String {
    "active".into()
}

fn valid_state(s: &str) -> bool {
    matches!(s, "active" | "suspended" | "maintenance")
}

fn default_kind() -> String {
    "static".into()
}

fn hosting(state: &State) -> Res<&HostingCfg> {
    state
        .cfg
        .hosting
        .as_ref()
        .ok_or_else(|| AppError::new(StatusCode::NOT_IMPLEMENTED, "hosting integration is not configured"))
}

pub fn hosting_public_ip(state: &State) -> Option<IpAddr> {
    state.cfg.public_ip()
}

pub fn valid_domain(d: &str) -> bool {
    crate::model::caddy::valid_host(d) || d.parse::<IpAddr>().is_ok()
}

fn norm_domain(d: &str) -> String {
    d.trim().to_lowercase()
}

fn bool_of(v: &Option<String>) -> bool {
    matches!(v.as_deref(), Some("1") | Some("true") | Some("yes") | Some("on"))
}

/// Very small parser for the aaPanel vhost style: returns the server_name,
/// root and whether SSL/proxy/PHP directives are present.
#[derive(Debug, Default)]
struct VhostScan {
    domains: Vec<String>,
    root: String,
    ssl: bool,
    proxy: bool,
    php: String,
    aliases_comment: bool,
}

fn scan_vhost(content: &str) -> VhostScan {
    let mut s = VhostScan::default();
    for line in content.lines() {
        let t = line.trim();
        if t.starts_with('#') {
            continue;
        }
        if let Some(rest) = t.strip_prefix("server_name ") {
            for d in rest.trim_end_matches(';').split_whitespace() {
                if valid_domain(d) && d != "_" {
                    s.domains.push(d.to_string());
                }
            }
        } else if let Some(rest) = t.strip_prefix("root ") {
            if s.root.is_empty() {
                s.root = rest.trim_end_matches(';').trim_matches('"').to_string();
            }
        } else if t.starts_with("ssl_certificate ") {
            s.ssl = true;
        } else if t.starts_with("proxy_pass ") {
            s.proxy = true;
        } else if t.contains("fastcgi_pass") && t.contains("/php-cgi-") {
            if let Some(rest) = t.split("/php-cgi-").nth(1) {
                let v: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                if !v.is_empty() {
                    s.php = v;
                }
            }
        }
    }
    s
}

/// `sites.json` is read, changed and written as a whole, so only one request
/// may do that at a time.
pub(crate) static EDIT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Folders that must never become a website: publishing them would expose the
/// system, and taking them over would break it.
fn site_folder(state: &State, root: &str) -> Res<()> {
    let real = Path::new(root).canonicalize().unwrap_or_else(|_| root.into());
    let data = Path::new(&state.cfg.data_dir).canonicalize().unwrap_or_else(|_| state.cfg.data_dir.clone().into());
    for p in [Path::new(root), &real] {
        let closed = ["/etc", "/boot", "/dev", "/proc", "/sys", "/run", "/root", "/bin", "/sbin", "/lib", "/usr/bin", "/usr/sbin", "/usr/lib"].iter().any(|c| p.starts_with(c));
        if closed || p.components().count() < 3 || p.components().any(|c| c == std::path::Component::ParentDir) || p.starts_with(&data) || data.starts_with(p) {
            return Err(AppError::bad(format!("{} is a system folder and cannot be a website", p.display())));
        }
    }
    Ok(())
}

fn read_meta(state: &State) -> Res<Vec<Site>> {
    let path = state.cfg.data_path("sites.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(Vec::new());
    };
    serde_json::from_str::<Vec<Site>>(&text).map_err(|e| AppError::from(anyhow::anyhow!("sites.json: {e}")))
}

fn write_meta(state: &State, sites: &[Site]) -> Res<()> {
    let path = state.cfg.data_path("sites.json");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(sites)?)?;
    std::fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Import existing vhost files the first time the panel runs, so the pre-existing
/// websites (created by aaPanel) show up and can be managed.
pub fn sync_existing(state: &State) -> Res<Vec<Site>> {
    // Someone is changing the list right now: report, but do not save.
    let own = EDIT.try_lock().ok();
    let h = hosting(state)?;
    let mut sites = read_meta(state)?;
    let dir = Path::new(&h.vhost_dir);
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Ok(sites);
    };
    let mut changed = false;
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map(|e| e == "conf").unwrap_or(false))
        .filter(|p| {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            !name.starts_with("0.")
                && name != "zz-rspanel.conf"
                && !name.starts_with("rspanel-gate-")
                && !name.starts_with("phpmyadmin")
                && !name.starts_with("phpfpm")
                && !name.starts_with("waf2")
                && !name.starts_with("ipssl")
                && !name.starts_with("well-known")
        })
        .collect();
    files.sort();
    for file in files {
        let content = std::fs::read_to_string(&file).unwrap_or_default();
        let scan = scan_vhost(&content);
        let name = scan
            .domains
            .first()
            .cloned()
            .or_else(|| file.file_stem().and_then(|s| s.to_str()).map(|s| s.to_string()));
        let Some(name) = name else { continue };
        if sites.iter().any(|s| s.name == name) {
            continue;
        }
        if !valid_domain(&name) {
            continue;
        }
        // Skip files that are not websites (upstream-only snippets, maps, etc.):
        // they have no server_name and no document root.
        if scan.domains.is_empty() && scan.root.is_empty() {
            continue;
        }
        let aliases: Vec<String> = scan.domains.iter().filter(|d| **d != name).cloned().collect();
        let kind = if scan.proxy {
            "proxy".to_string()
        } else if !scan.php.is_empty()
            || content.contains("enable-php-")
            || content.contains("location ~ [^/]\\.php")
            || content.contains(".php(/|$)")
        {
            "php".to_string()
        } else {
            "static".to_string()
        };
        let ssl_mode = if scan.ssl { "acme".to_string() } else { "none".to_string() };
        let panel_managed = content.contains("Managed by RSPanel");
        sites.push(Site {
            name,
            root: scan.root,
            kind,
            proxy_target: String::new(),
            php_version: scan.php,
            redirect_url: String::new(),
            ssl: scan.ssl,
            ssl_mode,
            aliases,
            extra: String::new(),
            managed: panel_managed,
            created_at: crate::model::db::now(),
            state: "active".into(),
            maintenance_message: String::new(),
        });
        changed = true;
    }
    // Drop imported entries whose vhost is gone (e.g. renamed or removed by hand).
    let before = sites.len();
    sites.retain(|s| {
        if s.name == "zz-rspanel" || !valid_domain(&s.name) {
            return false;
        }
        if s.managed {
            return true;
        }
        let path = vhost_path(h, &s.name);
        if !path.exists() {
            return false;
        }
        let content = std::fs::read_to_string(&path).unwrap_or_default();
        !scan_vhost(&content).domains.is_empty()
    });
    if sites.len() != before {
        changed = true;
    }
    if changed && own.is_some() {
        write_meta(state, &sites)?;
    }
    Ok(sites)
}

/// Every site, whoever it belongs to. For checks that must not depend on who asks.
pub fn all_sites(state: &State) -> Res<Vec<Site>> {
    if state.cfg.hosting.is_none() {
        return Ok(vec![]);
    }
    sync_existing(state)
}

/// Who else already answers on a domain.
pub fn domain_in_use(state: &State, domain: &str, except: &str) -> Res<bool> {
    Ok(all_sites(state)?.iter().any(|s| s.name != except && (s.name == domain || s.aliases.iter().any(|a| a == domain)))
        || crate::model::gateway::uses_domain(state, domain)?)
}

/// "*.example.com" also answers for everything below example.com.
fn covers(pattern: &str, domain: &str) -> bool {
    pattern.strip_prefix('*').is_some_and(|rest| rest.starts_with('.') && domain.len() > rest.len() && domain.ends_with(rest))
}

/// Whether a wildcard name of somebody else's website already answers for it.
fn covered(state: &State, domain: &str, account: i64) -> Res<bool> {
    let owners = state.db.owners("site")?;
    Ok(all_sites(state)?.iter().filter(|s| owners.get(&s.name).is_none_or(|o| o.0 != account)).any(|s| std::iter::once(&s.name).chain(&s.aliases).any(|n| covers(n, domain))))
}

/// The log of errors of "a.com" is a.com.error.log, which would be the log of
/// visitors of a website called "a.com.error".
fn check_name(name: &str) -> Res<()> {
    if name.ends_with(".error") { Err(AppError::bad("names that end in .error cannot be used for a website")) } else { Ok(()) }
}

fn free_domains(state: &State, domains: &[&String], except: &str) -> Res<()> {
    if let Some(a) = crate::model::access::sub() {
        for d in domains {
            if covered(state, d, a.id)? {
                return Err(AppError::bad(format!("{d} is already used on this server")));
            }
        }
    }
    for d in domains {
        if domain_in_use(state, d, except)? || crate::model::access::sub().is_some() && crate::model::gateway::panel_name(state, d) {
            return Err(AppError::bad(format!("{d} is already used on this server")));
        }
    }
    Ok(())
}

/// Values that end up in an Nginx file must not be able to end a directive.
fn plain(value: &str) -> bool {
    !value.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, ';' | '{' | '}' | '"' | '\'' | '\\' | '#'))
}

fn find_site(state: &State, name: &str) -> Res<Option<Site>> {
    let name = norm_domain(name);
    Ok(sync_existing(state)?.into_iter().find(|s| s.name == name))
}

fn cert_dir(h: &HostingCfg, name: &str) -> PathBuf {
    Path::new(&h.cert_dir).join(name)
}

/// Where a website's Nginx configuration is.
pub fn site_file(state: &State, name: &str) -> Option<PathBuf> {
    state.cfg.hosting.as_ref().map(|h| vhost_path(h, name))
}

fn vhost_path(h: &HostingCfg, name: &str) -> PathBuf {
    Path::new(&h.vhost_dir).join(format!("{name}.conf"))
}

fn php_include(h: &HostingCfg, version: &str) -> String {
    if version.is_empty() {
        h.php_include.clone()
    } else {
        format!("enable-php-{version}.conf")
    }
}

/// Render a complete vhost for the site. Static/PHP/proxy/redirect modes.
/// "http2 on" exists since Nginx 1.25.1; distributions still ship older ones.
fn listen_tls(nginx: &str) -> &'static str {
    let v = std::process::Command::new(nginx).arg("-v").output().map(|o| String::from_utf8_lossy(&o.stderr).into_owned()).unwrap_or_default();
    if new_http2(&v) { "    listen 443 ssl;\n    listen [::]:443 ssl;\n    http2 on;\n" } else { "    listen 443 ssl http2;\n    listen [::]:443 ssl http2;\n" }
}
fn new_http2(version: &str) -> bool {
    let v = version.rsplit('/').next().unwrap_or("");
    let n: Vec<u32> = v.split(|c: char| !c.is_ascii_digit()).map_while(|p| p.parse().ok()).take(3).collect();
    // Without an answer, assume a current one.
    n.len() < 3 || n >= vec![1, 25, 1]
}

pub fn render_vhost(state: &State, site: &Site) -> Res<String> {
    let h = hosting(state)?;
    if !valid_domain(&site.name) {
        return Err(AppError::bad("invalid site name"));
    }
    if site.state == "suspended" || site.state == "maintenance" {
        return render_state_vhost(state, site);
    }
    let owner = crate::model::access::owner(state, "site", &site.name).map(|o| o.0);
    // Root answers certificate checks, so never from a folder an account controls.
    let acme = if owner.is_some() { crate::model::pages::acme_root(state).to_string_lossy().to_string() } else { site.root.clone() };
    let links = if owner.is_some() { "    disable_symlinks if_not_owner;\n" } else { "" };
    let mut locations = render_locations(site, owner);
    if site.kind != "redirect" {
        locations.push_str(&crate::model::pages::nginx(state));
    }
    let mut out = String::new();
    out.push_str("# Managed by RSPanel — edits made here are overwritten.\n\n");

    let mut domains = vec![site.name.clone()];
    for a in &site.aliases {
        if valid_domain(a) && !domains.contains(a) {
            domains.push(a.clone());
        }
    }
    let server_names = domains.join(" ");

    // HTTP -> HTTPS redirect server, with ACME challenge passthrough.
    if site.ssl && site.ssl_mode != "none" {
        out.push_str("server {\n    listen 80;\n    listen [::]:80;\n");
        out.push_str(&format!("    server_name {server_names};\n"));
        out.push_str("    location ^~ /.well-known/acme-challenge/ {\n        root ");
        out.push_str(&acme);
        out.push_str(";\n        default_type text/plain;\n        allow all;\n        try_files $uri =404;\n    }\n");
        out.push_str("    location / {\n        return 301 https://$host$request_uri;\n    }\n}\n\n");
    } else {
        out.push_str("server {\n    listen 80;\n    listen [::]:80;\n");
        out.push_str(&format!("    server_name {server_names};\n"));
        out.push_str(&format!("    root {};\n{links}", site.root));
        out.push_str(&format!("    location ^~ /.well-known/acme-challenge/ {{\n        root {acme};\n"));
        out.push_str("        default_type text/plain;\n        allow all;\n        try_files $uri =404;\n    }\n");
        out.push_str(if site.kind == "php" { "    index index.php index.html index.htm;\n\n" } else { "    index index.html index.htm index.php;\n\n" });
        out.push_str(&locations);
        out.push_str(&render_logs(h, &site.name));
        out.push_str("}\n\n");
    }

    if site.ssl && site.ssl_mode != "none" {
        let cert = cert_dir(h, &site.name);
        let cert_file = cert.join("fullchain.pem");
        let key_file = cert.join("privkey.pem");
        out.push_str("# SSL site\n");
        out.push_str("server {\n");
        out.push_str(listen_tls(&h.nginx_bin));
        out.push_str(&format!("    server_name {server_names};\n"));
        out.push_str(&format!("    root {};\n{links}", site.root));
        out.push_str(&format!("    location ^~ /.well-known/acme-challenge/ {{\n        root {acme};\n"));
        out.push_str("        default_type text/plain;\n        allow all;\n        try_files $uri =404;\n    }\n");
        out.push_str(&format!("    ssl_certificate {};\n", cert_file.display()));
        out.push_str(&format!("    ssl_certificate_key {};\n", key_file.display()));
        out.push_str("    ssl_protocols TLSv1.2 TLSv1.3;\n");
        out.push_str("    ssl_prefer_server_ciphers on;\n");
        out.push_str("    ssl_session_cache shared:SSL:10m;\n");
        out.push_str("    ssl_session_timeout 10m;\n");
        // It forbids visitors to go past a warning, which a self-signed certificate always has.
        if site.ssl_mode != "self" {
            out.push_str("    add_header Strict-Transport-Security \"max-age=31536000\" always;\n");
        }
        out.push_str(if site.kind == "php" { "    index index.php index.html index.htm;\n\n" } else { "    index index.html index.htm index.php;\n\n" });
        out.push_str(&locations);
        out.push_str(&render_logs(h, &site.name));
        out.push_str("}\n");
    }
    Ok(out)
}

/// FPM socket of a site's PHP version ("84"), or of the newest installed one.
fn php_socket(version: &str) -> String {
    let all = crate::model::software::php_versions();
    all.iter()
        .find(|v| version.is_empty() || v.0 == version)
        .map(|v| v.3.clone())
        .unwrap_or_else(|| format!("/tmp/php-cgi-{}.sock", if version.is_empty() { "84" } else { version }))
}

/// A sub account's PHP runs in its own pool.
fn site_socket(site: &Site, owner: Option<i64>) -> String {
    match (owner, crate::model::isolate::php_code(site)) {
        (Some(id), Some(code)) => crate::model::isolate::php_socket(&code, id),
        _ => php_socket(&site.php_version),
    }
}

fn render_locations(site: &Site, owner: Option<i64>) -> String {
    let mut out = String::new();
    // Block dotfiles and sensitive files in every mode.
    out.push_str("    location ~ /\\.(?!well-known) {\n        deny all;\n    }\n");
    out.push_str("    location ~* \\.(env|ini|log|sql|bak|old|swp|git|svn)$ {\n        deny all;\n    }\n\n");
    match site.kind.as_str() {
        "php" => {
            out.push_str("    # PHP-FPM\n");
            out.push_str("    location ~ [^/]\\.php(/|$) {\n        try_files $uri =404;\n");
            out.push_str(&format!("        fastcgi_pass unix:{};\n", site_socket(site, owner)));
            out.push_str("        fastcgi_index index.php;\n        include fastcgi_params;\n");
            out.push_str("        fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;\n        include pathinfo.conf;\n    }\n");
            out.push_str("    location / {\n        try_files $uri $uri/ /index.php?$query_string;\n    }\n");
        }
        "proxy" => {
            out.push_str("    location / {\n");
            let scheme = if site.proxy_target.contains("://") { "" } else { "http://" };
            out.push_str(&format!("        proxy_pass {scheme}{};\n", site.proxy_target));
            out.push_str("        proxy_http_version 1.1;\n");
            out.push_str("        proxy_set_header Host $host;\n        proxy_set_header X-Real-IP $remote_addr;\n");
            out.push_str("        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;\n        proxy_set_header X-Forwarded-Proto $scheme;\n");
            out.push_str("        proxy_set_header Upgrade $http_upgrade;\n        proxy_set_header Connection $connection_upgrade;\n");
            out.push_str("        proxy_read_timeout 120s;\n        proxy_send_timeout 120s;\n        proxy_buffering off;\n    }\n");
        }
        "redirect" => {
            out.push_str(&format!("    location / {{\n        return 301 {};\n    }}\n", site.redirect_url));
        }
        _ => {
            out.push_str("    location / {\n        try_files $uri $uri/ =404;\n    }\n");
        }
    }
    if !site.extra.trim().is_empty() {
        out.push_str("\n    # Extra configuration\n");
        out.push_str(site.extra.trim());
        out.push('\n');
    }
    out.push('\n');
    out
}

fn render_logs(h: &HostingCfg, name: &str) -> String {
    let dir = h.logs_dir.trim_end_matches('/');
    format!("    access_log {dir}/{name}.log;\n    error_log {dir}/{name}.error.log;\n")
}

fn state_dir(state: &State) -> PathBuf {
    state.cfg.data_path("site-state")
}

/// The vhost used while the site is suspended or under maintenance. It keeps
/// the original hostnames and TLS certificate but returns 503 for every path.
pub fn render_state_vhost(state: &State, site: &Site) -> Res<String> {
    let h = hosting(state)?;
    validate_state_site(site)?;
    let dir = state_dir(state);
    std::fs::create_dir_all(&dir)?;
    let page = dir.join(format!("{}.html", site.name));
    std::fs::write(&page, crate::model::pages::html(state, &site.state, &site.name, &site.maintenance_message))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&page, std::fs::Permissions::from_mode(0o644));
    }
    let mut domains = vec![site.name.clone()];
    for a in &site.aliases {
        if valid_domain(a) && !domains.contains(a) {
            domains.push(a.clone());
        }
    }
    let cert = cert_dir(h, &site.name);
    let has_cert = site.ssl
        && site.ssl_mode != "none"
        && cert.join("fullchain.pem").exists()
        && cert.join("privkey.pem").exists();
    let mut out = String::from("# Managed by RSPanel — site availability override.\n\n");
    out.push_str("server {\n");
    out.push_str("    listen 80;\n    listen [::]:80;\n");
    if has_cert {
        out.push_str(listen_tls(&h.nginx_bin));
    }
    out.push_str(&format!("    server_name {};\n", domains.join(" ")));
    if has_cert {
        out.push_str(&format!("    ssl_certificate {};\n", cert.join("fullchain.pem").display()));
        out.push_str(&format!("    ssl_certificate_key {};\n", cert.join("privkey.pem").display()));
        out.push_str("    ssl_protocols TLSv1.2 TLSv1.3;\n");
        out.push_str("    ssl_session_cache shared:SSL:10m;\n");
    }
    out.push_str(&format!("    location ^~ /.well-known/acme-challenge/ {{\n        root {};\n        default_type text/plain;\n    }}\n",
        if crate::model::access::owner(state, "site", &site.name).is_some() || site.root.is_empty() { crate::model::pages::acme_root(state).to_string_lossy().to_string() } else { site.root.clone() }));
    // The state page is served from the panel's own state directory through
    // an internal location, so the site's document root is not needed here
    // (imported vhosts may not even have one).
    out.push_str("    charset utf-8;\n");
    if site.state == "maintenance" {
        out.push_str("    add_header Retry-After 3600 always;\n");
    }
    out.push_str("    add_header Cache-Control \"no-store\" always;\n");
    out.push_str("    error_page 503 /__rspanel_state.html;\n");
    out.push_str("    location = /__rspanel_state.html {\n        internal;\n");
    out.push_str(&format!("        root {};\n", dir.display()));
    out.push_str(&format!("        try_files /{}.html =404;\n", site.name));
    out.push_str("        default_type text/html;\n    }\n");
    out.push_str("    location / {\n        return 503;\n    }\n}\n");
    Ok(out)
}

fn orig_vhost_path(h: &HostingCfg, name: &str) -> PathBuf {
    Path::new(&h.vhost_dir).join(format!("{name}.conf.rspanel-orig"))
}

/// Replace every `server_name` line with the given hostnames, keeping the
/// surrounding (imported) configuration intact.
pub fn rewrite_server_names(content: &str, name: &str, aliases: &[String]) -> Res<String> {
    let mut names = vec![name.to_string()];
    for a in aliases {
        if valid_domain(a) && !names.contains(a) {
            names.push(a.clone());
        }
    }
    let joined = names.join(" ");
    let mut found = false;
    let out: Vec<String> = content
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("server_name ") {
                found = true;
                let indent = &line[..line.len() - trimmed.len()];
                format!("{indent}server_name {joined};")
            } else {
                line.to_string()
            }
        })
        .collect();
    if !found {
        return Err(AppError::bad("no server_name directive found in the site's Nginx configuration"));
    }
    let mut out = out.join("\n");
    out.push('\n');
    Ok(out)
}

const KEEP: &str = "# rspanel-was: ";
const ADDED: &str = " # rspanel-added";

/// Point an imported vhost at an account's own PHP pool. Every changed line is
/// kept as a comment so that the file can be put back exactly.
pub fn own_imported(content: &str, socket: Option<&str>) -> String {
    let mut out = String::new();
    for line in disown_imported(content).lines() {
        let t = line.trim_start();
        let pad = &line[..line.len() - t.len()];
        let word = t.strip_prefix("include ").map(|r| r.trim_end_matches(';').trim());
        let php_include = word.is_some_and(|w| w.rsplit('/').next().is_some_and(|f| f.starts_with("enable-php") && f != "enable-php-00.conf"));
        let pass = t.starts_with("fastcgi_pass ") && t.contains("unix:");
        match socket {
            Some(sock) if php_include => out += &format!(
                "{pad}{KEEP}{t}\n{pad}location ~ [^/]\\.php(/|$) {{ try_files $uri =404; fastcgi_pass unix:{sock}; fastcgi_index index.php; include fastcgi.conf; include pathinfo.conf; }}{ADDED}\n"
            ),
            Some(sock) if pass => out += &format!("{pad}{KEEP}{t}\n{pad}fastcgi_pass unix:{sock};{ADDED}\n"),
            _ => {
                out += line;
                out.push('\n');
            }
        }
        if t.starts_with("server_name ") && t.ends_with(';') {
            out += &format!("{pad}disable_symlinks if_not_owner;{ADDED}\n");
        }
    }
    out
}

pub fn disown_imported(content: &str) -> String {
    let mut out = String::new();
    for line in content.lines().filter(|l| !l.ends_with(ADDED)) {
        let t = line.trim_start();
        match t.strip_prefix(KEEP) {
            Some(was) => out += &format!("{}{was}\n", &line[..line.len() - t.len()]),
            None => out += &format!("{line}\n"),
        }
    }
    out
}

/// Rewrite a site's Nginx file after its owner changed. The caller reloads.
pub async fn apply_owner(state: &State, site: &Site) -> Res<()> {
    if site.managed {
        write_vhost(state, site).await?;
        let root = crate::model::pages::acme_root(state).to_string_lossy().to_string();
        crate::model::ssl::set_webroot(state, &site.name, &root);
        return Ok(());
    }
    let h = hosting(state)?;
    let owner = crate::model::access::owner(state, "site", &site.name).map(|o| o.0);
    let socket = (site.kind == "php").then(|| owner).flatten().and_then(|id| Some(crate::model::isolate::php_socket(&crate::model::isolate::php_code(site)?, id)));
    let (vhost, orig) = (vhost_path(h, &site.name), orig_vhost_path(h, &site.name));
    let active = site.state == "active";
    // While a site is paused its own configuration waits in the ".orig" file.
    let file = if active { &vhost } else { &orig };
    let content = tokio::fs::read_to_string(file).await?;
    let new = if owner.is_some() { own_imported(&content, socket.as_deref()) } else { disown_imported(&content) };
    if active {
        write_content_checked(state, file, &new).await
    } else {
        tokio::fs::write(file, new).await?;
        write_vhost(state, site).await
    }
}

fn validate_state_site(site: &Site) -> Res<()> {
    if !valid_domain(&site.name) {
        return Err(AppError::bad("invalid site name"));
    }
    if !valid_state(&site.state) {
        return Err(AppError::bad("invalid site state"));
    }
    if site.maintenance_message.len() > 500 {
        return Err(AppError::bad("maintenance message is limited to 500 characters"));
    }
    if site.aliases.len() > 50 {
        return Err(AppError::bad("too many aliases"));
    }
    for a in &site.aliases {
        if !valid_domain(a) {
            return Err(AppError::bad(format!("invalid alias: {a}")));
        }
    }
    Ok(())
}

pub fn validate_site_input(site: &Site) -> Res<()> {
    validate_state_site(site)?;
    if site.root.is_empty() || !site.root.starts_with('/') {
        return Err(AppError::bad("root must be an absolute path"));
    }
    if !plain(&site.root) {
        return Err(AppError::bad("the document root contains characters that are not allowed"));
    }
    if site.aliases.len() > 50 {
        return Err(AppError::bad("too many aliases"));
    }
    for a in &site.aliases {
        if !valid_domain(a) {
            return Err(AppError::bad(format!("invalid alias: {a}")));
        }
    }
    match site.kind.as_str() {
        "php" => {
            if !site.php_version.is_empty()
                && !site.php_version.chars().all(|c| c.is_ascii_digit())
            {
                return Err(AppError::bad("invalid PHP version"));
            }
        }
        "proxy" => {
            if !crate::model::caddy::valid_upstream(&site.proxy_target) {
                return Err(AppError::bad("invalid proxy target (expected host:port)"));
            }
        }
        "redirect" => {
            if !(site.redirect_url.starts_with("http://") || site.redirect_url.starts_with("https://")) {
                return Err(AppError::bad("redirect URL must start with http:// or https://"));
            }
            if !plain(&site.redirect_url) {
                return Err(AppError::bad("the redirect URL contains characters that are not allowed"));
            }
        }
        "static" => {}
        _ => return Err(AppError::bad("unknown site kind")),
    }
    if !site.extra.is_empty() {
        // Never let extra config close the server block or inject includes.
        for line in site.extra.lines() {
            let t = line.trim();
            if t.starts_with('}') || t.contains("include ") && !t.starts_with('#') {
                return Err(AppError::bad("extra configuration may not contain include or closing braces"));
            }
        }
    }
    Ok(())
}

/// Write the vhost and validate the *full* Nginx configuration with the new
/// file in place. Nginx keeps serving its loaded configuration until a reload,
/// so a rejected file is rolled back immediately and never becomes live.
pub async fn write_vhost(state: &State, site: &Site) -> Res<()> {
    let h = hosting(state)?;
    if site.state == "suspended" || site.state == "maintenance" {
        validate_state_site(site)?;
    } else {
        validate_site_input(site)?;
    }
    let mut content = crate::model::ssl::answer(state, &render_vhost(state, site)?);
    if site.state == "active" {
        content = crate::model::waf::protect(state, &site.name, &content);
    }
    let path = vhost_path(h, &site.name);
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let previous = tokio::fs::read(&path).await.ok();
    tokio::fs::write(&path, &content).await?;
    let test = crate::model::cmd::run(&h.nginx_bin, &["-t", "-c", &h.nginx_conf], T).await?;
    if !test.success {
        match previous {
            Some(bytes) => { let _ = tokio::fs::write(&path, bytes).await; }
            None => { let _ = tokio::fs::remove_file(&path).await; }
        }
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            format!("Nginx rejected the site configuration: {}", test.error_text()),
        ));
    }
    Ok(())
}

/// Kept as an alias for callers that want the checked behaviour; writing is
/// always validated now.
pub async fn write_vhost_checked(state: &State, site: &Site) -> Res<()> {
    write_vhost(state, site).await
}

/// Create a self-signed certificate when SSL is turned on but no certificate
/// exists yet, so the Nginx configuration stays valid until Let's Encrypt is issued.
pub async fn ensure_cert_placeholder(state: &State, site: &Site) -> Res<()> {
    let h = hosting(state)?;
    let dir = cert_dir(h, &site.name);
    if dir.join("fullchain.pem").exists() && dir.join("privkey.pem").exists() {
        return Ok(());
    }
    crate::model::ssl::ensure_self_signed(&dir, &site.name).await
}

pub async fn remove_vhost(state: &State, name: &str) -> Res<()> {
    let h = hosting(state)?;
    let path = vhost_path(h, name);
    if tokio::fs::metadata(&path).await.is_ok() {
        tokio::fs::remove_file(&path).await?;
    }
    Ok(())
}

pub async fn nginx_test(state: &State) -> Res<String> {
    let h = hosting(state)?;
    let out = crate::model::cmd::run(&h.nginx_bin, &["-t", "-c", &h.nginx_conf], T).await?;
    let msg = format!("{}{}", out.stdout, out.stderr);
    if out.success {
        Ok(msg)
    } else {
        Err(AppError::new(StatusCode::BAD_REQUEST, format!("nginx -t failed: {}", out.error_text())))
    }
}

pub async fn nginx_reload(state: &State) -> Res<()> {
    let h = hosting(state)?;
    // Validate first so a bad vhost never takes the server down.
    nginx_test(state).await?;
    let out = crate::model::cmd::run(&h.nginx_bin, &["-s", "reload", "-c", &h.nginx_conf], T).await?;
    if out.success {
        Ok(())
    } else {
        Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("nginx reload failed: {}", out.error_text()),
        ))
    }
}

pub async fn list_sites(state: &State) -> Res<Vec<Site>> {
    let see = crate::model::access::scope(state, "site")?;
    let mut sites = sync_existing(state)?;
    sites.retain(|s| see(&s.name));
    Ok(sites)
}

/// An administrator's site must not serve the folder of a private account.
fn keep_private(state: &State, root: &str) -> Res<()> {
    let real = Path::new(root).canonicalize().unwrap_or_else(|_| root.into());
    if crate::model::access::private_roots(state)?.iter().any(|p| real.starts_with(p) || p.starts_with(&real)) {
        return Err(AppError::bad("this folder belongs to a private account"));
    }
    Ok(())
}

pub async fn create_site(state: &State, mut site: Site, create_root: bool) -> Res<Site> {
    let _one = EDIT.lock().await;
    let h = hosting(state)?;
    site.name = norm_domain(&site.name);
    site.root = if site.root.trim().is_empty() {
        format!("{}/{}", h.sites_root, site.name)
    } else {
        site.root.trim().trim_end_matches('/').to_string()
    };
    validate_site_input(&site)?;
    check_name(&site.name)?;
    site_folder(state, &site.root)?;
    keep_private(state, &site.root)?;
    if find_site(state, &site.name)?.is_some() {
        return Err(AppError::bad("a site with this domain already exists"));
    }
    free_domains(state, &[vec![&site.name], site.aliases.iter().collect()].concat(), &site.name)?;
    if create_root {
        let fresh = !Path::new(&site.root).exists();
        tokio::fs::create_dir_all(&site.root).await?;
        if fresh {
            // A folder that was already there keeps its content and owner.
            let page = crate::model::pages::html(state, "welcome", &site.name, "");
            tokio::fs::write(Path::new(&site.root).join("index.html"), page).await?;
            // Give web user ownership when possible so PHP/FTP can write.
            let _ = crate::model::cmd::run("chown", &["-R", "-h", "--", &format!("{}:{}", h.web_user, h.web_user), &site.root], T).await;
        }
    }
    site.created_at = crate::model::db::now();
    site.managed = true;
    site.state = "active".into();
    site.maintenance_message.clear();
    if site.ssl {
        ensure_cert_placeholder(state, &site).await?;
    }
    crate::model::waf::adopt(state, &site.name).await?;
    write_vhost_checked(state, &site).await?;
    let mut sites = read_meta(state)?;
    sites.push(site.clone());
    write_meta(state, &sites)?;
    Ok(site)
}

pub async fn update_site(state: &State, name: &str, mut updated: Site) -> Res<Site> {
    let _one = EDIT.lock().await;
    let name = norm_domain(name);
    crate::model::access::require(state, "site", &name)?;
    let mut sites = read_meta(state)?;
    let Some(existing) = sites.iter_mut().find(|s| s.name == name) else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "site not found"));
    };
    if !existing.managed {
        return Err(AppError::bad(
            "this site was imported from an existing Nginx configuration and cannot be edited here; its custom directives would be overwritten",
        ));
    }
    // The URL/name is the identity and cannot be changed here.
    updated.name = name.clone();
    if updated.root.trim().is_empty() {
        updated.root = existing.root.clone();
    }
    if updated.aliases.is_empty() {
        updated.aliases = existing.aliases.clone();
    }
    if updated.kind == "proxy" && updated.proxy_target.is_empty() {
        updated.proxy_target = existing.proxy_target.clone();
    }
    validate_site_input(&updated)?;
    if updated.root != existing.root {
        site_folder(state, &updated.root)?;
    }
    keep_private(state, &updated.root)?;
    free_domains(state, &updated.aliases.iter().filter(|a| !existing.aliases.contains(a)).collect::<Vec<_>>(), &name)?;
    updated.managed = existing.managed;
    updated.created_at = existing.created_at.clone();
    updated.state = existing.state.clone();
    updated.maintenance_message = existing.maintenance_message.clone();
    if updated.ssl {
        ensure_cert_placeholder(state, &updated).await?;
    }
    // Reflect changes for the in-memory copy and write the vhost.
    write_vhost_checked(state, &updated).await?;
    let php = existing.kind != updated.kind || existing.php_version != updated.php_version || existing.root != updated.root;
    *existing = updated.clone();
    write_meta(state, &sites)?;
    if php && crate::model::access::owner(state, "site", &name).is_some() {
        crate::model::isolate::sync_php(state).await?;
    }
    Ok(updated)
}

/// Whether a file name is a log of this website, or an older part of one.
fn is_log_of(file: &str, name: &str) -> bool {
    let rest = file.strip_prefix(name).and_then(|r| r.strip_prefix(".error").filter(|r| r.starts_with(".log")).unwrap_or(r).strip_prefix(".log"));
    rest.is_some_and(|r| r.is_empty() || r.starts_with(['.', '-']) && r.strip_suffix(".gz").unwrap_or(r).chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-')))
}

/// Remove what visitors did on a website, before its name can go to somebody else.
pub fn drop_logs(state: &State, name: &str) {
    let Some(h) = state.cfg.hosting.as_ref() else { return };
    for e in std::fs::read_dir(&h.logs_dir).into_iter().flatten().flatten() {
        if is_log_of(&e.file_name().to_string_lossy(), name) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub async fn delete_site(state: &State, name: &str, delete_files: bool) -> Res<Value> {
    let _one = EDIT.lock().await;
    let name = norm_domain(name);
    crate::model::access::require(state, "site", &name)?;
    let h = hosting(state)?;
    let mut sites = read_meta(state)?;
    let Some(pos) = sites.iter().position(|s| s.name == name) else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "site not found"));
    };
    let site = sites.remove(pos);
    // Keep a copy of the vhost (and the pre-suspension original, if any) so an
    // accidental removal can be undone from the data directory.
    let backups = state.cfg.data_path("vhost-backups");
    std::fs::create_dir_all(&backups).ok();
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let vpath = vhost_path(h, &name);
    if vpath.exists() {
        let _ = std::fs::copy(&vpath, backups.join(format!("{name}-{stamp}.conf")));
    }
    let orig = orig_vhost_path(h, &name);
    if orig.exists() {
        let _ = std::fs::copy(&orig, backups.join(format!("{name}-{stamp}.conf.orig")));
        let _ = std::fs::remove_file(&orig);
    }
    let _ = tokio::fs::remove_file(state_dir(state).join(format!("{name}.html"))).await;
    remove_vhost(state, &name).await?;
    crate::model::waf::forget(state, &name);
    crate::model::analytics::forget(state, &name);
    // Only delete certificate files for sites whose certificate directory is
    // owned by this panel entry; imported sites often share/renew their certs
    // externally, so those are left in place.
    if site.managed {
        let dir = cert_dir(h, &name);
        if tokio::fs::metadata(&dir).await.is_ok() {
            let _ = tokio::fs::remove_dir_all(&dir).await;
        }
    }
    write_meta(state, &sites)?;
    if crate::model::access::owner(state, "site", &name).is_some() {
        state.db.set_owner("site", &name, None)?;
        drop_logs(state, &name);
        if let Err(e) = crate::model::isolate::sync_php(state).await {
            eprintln!("php pools: {e}");
        }
        if !delete_files {
            crate::model::isolate::hand_over(state, &site, None).await?;
        }
    }
    let mut files_deleted = false;
    if delete_files {
        let root = Path::new(&site.root);
        let base = Path::new(&h.sites_root).canonicalize().ok();
        if let (Ok(root_c), Some(base)) = (root.canonicalize(), base) {
            if root_c.starts_with(&base) && root_c != base {
                files_deleted = tokio::fs::remove_dir_all(&root_c).await.is_ok();
            }
        }
    }
    Ok(json!({
        "ok": true,
        "name": name,
        "cert_removed": site.managed,
        "files_deleted": files_deleted,
        "vhost_backup": backups.join(format!("{name}-{stamp}.conf")).exists(),
    }))
}

pub fn get_site(state: &State, name: &str) -> Res<Site> {
    crate::model::access::require(state, "site", &norm_domain(name))?;
    find_site(state, name)?.ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "site not found"))
}

/// Write arbitrary vhost content after checking it with `nginx -t`, rolling
/// back on failure.
pub async fn write_content_checked(state: &State, path: &Path, content: &str) -> Res<()> {
    let h = hosting(state)?;
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let previous = tokio::fs::read(path).await.ok();
    tokio::fs::write(path, content).await?;
    let test = crate::model::cmd::run(&h.nginx_bin, &["-t", "-c", &h.nginx_conf], T).await?;
    if !test.success {
        match previous {
            Some(bytes) => { let _ = tokio::fs::write(path, bytes).await; }
            None => { let _ = tokio::fs::remove_file(path).await; }
        }
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            format!("Nginx rejected the site configuration: {}", test.error_text()),
        ));
    }
    Ok(())
}

/// Pause (suspend), enter maintenance mode, or reactivate a site. The vhost is
/// switched to a 503 state page; the original configuration is kept for
/// imported sites so reactivation restores it exactly.
pub async fn set_state(state: &State, name: &str, new_state: &str, message: &str) -> Res<Site> {
    let _one = EDIT.lock().await;
    let name = norm_domain(name);
    crate::model::access::require(state, "site", &name)?;
    if !valid_state(new_state) {
        return Err(AppError::bad("invalid site state"));
    }
    let h = hosting(state)?;
    let msg = message.trim();
    if msg.len() > 500 {
        return Err(AppError::bad("maintenance message is limited to 500 characters"));
    }
    let mut sites = read_meta(state)?;
    let Some(existing) = sites.iter().find(|s| s.name == name) else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "site not found"));
    };
    let current = existing.state.clone();
    let mut updated = existing.clone();
    updated.state = new_state.to_string();
    updated.maintenance_message = if new_state == "maintenance" { msg.to_string() } else { String::new() };
    if current == new_state && existing.maintenance_message == updated.maintenance_message {
        return Ok(updated);
    }
    let vpath = vhost_path(h, &name);
    let orig = orig_vhost_path(h, &name);
    if new_state == "active" {
        if updated.managed {
            write_vhost_checked(state, &updated).await?;
        } else if orig.exists() {
            // The protection may have been changed while the site was paused.
            let content = crate::model::waf::protect(state, &name, &tokio::fs::read_to_string(&orig).await?);
            write_content_checked(state, &vpath, &content).await?;
            let _ = tokio::fs::remove_file(&orig).await;
        } else if !vpath.exists() {
            return Err(AppError::new(StatusCode::NOT_FOUND, "the site's Nginx configuration is missing"));
        }
    } else {
        if !updated.managed && current == "active" && vpath.exists() && !orig.exists() {
            let content = tokio::fs::read_to_string(&vpath).await?;
            tokio::fs::write(&orig, content).await?;
        }
        write_vhost_checked(state, &updated).await?;
    }
    if let Some(slot) = sites.iter_mut().find(|s| s.name == name) {
        *slot = updated.clone();
    }
    write_meta(state, &sites)?;
    nginx_reload(state).await?;
    Ok(updated)
}

/// Change the hostnames a site answers on. Managed sites regenerate their
/// vhost; imported sites get just the `server_name` lines rewritten so their
/// custom configuration is preserved.
pub async fn set_aliases(state: &State, name: &str, aliases: Vec<String>) -> Res<Site> {
    let _one = EDIT.lock().await;
    let name = norm_domain(name);
    let h = hosting(state)?;
    let mut clean: Vec<String> = Vec::new();
    for a in aliases {
        let a = norm_domain(&a);
        if a.is_empty() || a == name {
            continue;
        }
        if !valid_domain(&a) {
            return Err(AppError::bad(format!("invalid alias: {a}")));
        }
        if !clean.contains(&a) {
            clean.push(a);
        }
    }
    if clean.len() > 50 {
        return Err(AppError::bad("too many aliases"));
    }
    let mut sites = read_meta(state)?;
    let Some(existing) = sites.iter().find(|s| s.name == name) else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "site not found"));
    };
    crate::model::access::require(state, "site", &name)?;
    free_domains(state, &clean.iter().filter(|a| !existing.aliases.contains(a)).collect::<Vec<_>>(), &name)?;
    let mut updated = existing.clone();
    updated.aliases = clean.clone();
    // Imported sites keep their original kind/proxy/redirect data untouched by
    // alias edits, so only the fields we change are validated here.
    if updated.managed {
        validate_site_input(&updated)?;
    } else {
        validate_state_site(&updated)?;
    }
    if updated.managed {
        write_vhost_checked(state, &updated).await?;
    } else {
        let vpath = vhost_path(h, &name);
        let orig = orig_vhost_path(h, &name);
        if updated.state == "active" {
            let content = tokio::fs::read_to_string(&vpath).await?;
            let rewritten = rewrite_server_names(&content, &name, &clean)?;
            write_content_checked(state, &vpath, &rewritten).await?;
        } else {
            // While suspended/maintenance the original lives in .rspanel-orig;
            // update it and regenerate the state vhost with the new names.
            if !orig.exists() {
                return Err(AppError::bad("the original vhost for this site is missing; reactivate it first"));
            }
            let content = tokio::fs::read_to_string(&orig).await?;
            let rewritten = rewrite_server_names(&content, &name, &clean)?;
            tokio::fs::write(&orig, rewritten).await?;
            write_vhost_checked(state, &updated).await?;
        }
    }
    if let Some(slot) = sites.iter_mut().find(|s| s.name == name) {
        *slot = updated.clone();
    }
    write_meta(state, &sites)?;
    nginx_reload(state).await?;
    Ok(updated)
}

/// Site status for the UI: certificate expiry, vhost presence, last access log
/// modification time.
pub fn site_status(state: &State, site: &Site) -> Value {
    let h = state.cfg.hosting.as_ref();
    let cert = h
        .map(|h| cert_dir(h, &site.name).join("fullchain.pem"))
        .unwrap_or_default();
    let (cert_info, cert_error) = cert_details(&cert);
    json!({
        "has_vhost": h.map(|h| vhost_path(h, &site.name).exists()).unwrap_or(false),
        "has_cert": cert_info.is_some(),
        "cert": cert_info,
        "cert_error": cert_error,
        "cert_kind": crate::model::certs::site_kind(state, site),
        "cert_failed": crate::model::ssl::tries(state).get(&site.name),
        "cert_next": crate::model::certs::next_try(state, &site.name),
        "log": h.map(|h| Path::new(&h.logs_dir).join(format!("{}.log", site.name)).exists()).unwrap_or(false),
    })
}

pub fn cert_details(path: &Path) -> (Option<Value>, Option<String>) {
    let Ok(pem) = std::fs::read(path) else {
        return (None, None);
    };
    let mut rd = std::io::BufReader::new(&pem[..]);
    let Some(Ok(der)) = rustls_pemfile::certs(&mut rd).next() else {
        return (None, Some("certificate is not readable".into()));
    };
    let Ok((_, cert)) = x509_parser::parse_x509_certificate(&der) else {
        return (None, Some("certificate could not be parsed".into()));
    };
    let not_after = cert.validity().not_after.timestamp();
    let now = chrono::Utc::now().timestamp();
    let mut sans: Vec<String> = Vec::new();
    if let Ok(Some(ext)) = cert.subject_alternative_name() {
        for name in &ext.value.general_names {
            if let x509_parser::extensions::GeneralName::DNSName(d) = name {
                sans.push(d.to_string());
            }
            if let x509_parser::extensions::GeneralName::IPAddress(b) = name {
                let ip = <[u8; 4]>::try_from(*b).map(std::net::IpAddr::from).or_else(|_| <[u8; 16]>::try_from(*b).map(std::net::IpAddr::from));
                sans.extend(ip.map(|i| i.to_string()));
            }
        }
    }
    let issuer = cert
        .issuer()
        .iter_common_name()
        .next()
        .and_then(|a| a.as_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_default();
    (
        Some(json!({
            "expires": not_after,
            "days_left": (not_after - now) / 86400,
            "sans": sans,
            "issuer": issuer,
            "self_signed": cert.issuer() == cert.subject(),
        })),
        None,
    )
}

/// Directory listing helper for site roots.
pub fn root_exists(site: &Site) -> bool {
    Path::new(&site.root).is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_reach_into_another_website() {
        assert!(covers("*.a.com", "pay.a.com") && covers("*.a.com", "x.y.a.com"));
        assert!(!covers("*.a.com", "a.com") && !covers("*.a.com", "xa.com") && !covers("a.com", "pay.a.com") && !covers("*.a.com", ".a.com"));
        assert!(check_name("a.com.error").is_err() && check_name("error.com").is_ok());
        for f in ["a.com.log", "a.com.error.log", "a.com.log.1", "a.com.error.log.2.gz", "a.com.log-20270101.gz"] {
            assert!(is_log_of(f, "a.com"), "{f}");
        }
        for f in ["a.com.log.log", "a.com.au.log", "xa.com.log", "a.com.logs", "a.com.conf", "a.com.error", "a.com"] {
            assert!(!is_log_of(f, "a.com"), "{f}");
        }
    }

    #[test]
    fn vhost_scan_reads_domains_and_ssl() {
        let s = scan_vhost(
            "server {\n listen 443 ssl;\n server_name a.example.com b.example.com;\n root /www/wwwroot/a.example.com;\n ssl_certificate /x;\n proxy_pass http://127.0.0.1:3000;\n}\n",
        );
        assert_eq!(s.domains, vec!["a.example.com", "b.example.com"]);
        assert_eq!(s.root, "/www/wwwroot/a.example.com");
        assert!(s.ssl);
        assert!(s.proxy);
    }

    #[test]
    fn http2_fits_the_installed_nginx() {
        for (v, new) in [("nginx version: nginx/1.18.0 (Ubuntu)\n", false), ("nginx version: nginx/1.24.0 (Ubuntu)\n", false), ("nginx version: nginx/1.25.0\n", false), ("nginx version: nginx/1.25.1\n", true), ("nginx version: nginx/1.31.0\n", true), ("", true)] {
            assert_eq!(new_http2(v), new, "{v}");
        }
    }

    #[test]
    fn domains_are_validated() {
        assert!(valid_domain("example.com"));
        assert!(valid_domain("203.0.113.10"));
        assert!(!valid_domain("bad host"));
        assert!(!valid_domain("a.com; include /etc/passwd"));
    }

    #[test]
    fn values_cannot_leave_their_directive() {
        assert!(plain("/www/wwwroot/a.com") && plain("https://a.com$request_uri"));
        for bad in ["/a;}", "/a b", "https://a.com;\nroot /", "/a\"", "/{"] {
            assert!(!plain(bad), "{bad}");
        }
    }

    #[test]
    fn imported_vhosts_change_hands_and_back() {
        let src = "server {\n    listen 80;\n    server_name a.com;\n    include enable-php-84.conf;\n}\n";
        let own = own_imported(src, Some("/run/x.sock"));
        assert!(own.contains("fastcgi_pass unix:/run/x.sock;") && own.contains("disable_symlinks if_not_owner;"));
        assert_eq!(own_imported(&own, Some("/run/x.sock")), own);
        assert_eq!(disown_imported(&own), src);
        let raw = "server {\n    server_name a.com;\n    location ~ \\.php$ {\n        fastcgi_pass unix:/tmp/php-cgi-84.sock;\n    }\n}\n";
        assert!(own_imported(raw, Some("/run/x.sock")).contains("        fastcgi_pass unix:/run/x.sock;"));
        assert_eq!(disown_imported(&own_imported(raw, Some("/run/x.sock"))), raw);
    }

    #[test]
    fn server_names_are_rewritten() {
        let src = "server {\n    server_name a.example.com;\n    root /x;\n}\n";
        let out = rewrite_server_names(src, "a.example.com", &["b.example.com".into()]).unwrap();
        assert!(out.contains("server_name a.example.com b.example.com;"));
        assert!(out.contains("root /x;"));
        assert!(rewrite_server_names("server { root /x; }", "a.com", &[]).is_err());
    }

    #[test]
    fn validate_state_site_allows_imported_proxy_without_target() {
        let mut s = Site {
            name: "x.example.com".into(),
            root: "/tmp".into(),
            kind: "proxy".into(),
            proxy_target: String::new(),
            php_version: String::new(),
            redirect_url: String::new(),
            ssl: false,
            ssl_mode: "none".into(),
            aliases: vec![],
            extra: String::new(),
            managed: false,
            created_at: String::new(),
            state: "active".into(),
            maintenance_message: String::new(),
        };
        assert!(validate_site_input(&s).is_err());
        s.state = "suspended".into();
        assert!(validate_state_site(&s).is_ok());
    }

    #[test]
    fn states_validate() {
        assert!(valid_state("active"));
        assert!(valid_state("suspended"));
        assert!(valid_state("maintenance"));
        assert!(!valid_state("deleted"));
    }

    #[test]
    fn extra_config_rejects_closing_braces() {
        let s = Site {
            name: "x.example.com".into(),
            root: "/tmp".into(),
            kind: "static".into(),
            proxy_target: String::new(),
            php_version: String::new(),
            redirect_url: String::new(),
            ssl: false,
            ssl_mode: "none".into(),
            aliases: vec![],
            extra: "}\nserver { listen 80; }".into(),
            managed: true,
            created_at: String::new(),
            state: "active".into(),
            maintenance_message: String::new(),
        };
        assert!(validate_site_input(&s).is_err());
    }
}
