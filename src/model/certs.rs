//! Where a certificate comes from: Let's Encrypt (`ssl`), made by the panel
//! itself, or brought by the user. For websites, for the domain of the panel
//! and for the panel's own port. Whatever should have a Let's Encrypt
//! certificate and does not have one yet is tried again until it works.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::hosting::{self, Site};
use crate::model::{gateway, ssl};

/// Where the certificate of the panel's port comes from: "", "self",
/// "custom" or "domain" (the same as the panel's domain).
const PORT: &str = "panel.cert";
/// "self" or "custom" when the panel's domain should not use Let's Encrypt.
const DOMAIN: &str = "panel.domain.cert";

fn get(state: &State, key: &str) -> String {
    state.db.get_setting(key).ok().flatten().unwrap_or_default()
}

// ---------------- making and checking ----------------

/// A certificate for these names that lasts ten years, as (chain, key).
pub async fn self_signed(names: &[String]) -> Res<(String, String)> {
    let dir = tempfile_dir()?;
    let (cert, key) = (dir.join("c.pem"), dir.join("k.pem"));
    let sans: Vec<String> = names.iter().map(|n| format!("{}:{n}", if n.parse::<std::net::IpAddr>().is_ok() { "IP" } else { "DNS" })).collect();
    // A common name has at most 64 characters; browsers read the others.
    let cn = names.first().filter(|n| n.len() <= 64).map_or("rspanel", |n| n.as_str());
    let out = crate::model::cmd::run("openssl", &["req", "-x509", "-nodes", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-days", "3650", "-subj", &format!("/CN={cn}"), "-addext", &format!("subjectAltName={}", sans.join(",")), "-keyout", &key.to_string_lossy(), "-out", &cert.to_string_lossy()], Duration::from_secs(30)).await;
    let r = out.and_then(|o| if o.success { Ok((std::fs::read_to_string(&cert)?, std::fs::read_to_string(&key)?)) } else { Err(AppError::bad(format!("openssl: {}", o.error_text()))) });
    let _ = std::fs::remove_dir_all(dir);
    r
}
fn tempfile_dir() -> Res<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let d = std::env::temp_dir().join(format!("rspanel-cert-{}", hex::encode(rand::random::<[u8; 12]>())));
    std::fs::DirBuilder::new().mode(0o700).create(&d)?;
    Ok(d)
}

/// Refuse what Nginx would refuse, or every visitor would.
pub fn check_pair(chain: &str, key: &str) -> Res<()> {
    let certs: Vec<_> = rustls_pemfile::certs(&mut chain.as_bytes()).collect::<Result<_, _>>().map_err(|_| AppError::bad("the certificate is not readable; paste it with its BEGIN and END lines"))?;
    let first = certs.first().ok_or_else(|| AppError::bad("there is no certificate in the first field; it starts with -----BEGIN CERTIFICATE-----"))?;
    let (_, x) = x509_parser::parse_x509_certificate(first).map_err(|_| AppError::bad("the certificate is not readable"))?;
    if !x.validity().is_valid() {
        return Err(AppError::bad(if x.validity().not_before.timestamp() > chrono::Utc::now().timestamp() { "this certificate is not valid yet" } else { "this certificate has expired" }));
    }
    let key = rustls_pemfile::private_key(&mut key.as_bytes()).ok().flatten().ok_or_else(|| AppError::bad("the private key is not readable; it must not have a password and starts with -----BEGIN PRIVATE KEY-----"))?;
    let key = rustls::crypto::ring::sign::any_supported_type(&key).map_err(|_| AppError::bad("this kind of private key is not supported; use RSA or ECDSA P-256 or P-384"))?;
    if key.public_key().is_some_and(|k| k.as_ref() != x.tbs_certificate.subject_pki.raw) {
        return Err(AppError::bad("the private key does not belong to this certificate. The certificate of the domain itself comes first in the chain"));
    }
    Ok(())
}

/// Both files at once, with the old ones kept until the caller is content.
struct Put {
    files: Vec<(PathBuf, Option<Vec<u8>>)>,
}
impl Put {
    fn new(cert: &Path, key: &Path, chain: &str, secret: &str) -> Res<Put> {
        let put = Put { files: vec![(key.into(), std::fs::read(key).ok()), (cert.into(), std::fs::read(cert).ok())] };
        for (p, t) in [(key, secret), (cert, chain)] {
            if let Err(e) = write(p, t.as_bytes(), p == key) {
                put.back();
                return Err(e.into());
            }
        }
        Ok(put)
    }
    fn back(&self) {
        for (i, (p, old)) in self.files.iter().enumerate() {
            let _ = match old { Some(b) => write(p, b, i == 0), None => std::fs::remove_file(p) };
        }
    }
}
fn write(p: &Path, data: &[u8], secret: bool) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = PathBuf::from(format!("{}.rspanel-new", p.display()));
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(if secret { 0o600 } else { 0o644 }).open(&tmp)?;
    f.write_all(data)?;
    drop(f);
    std::fs::rename(tmp, p)
}

// ---------------- acme.sh ----------------

/// The certificate of acme.sh that is copied to this file, as (name, is ECC).
fn renewed_by(state: &State, file: &Path) -> Option<(String, bool)> {
    let h = state.cfg.hosting.as_ref()?;
    std::fs::read_dir(&h.acme_home).ok()?.flatten().find_map(|e| {
        let dir = e.file_name().to_string_lossy().to_string();
        let (name, ecc) = dir.strip_suffix("_ecc").map_or((dir.as_str(), false), |n| (n, true));
        let text = std::fs::read_to_string(e.path().join(format!("{name}.conf"))).ok()?;
        (Path::new(ssl::conf_value(&text, "Le_RealFullChainPath")) == file).then(|| (name.to_string(), ecc))
    })
}
/// Stop acme.sh from replacing this file at the next renewal.
async fn release(state: &State, file: &Path) -> Res<()> {
    let (Some(h), Some((name, ecc))) = (&state.cfg.hosting, renewed_by(state, file)) else { return Ok(()) };
    let mut args = vec!["--remove", "--home", &h.acme_home, "-d", &name];
    if ecc { args.push("--ecc"); }
    let out = crate::model::cmd::run(&h.acme_bin, &args, Duration::from_secs(30)).await?;
    if !out.success || renewed_by(state, file).is_some() {
        return Err(AppError::bad(format!("the renewal of the current certificate could not be stopped: {}", out.error_text())));
    }
    Ok(())
}

/// "acme", "waiting" (for Let's Encrypt), "self", "custom" or "none".
fn kind(state: &State, cert: &Path, wants_acme: bool) -> &'static str {
    match hosting::cert_details(cert).0 {
        None => if wants_acme { "waiting" } else { "none" },
        Some(c) if c["self_signed"] == true => if wants_acme { "waiting" } else { "self" },
        _ => if renewed_by(state, cert).is_some() { "acme" } else { "custom" },
    }
}

// ---------------- websites ----------------

fn site_files(state: &State, name: &str) -> Res<(PathBuf, PathBuf)> {
    let h = state.cfg.hosting.as_ref().ok_or_else(|| AppError::bad("hosting integration is not configured"))?;
    let d = Path::new(&h.cert_dir).join(name);
    Ok((d.join("fullchain.pem"), d.join("privkey.pem")))
}

pub fn site_kind(state: &State, s: &Site) -> &'static str {
    if !s.ssl {
        return "none";
    }
    site_files(state, &s.name).map_or("none", |(c, _)| kind(state, &c, s.managed && s.ssl_mode == "acme"))
}

/// Give a website its own certificate, or one made here (`None`).
pub async fn set_site(state: &State, name: &str, pair: Option<(&str, &str)>) -> Res<Site> {
    let mut site = hosting::get_site(state, name)?;
    let (cert, key) = site_files(state, &site.name)?;
    if !site.managed {
        // The panel does not rewrite this file, so it must point here already.
        let used = hosting::site_file(state, &site.name).and_then(|f| std::fs::read_to_string(f).ok()).is_some_and(|t| t.lines().any(|l| l.split('#').next().unwrap_or("").contains(&*cert.to_string_lossy())));
        if !used {
            return Err(AppError::bad(format!("this website was imported and its Nginx file names another certificate. Point ssl_certificate to {} first", cert.display())));
        }
    }
    let (chain, secret) = match pair {
        Some((c, k)) => { check_pair(c, k)?; (format!("{}\n", c.trim()), format!("{}\n", k.trim())) }
        None => self_signed(&ssl::names(&site.name, &site.aliases)).await?,
    };
    let _one = ssl::ISSUING.lock().await;
    release(state, &cert).await?;
    let put = Put::new(&cert, &key, &chain, &secret)?;
    let done: Res<Site> = async {
        if site.managed {
            site.ssl = true;
            site.ssl_mode = if pair.is_some() { "custom" } else { "self" }.into();
            let name = site.name.clone();
            site = hosting::update_site(state, &name, site).await?;
        }
        hosting::nginx_reload(state).await?;
        Ok(site)
    }.await;
    match &done {
        Ok(s) => ssl::tried(state, &s.name, None),
        Err(_) => put.back(),
    }
    done
}

// ---------------- the panel ----------------

/// The port's certificate when it is served by this program; set at start.
static OWN: Mutex<Option<axum_server::tls_rustls::RustlsConfig>> = Mutex::new(None);
pub fn serve_with(c: &axum_server::tls_rustls::RustlsConfig) {
    *OWN.lock().unwrap() = Some(c.clone());
}

/// Files of the port, only when they are the panel's to replace.
fn port_files(state: &State) -> Res<(PathBuf, PathBuf)> {
    let (c, k) = gateway::port_certificate(state).ok_or_else(|| AppError::bad("the certificate of this address is set outside of the panel"))?;
    let home = Path::new(&state.cfg.data_dir).canonicalize()?;
    let mine = |p: &Path| p.parent().and_then(|d| d.canonicalize().ok()).is_some_and(|d| d.starts_with(&home));
    if !mine(&c) || !mine(&k) || state.cfg.tls.is_none() && state.cfg.hosting.is_none() {
        return Err(AppError::bad(format!("the certificate is at {}, outside of the panel's folder; replace it there", c.display())));
    }
    Ok((c, k))
}

pub fn panel_view(state: &State) -> Value {
    let tries = ssl::tries(state);
    let domain = gateway::panel_domain(state);
    let of_domain = (!domain.is_empty()).then(|| site_files(state, &domain).ok()).flatten().map(|(c, _)| json!({
        "cert": hosting::cert_details(&c).0, "kind": kind(state, &c, get(state, DOMAIN).is_empty()), "failed": tries.get(&domain),
    }));
    let set = get(state, PORT);
    let port = gateway::port_certificate(state).map(|(c, _)| json!({
        "cert": hosting::cert_details(&c).0, "kind": if set == "domain" { "domain" } else { kind(state, &c, false) }, "fixed": port_files(state).err().map(|e| e.msg),
    }));
    json!({ "of_domain": of_domain, "port": port })
}

async fn put_port(state: &State, chain: &str, secret: &str) -> Res<()> {
    let (cert, key) = port_files(state)?;
    let put = Put::new(&cert, &key, chain, secret)?;
    let own = OWN.lock().unwrap().clone();
    let r = match own.filter(|_| state.cfg.tls.is_some()) {
        Some(o) => o.reload_from_pem_file(&cert, &key).await.map_err(AppError::from),
        None => hosting::nginx_reload(state).await,
    };
    if r.is_err() {
        put.back();
    }
    r
}

/// Copy a renewed certificate of the domain to the port.
pub async fn follow_domain(state: &State) -> Res<()> {
    let domain = gateway::panel_domain(state);
    if get(state, PORT) != "domain" || domain.is_empty() {
        return Ok(());
    }
    let (from, to) = (site_files(state, &domain)?, port_files(state)?);
    let (chain, key) = (std::fs::read_to_string(&from.0)?, std::fs::read_to_string(&from.1)?);
    if std::fs::read_to_string(&to.0).ok().as_deref() != Some(&chain) {
        put_port(state, &chain, &key).await?;
    }
    Ok(())
}

/// `target` is "port" or "domain"; `how` is "acme", "self", "custom" or, for
/// the port, "domain".
pub async fn set_panel(state: &State, target: &str, how: &str, chain: &str, key: &str) -> Res<Value> {
    let domain = gateway::panel_domain(state);
    let pair = if how == "custom" { check_pair(chain, key)?; Some((format!("{}\n", chain.trim()), format!("{}\n", key.trim()))) } else { None };
    match (target, how) {
        ("port", "domain") => {
            let real = !domain.is_empty() && hosting::cert_details(&site_files(state, &domain)?.0).0.is_some_and(|c| c["self_signed"] != true);
            if !real {
                return Err(AppError::bad("set up a panel domain with a trusted certificate first"));
            }
            let (cert, _) = port_files(state)?;
            release(state, &cert).await?;
            let old = get(state, PORT);
            state.db.set_setting(PORT, "domain")?;
            if let Err(e) = follow_domain(state).await {
                state.db.set_setting(PORT, &old)?;
                return Err(e);
            }
        }
        ("port", "self" | "custom") => {
            let (cert, _) = port_files(state)?;
            let (c, k) = match pair { Some(p) => p, None => self_signed(&port_names(state, &domain)).await? };
            release(state, &cert).await?;
            put_port(state, &c, &k).await?;
            state.db.set_setting(PORT, how)?;
        }
        ("domain", _) if domain.is_empty() => return Err(AppError::bad("set up a panel domain first")),
        ("domain", "acme") => {
            state.db.set_setting(DOMAIN, "")?;
            let r = ssl::obtain(state, &domain, &[]).await;
            ssl::tried(state, &domain, r.as_ref().err().map(|e| e.msg.as_str()));
            r?;
        }
        ("domain", "self" | "custom") => {
            let (cert, file) = site_files(state, &domain)?;
            let (c, k) = match pair { Some(p) => p, None => self_signed(std::slice::from_ref(&domain)).await? };
            let _one = ssl::ISSUING.lock().await;
            release(state, &cert).await?;
            let put = Put::new(&cert, &file, &c, &k)?;
            if let Err(e) = hosting::nginx_reload(state).await {
                put.back();
                return Err(e);
            }
            state.db.set_setting(DOMAIN, how)?;
            ssl::tried(state, &domain, None);
        }
        _ => return Err(AppError::bad("choose where the certificate comes from")),
    }
    follow_domain(state).await?;
    // Ports of accounts may use the same files.
    let _ = gateway::sync(state).await;
    Ok(panel_view(state))
}
/// Every name the port is reached by.
fn port_names(state: &State, domain: &str) -> Vec<String> {
    let host = state.cfg.panel_url.as_deref().and_then(|u| reqwest::Url::parse(u).ok()).and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).to_string()));
    let mut v: Vec<String> = Vec::new();
    for n in [host, (!domain.is_empty()).then(|| domain.to_string()), state.cfg.public_ip().map(|i| i.to_string())].into_iter().flatten() {
        if !v.contains(&n) { v.push(n); }
    }
    if v.is_empty() { v.push("rspanel".into()); }
    v
}
/// Without a domain there is nothing left to follow: the port gets a
/// certificate of its own before the copied one runs out.
pub async fn domain_removed(state: &State) {
    forget_choice(state);
    if get(state, PORT) == "domain" {
        if let Err(e) = Box::pin(set_panel(state, "port", "self", "", "")).await {
            eprintln!("certificate of the panel's port: {}", e.msg);
        }
    }
}
pub fn domain_uses_acme(state: &State) -> bool {
    get(state, DOMAIN).is_empty()
}
/// A new domain starts with Let's Encrypt again.
pub fn forget_choice(state: &State) {
    let _ = state.db.set_setting(DOMAIN, "");
}

// ---------------- trying again ----------------

/// Pause after so many failures. Let's Encrypt allows five failed checks an
/// hour, and most tries end before it is asked.
fn pause(failed: u32) -> i64 {
    [0, 10 * 60, 30 * 60, 2 * 3600, 6 * 3600][(failed as usize).min(4)].max(if failed > 8 { 86_400 } else { 0 })
}
/// Whether this name waits for Let's Encrypt, and its next try.
pub fn next_try(state: &State, name: &str) -> i64 {
    ssl::tries(state).get(name).map_or(0, |t| t.at + pause(t.failed))
}

/// Get what is missing now. Runs every few minutes and after a website was made.
pub async fn catch_up(state: &State) {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let Ok(_one) = ONE.try_lock() else { return };
    let acme = |h: &crate::model::config::HostingCfg| Path::new(&h.acme_bin).exists();
    if !state.cfg.hosting.as_ref().is_some_and(acme) {
        return;
    }
    let now = chrono::Utc::now().timestamp();
    for s in hosting::all_sites(state).unwrap_or_default() {
        if s.state != "active" || site_kind(state, &s) != "waiting" || now < next_try(state, &s.name) {
            continue;
        }
        if ssl::issue(state, &s).await.is_ok() {
            let _ = state.db.audit("panel", "ssl_issue", &format!("{} (automatic)", s.name));
        }
    }
    let main = gateway::panel_domain(state);
    for d in gateway::domains(state) {
        let Ok((cert, _)) = site_files(state, &d) else { continue };
        if d == main && !get(state, DOMAIN).is_empty() || kind(state, &cert, true) != "waiting" || now < next_try(state, &d) {
            continue;
        }
        let r = ssl::obtain(state, &d, &[]).await;
        ssl::tried(state, &d, r.as_ref().err().map(|e| e.msg.as_str()));
        if r.is_ok() {
            let _ = state.db.audit("panel", "ssl_issue", &format!("{d} (automatic)"));
            let _ = gateway::sync(state).await;
        }
    }
    if let Err(e) = follow_domain(state).await {
        eprintln!("certificate of the panel's port: {}", e.msg);
    }
}
pub async fn run(state: State) {
    tokio::time::sleep(Duration::from_secs(90)).await;
    loop {
        catch_up(&state).await;
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pairs_are_checked() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (c, k) = self_signed(&["a.example.com".into(), "203.0.113.1".into()]).await.unwrap();
        let (_, other) = self_signed(&["b.example.com".into()]).await.unwrap();
        assert!(check_pair(&c, &k).is_ok());
        assert!(check_pair(&c, &other).unwrap_err().msg.contains("does not belong"));
        assert!(check_pair(&k, &k).is_err() && check_pair(&c, "x").is_err() && check_pair("", &k).is_err());
        let dir = tempfile_dir().unwrap();
        let (cert, key) = (dir.join("fullchain.pem"), dir.join("privkey.pem"));
        let put = Put::new(&cert, &key, &c, &k).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
        let d = hosting::cert_details(&cert).0.unwrap();
        assert_eq!((d["self_signed"].clone(), d["sans"].clone()), (json!(true), json!(["a.example.com", "203.0.113.1"])));
        put.back();
        assert!(!cert.exists() && !key.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pauses_grow() {
        assert_eq!((pause(0), pause(1), pause(4), pause(8), pause(9), pause(500)), (0, 600, 21_600, 21_600, 86_400, 86_400));
    }
}
