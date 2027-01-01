//! Addresses of the panel: a port of its own for each sub account and, when
//! wanted, a domain for the main panel or for a sub account.
//!
//! The panel listens on an account's port itself, always with HTTPS. A domain
//! is an Nginx server block that passes everything on, with its own
//! certificate.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use axum_server::tls_rustls::RustlsConfig;
use axum_server::Handle;
use serde_json::{json, Value};

use crate::model::config::{HostingCfg, State};
use crate::model::err::{AppError, Res};
use crate::model::{hosting, pages, ssl};

const PANEL_DOMAIN: &str = "panel.domain";

struct Open {
    port: u16,
    cert: PathBuf,
    tls: RustlsConfig,
    handle: Handle,
}
static OPEN: Mutex<Option<HashMap<i64, Open>>> = Mutex::new(None);

pub fn panel_domain(state: &State) -> String {
    state.db.get_setting(PANEL_DOMAIN).ok().flatten().unwrap_or_default()
}

/// The names under which administrators open the panel itself, on any port. A
/// website there would share the browser's cookies with it.
pub fn panel_name(state: &State, domain: &str) -> bool {
    let from = |url: &Option<String>| url.as_deref().and_then(|u| reqwest::Url::parse(u).ok()).and_then(|u| u.host_str().map(str::to_lowercase));
    [from(&state.cfg.panel_url), from(&state.cfg.allowed_origin), sysinfo::System::host_name().map(|h| h.to_lowercase())].iter().flatten().any(|h| h == domain)
}

pub fn uses_domain(state: &State, domain: &str) -> Res<bool> {
    Ok(panel_domain(state) == domain || state.db.accounts()?.iter().any(|a| a.profile.domain == domain))
}

/// Address to give to a sub account; `host` is where the administrator is now.
pub fn portal_url(domain: &str, port: Option<u16>, host: &str) -> Option<String> {
    let port = port?;
    if !domain.is_empty() {
        return Some(format!("https://{domain}/"));
    }
    let name = if host.starts_with('[') { host.split_inclusive(']').next().unwrap_or(host) } else { host.split(':').next().unwrap_or(host) };
    Some(format!("https://{name}:{port}/"))
}

pub fn check_port(state: &State, port: u16, id: Option<i64>) -> Res<()> {
    if port < 1024 {
        return Err(AppError::bad("choose a port between 1024 and 65535"));
    }
    if state.db.accounts()?.iter().any(|a| Some(a.id) != id && a.profile.port == Some(port)) {
        return Err(AppError::bad(format!("port {port} already belongs to another account")));
    }
    let mine = OPEN.lock().unwrap().as_ref().and_then(|m| m.get(&id?)).is_some_and(|o| o.port == port);
    if !mine && listener(port).is_err() {
        return Err(AppError::bad(format!("port {port} is already in use on this server")));
    }
    Ok(())
}

pub fn free_port(state: &State) -> Res<u16> {
    use rand::Rng;
    for _ in 0..200 {
        let p = rand::thread_rng().gen_range(20000..32000);
        if check_port(state, p, None).is_ok() {
            return Ok(p);
        }
    }
    Err(AppError::bad("no free port found"))
}

fn listener(port: u16) -> std::io::Result<std::net::TcpListener> {
    // [::] also accepts IPv4 unless the server has IPv6 switched off.
    let l = std::net::TcpListener::bind(SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)))
        .or_else(|e| if e.kind() == std::io::ErrorKind::AddrInUse { Err(e) } else { std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))) })?;
    l.set_nonblocking(true)?;
    Ok(l)
}

/// The files behind the panel's own port, as its configuration names them.
pub fn port_certificate(state: &State) -> Option<(PathBuf, PathBuf)> {
    if let Some(t) = &state.cfg.tls {
        return Some((t.cert.clone().into(), t.key.clone().into()));
    }
    let text = state.cfg.panel_vhost.as_ref().and_then(|p| std::fs::read_to_string(p).ok())?;
    let find = |key: &str| text.lines().find_map(|l| l.trim().strip_prefix(key).map(|r| PathBuf::from(r.trim().trim_end_matches(';').trim_matches('"'))));
    Some((find("ssl_certificate ")?, find("ssl_certificate_key ")?))
}

/// The certificate visitors already accept for this server, else a new
/// self-signed one.
async fn certificate(state: &State, domain: &str) -> Res<(PathBuf, PathBuf)> {
    if let (Some(h), false) = (&state.cfg.hosting, domain.is_empty()) {
        let d = Path::new(&h.cert_dir).join(domain);
        if d.join("fullchain.pem").exists() && d.join("privkey.pem").exists() {
            return Ok((d.join("fullchain.pem"), d.join("privkey.pem")));
        }
    }
    if let Some(found) = port_certificate(state).filter(|(c, k)| c.exists() && k.exists()) {
        return Ok(found);
    }
    let d = state.cfg.data_path("portal-cert");
    if hosting::cert_details(&d.join("fullchain.pem")).0.is_some_and(|c| c["days_left"].as_i64().unwrap_or(0) < 3) {
        let _ = tokio::fs::remove_dir_all(&d).await;
    }
    ssl::ensure_self_signed(&d, "rspanel").await?;
    Ok((d.join("fullchain.pem"), d.join("privkey.pem")))
}

/// Open, move and close the ports so that they match the accounts.
pub async fn sync(state: &State) -> Res<()> {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _g = ONE.lock().await;
    let want: HashMap<i64, (u16, String)> = state.db.accounts()?.into_iter().filter(|a| a.sub).filter_map(|a| Some((a.id, (a.profile.port?, a.profile.domain)))).collect();
    let mut errors = Vec::new();
    {
        let mut open = OPEN.lock().unwrap();
        open.get_or_insert_with(HashMap::new).retain(|id, o| {
            let keep = want.get(id).is_some_and(|w| w.0 == o.port);
            if !keep {
                o.handle.shutdown();
            }
            keep
        });
    }
    for (id, (port, domain)) in want {
        let (cert, key) = certificate(state, &domain).await?;
        let running = OPEN.lock().unwrap().as_ref().and_then(|m| m.get(&id)).map(|o| (o.tls.clone(), o.cert.clone()));
        if let Some((tls, _)) = running {
            // Also picks up a renewed certificate.
            if let Err(e) = tls.reload_from_pem_file(&cert, &key).await {
                errors.push(format!("certificate of port {port}: {e}"));
            } else if let Some(o) = OPEN.lock().unwrap().as_mut().and_then(|m| m.get_mut(&id)) {
                o.cert = cert;
            }
            continue;
        }
        let tls = match RustlsConfig::from_pem_file(&cert, &key).await {
            Ok(t) => t,
            Err(e) => {
                errors.push(format!("certificate of port {port}: {e}"));
                continue;
            }
        };
        // The previous listener may need a moment to let go of the port.
        let mut sock = listener(port);
        for _ in 0..10 {
            if sock.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            sock = listener(port);
        }
        let sock = match sock {
            Ok(s) => s,
            Err(e) => {
                errors.push(format!("port {port}: {e}"));
                continue;
            }
        };
        let handle = Handle::new();
        let app = crate::router(state.clone(), Some(id));
        let server = axum_server::from_tcp_rustls(sock, tls.clone()).handle(handle.clone());
        tokio::spawn(async move {
            if let Err(e) = server.serve(app.into_make_service_with_connect_info::<SocketAddr>()).await {
                eprintln!("account port {port}: {e}");
            }
        });
        OPEN.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, Open { port, cert, tls, handle });
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(AppError::bad(errors.join("; ")))
    }
}

pub async fn run(state: State) {
    loop {
        if let Err(e) = sync(&state).await {
            eprintln!("account ports: {e}");
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

// ---------------- domains ----------------

fn vhost_file(h: &HostingCfg, id: Option<i64>) -> PathBuf {
    Path::new(&h.vhost_dir).join(format!("rspanel-gate-{}.conf", id.map_or("panel".into(), |i| i.to_string())))
}

fn vhost(domain: &str, cert: &Path, acme: &Path, target: &str) -> String {
    let (cert, acme) = (cert.display(), acme.display());
    format!(
        "# Managed by RSPanel: address of the panel. Changes here are overwritten.\n\
         server {{\n    listen 80;\n    listen [::]:80;\n    server_name {domain};\n    location ^~ /.well-known/acme-challenge/ {{\n        root {acme};\n        default_type text/plain;\n    }}\n    location / {{\n        return 301 https://$host$request_uri;\n    }}\n}}\n\
         server {{\n    listen 443 ssl;\n    listen [::]:443 ssl;\n    server_name {domain};\n    ssl_certificate {cert}/fullchain.pem;\n    ssl_certificate_key {cert}/privkey.pem;\n    ssl_protocols TLSv1.2 TLSv1.3;\n    access_log off;\n    client_max_body_size 0;\n    \
         location / {{\n        proxy_pass {target};\n        proxy_http_version 1.1;\n        proxy_ssl_verify off;\n        proxy_set_header Host $http_host;\n        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;\n        proxy_set_header X-Forwarded-Proto https;\n        proxy_set_header Upgrade $http_upgrade;\n        proxy_set_header Connection \"upgrade\";\n        proxy_read_timeout 3600s;\n        proxy_send_timeout 3600s;\n        proxy_request_buffering off;\n        proxy_buffering off;\n    }}\n}}\n"
    )
}

/// Every domain that leads to the panel or to a sub account.
pub fn domains(state: &State) -> Vec<String> {
    let subs = state.db.accounts().unwrap_or_default().into_iter().map(|a| a.profile.domain);
    subs.chain([panel_domain(state)]).filter(|d| !d.is_empty()).collect()
}

/// Set (or with an empty name remove) the domain of the panel (`None`) or of
/// a sub account. The address works at once with a temporary certificate.
pub async fn set_domain(state: &State, id: Option<i64>, domain: &str) -> Res<Value> {
    let h = state.cfg.hosting.as_ref().ok_or_else(|| AppError::bad("a domain needs Nginx, which this panel does not manage here"))?;
    let domain = domain.trim().to_lowercase();
    let account = match id {
        Some(id) => Some(state.db.account(id)?.filter(|a| a.sub).ok_or_else(|| AppError::bad("sub account not found"))?),
        None => None,
    };
    let current = account.as_ref().map_or_else(|| panel_domain(state), |a| a.profile.domain.clone());
    let save = |d: &str| match id {
        Some(id) => state.db.edit_profile(id, |p| p.domain = d.to_string()),
        None => state.db.set_setting(PANEL_DOMAIN, d),
    };
    let file = vhost_file(h, id);
    if domain.is_empty() {
        let _ = tokio::fs::remove_file(&file).await;
        save("")?;
        hosting::nginx_reload(state).await?;
        if id.is_none() {
            crate::model::certs::domain_removed(state).await;
        }
        return Ok(json!({ "domain": "" }));
    }
    if !hosting::valid_domain(&domain) || domain.parse::<std::net::IpAddr>().is_ok() || domain.contains('*') || !domain.contains('.') {
        return Err(AppError::bad("enter a full domain name such as panel.example.com"));
    }
    if domain != current && hosting::domain_in_use(state, &domain, "")? {
        return Err(AppError::bad(format!("{domain} is already used on this server")));
    }
    let target = match &account {
        Some(a) => format!("https://127.0.0.1:{}", a.profile.port.ok_or_else(|| AppError::bad("give this account a port first"))?),
        None => {
            let addr: SocketAddr = state.cfg.bind.parse().map_err(|_| AppError::bad("the panel's bind address is not an IP and port"))?;
            let ip = if addr.ip().is_unspecified() { "127.0.0.1".into() } else { SocketAddr::new(addr.ip(), 0).to_string().trim_end_matches(":0").to_string() };
            if !state.cfg.trust_proxy {
                return Err(AppError::bad("add trust_proxy = true to the panel's configuration file and restart it first, so that visitors are told apart behind Nginx"));
            }
            format!("{}://{ip}:{}", if state.cfg.tls.is_some() { "https" } else { "http" }, addr.port())
        }
    };
    let cert = Path::new(&h.cert_dir).join(&domain);
    ssl::ensure_self_signed(&cert, &domain).await?;
    if id.is_none() && domain != current {
        crate::model::certs::forget_choice(state);
    }
    hosting::write_content_checked(state, &file, &vhost(&domain, &cert, &pages::acme_root(state), &target)).await?;
    hosting::nginx_reload(state).await?;
    save(&domain)?;
    // Somebody who brought a certificate keeps it when the form is saved again.
    if id.is_none() && !crate::model::certs::domain_uses_acme(state) {
        return Ok(json!({ "domain": domain, "certificate": true, "error": null }));
    }
    let issued = ssl::obtain(state, &domain, &[]).await;
    ssl::tried(state, &domain, issued.as_ref().err().map(|e| e.msg.as_str()));
    if id.is_some() {
        let _ = sync(state).await;
    } else {
        let _ = crate::model::certs::follow_domain(state).await;
    }
    Ok(json!({ "domain": domain, "certificate": issued.is_ok(), "error": issued.err().map(|e| e.msg) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_addresses() {
        assert_eq!(portal_url("", Some(21000), "panel.example.com:13248").unwrap(), "https://panel.example.com:21000/");
        assert_eq!(portal_url("", Some(21000), "[2001:db8::1]:13248").unwrap(), "https://[2001:db8::1]:21000/");
        assert_eq!(portal_url("my.example.com", Some(21000), "x").unwrap(), "https://my.example.com/");
        assert_eq!(portal_url("", None, "x"), None);
    }

    #[test]
    fn domains_pass_the_real_visitor_on() {
        let v = vhost("p.example.com", Path::new("/c/p"), Path::new("/a"), "https://127.0.0.1:21000");
        assert!(v.contains("server_name p.example.com;") && v.contains("$proxy_add_x_forwarded_for") && v.contains("proxy_pass https://127.0.0.1:21000;"));
    }
}
