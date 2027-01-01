//! TLS certificates for hosted sites, backed by acme.sh (Let's Encrypt).

use std::time::Duration;

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::hosting::{self, Site};

const ISSUE_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcmeInfo {
    pub domain: String,
    pub key_length: String,
    pub san: String,
    pub ca: String,
    pub created: String,
    pub renew: String,
    pub profile: String,
    pub has_config: bool,
}

fn hosting(state: &State) -> Res<&crate::model::config::HostingCfg> {
    state
        .cfg
        .hosting
        .as_ref()
        .ok_or_else(|| AppError::new(StatusCode::NOT_IMPLEMENTED, "hosting integration is not configured"))
}

/// `acme.sh --list` gives a compact table with quoted fields.
pub async fn acme_list(state: &State) -> Res<Vec<AcmeInfo>> {
    let h = hosting(state)?;
    let out = crate::model::cmd::run(&h.acme_bin, &["--list", "--listraw", "--home", &h.acme_home], Duration::from_secs(20)).await?;
    if !out.success {
        return Err(AppError::bad(out.error_text()));
    }
    Ok(parse_list(&out.stdout))
}

fn parse_list(text: &str) -> Vec<AcmeInfo> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("Main_Domain") {
            continue;
        }
        // --listraw emits "|"-separated fields; empty columns stay empty.
        let parts: Vec<String> = t
            .split('|')
            .map(|s| s.trim().trim_matches('"').to_string())
            .collect();
        if parts.len() < 7 {
            continue;
        }
        rows.push(AcmeInfo {
            domain: parts[0].clone(),
            key_length: parts[1].clone(),
            san: if parts[2] == "no" { String::new() } else { parts[2].clone() },
            profile: parts[3].clone(),
            ca: parts[4].clone(),
            created: parts[5].clone(),
            renew: parts[6].clone(),
            has_config: true,
        });
    }
    rows
}

/// Which domains are covered by acme.sh entries.
pub fn san_covers(san: &str, domain: &str) -> bool {
    for d in san.split(',').map(|s| s.trim()) {
        if d.eq_ignore_ascii_case(domain) {
            return true;
        }
        if let Some(suffix) = d.strip_prefix("*.") {
            if let Some((_, rest)) = domain.split_once('.') {
                if rest.eq_ignore_ascii_case(suffix) {
                    return true;
                }
            }
        }
    }
    false
}

// ---------------- the answer to a certificate check ----------------

/// Ends the line that this module adds to a server block.
const MARK: &str = " # rspanel-acme";

/// The answer that every website gives, before anything else it does: a
/// redirect, a program behind it or a password would all be in the way.
/// Files that the panel did not put there still go to the website itself.
/// The folder has a second name for this, because Nginx allows no "alias"
/// after a rewrite, and a website may have rules of its own for the first.
fn snippet(acme: &str) -> String {
    format!(
        "# Written by RS Panel: answers of certificate checks, ahead of redirects and programs.\n\
         if (-f {acme}$uri) {{\n    rewrite ^/\\.well-known/acme-challenge/([A-Za-z0-9_-]+)$ /.rspanel-acme/$1 break;\n}}\n\
         location ^~ /.rspanel-acme/ {{\n    root {acme};\n    disable_symlinks off;\n    default_type text/plain;\n    auth_basic off;\n    allow all;\n    access_log off;\n}}\n"
    )
}
fn snippet_file(state: &State) -> Res<String> {
    let acme = crate::model::pages::acme_root(state);
    let second = acme.join(".rspanel-acme");
    if !second.exists() {
        std::fs::create_dir_all(acme.join(".well-known/acme-challenge"))?;
        let _ = std::fs::remove_file(&second);
        std::os::unix::fs::symlink(".well-known/acme-challenge", &second)?;
    }
    let file = acme.with_file_name("acme-nginx.conf");
    let text = snippet(&acme.to_string_lossy());
    if std::fs::read_to_string(&file).ok().as_deref() != Some(&text) {
        std::fs::write(&file, text)?;
    }
    Ok(file.to_string_lossy().into())
}

/// One marked line at the start of each server block.
fn insert(content: &str, file: &str) -> String {
    let mut out = String::new();
    let mut head = false;
    for l in content.lines().filter(|l| !l.ends_with(MARK)) {
        out += l;
        out.push('\n');
        let t = l.split('#').next().unwrap_or("").trim();
        let words: String = t.chars().filter(|c| !c.is_whitespace()).collect();
        if words == "server{" || head && words == "{" {
            out += &format!("    include {file};{MARK}\n");
            head = false;
        } else if !words.is_empty() {
            head = words == "server";
        }
    }
    out
}
/// For a file that the panel is about to write.
pub fn answer(state: &State, content: &str) -> String {
    snippet_file(state).map_or_else(|_| content.into(), |f| insert(content, &f))
}
/// Make sure that a website that exists answers checks.
async fn prepare(state: &State, name: &str) -> Res<()> {
    let Some(path) = hosting::site_file(state, name) else { return Ok(()) };
    let Ok(old) = std::fs::read_to_string(&path) else { return Ok(()) };
    let new = insert(&old, &snippet_file(state)?);
    if new != old {
        hosting::write_content_checked(state, &path, &new).await?;
        hosting::nginx_reload(state).await?;
    }
    Ok(())
}

/// What a check would find.
#[derive(Debug, PartialEq)]
enum Seen {
    Right,
    /// Somebody else answers; says who and what.
    Wrong(String),
    /// Nothing answers from here. Behind some routers a server cannot reach
    /// its own public address, so this alone proves nothing.
    Nothing(String),
}

/// Follow the check as Let's Encrypt does: port 80 or 443, at most 10 redirects.
async fn look(domain: &str, path: &str, token: &str, local: bool) -> Seen {
    let mut url = match reqwest::Url::parse(&format!("http://{domain}{path}")) { Ok(u) => u, Err(e) => return Seen::Wrong(e.to_string()) };
    for hop in 0..10 {
        let host = url.host_str().unwrap_or("").to_string();
        let port = url.port_or_known_default().unwrap_or(80);
        if ![80, 443].contains(&port) {
            return Seen::Wrong(format!("it is redirected to port {port} of {host}; Let's Encrypt only follows to ports 80 and 443"));
        }
        let addr: Vec<std::net::SocketAddr> = if local {
            if hop > 0 && !host.eq_ignore_ascii_case(domain) {
                return Seen::Wrong(format!("this server redirects it to {host}"));
            }
            vec![([127, 0, 0, 1], port).into()]
        } else {
            let all: Vec<_> = tokio::net::lookup_host((host.as_str(), port)).await.map(|a| a.collect()).unwrap_or_default();
            if all.is_empty() {
                return Seen::Wrong(format!("{host} has no address in DNS"));
            }
            if all.iter().any(|a| !crate::model::net::is_public(a.ip())) {
                return Seen::Nothing(format!("{host} points to a private address"));
            }
            all
        };
        let c = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).danger_accept_invalid_certs(true).resolve_to_addrs(&host, &addr).timeout(Duration::from_secs(10)).build();
        let Ok(c) = c else { return Seen::Nothing("no connection".into()) };
        let mut r = match c.get(url.clone()).send().await {
            Ok(r) => r,
            Err(_) => return Seen::Nothing(format!("{host} does not answer on port {port}")),
        };
        if r.status().is_redirection() {
            let next = r.headers().get("location").and_then(|l| l.to_str().ok()).and_then(|l| url.join(l).ok());
            match next {
                Some(n) if ["http", "https"].contains(&n.scheme()) => { url = n; continue }
                _ => return Seen::Wrong(format!("{host} answers with a broken redirect")),
            }
        }
        let status = r.status();
        // Enough for the token; whatever else is there is not read.
        let body = r.chunk().await.ok().flatten().unwrap_or_default();
        if status.is_success() && String::from_utf8_lossy(&body).trim() == token {
            return Seen::Right;
        }
        let server = r.headers().get("server").and_then(|s| s.to_str().ok()).map(|s| format!(" ({})", s.chars().take(40).collect::<String>())).unwrap_or_default();
        return Seen::Wrong(format!("{host}{server} answers {} instead of this server", status.as_u16()));
    }
    Seen::Wrong("it is redirected in a circle".into())
}

/// Try the check before asking for a certificate: a failed one counts
/// against a limit, and the authority's message says little.
async fn probe(state: &State, names: &[String]) -> Res<Vec<(String, Seen, Seen)>> {
    let token = hex::encode(rand::random::<[u8; 16]>());
    let dir = crate::model::pages::acme_root(state).join(".well-known/acme-challenge");
    std::fs::create_dir_all(&dir)?;
    let name = format!("rspanel-{}", &token[..12]);
    let file = dir.join(&name);
    std::fs::write(&file, &token)?;
    let path = format!("/.well-known/acme-challenge/{name}");
    let out = futures_util::future::join_all(names.iter().map(|n| async {
        // Right after a reload the old workers of Nginx may still answer.
        let mut a = look(n, &path, &token, true).await;
        for _ in 0..5 {
            if a == Seen::Right { break }
            tokio::time::sleep(Duration::from_millis(600)).await;
            a = look(n, &path, &token, true).await;
        }
        let b = look(n, &path, &token, false).await;
        (n.clone(), a, b)
    })).await;
    let _ = std::fs::remove_file(file);
    Ok(out)
}
/// The reason why a check cannot work, or what to add when it fails.
fn explain(seen: &[(String, Seen, Seen)]) -> (Option<String>, String) {
    let mut hint = String::new();
    for (n, here, outside) in seen {
        if let Seen::Wrong(w) = outside {
            return (Some(format!("The certificate check for {n} does not reach this server: {w}.{}", match here {
                Seen::Right => " The website itself is set up right, so look at the DNS record, or at the proxy or forwarding in front of this server: it must pass /.well-known/acme-challenge/ on without changes.",
                _ => "",
            })), hint);
        }
        if let (Seen::Wrong(w), Seen::Nothing(_)) = (here, outside) {
            return (Some(format!("The certificate check for {n} does not work on this server: {w}.")), hint);
        }
        if let Seen::Nothing(w) = outside {
            hint = format!(" From this server, {w}; make sure that port 80 is open.");
        }
    }
    (None, hint)
}

/// The Cloudflare zone for a check by DNS record. The token belongs to the
/// administrators, so for a website of a sub account their records must already
/// send the name to this server.
async fn dns_zone(state: &State, domain: &str, names: &[String]) -> Option<(String, String)> {
    let zone = crate::model::cloudflare::zone_for(state, names).await?;
    if crate::model::access::owner(state, "site", domain).is_some() && !crate::model::cloudflare::leads_here(state, &zone.1, names).await {
        return None;
    }
    Some(zone)
}

/// For the page: what a check of each name finds.
pub async fn test(state: &State, site: &Site) -> Res<Value> {
    let names: Vec<String> = names(&site.name, &site.aliases);
    prepare(state, &site.name).await?;
    let seen = probe(state, &names).await?;
    let (why, hint) = explain(&seen);
    let dns = why.is_some() && dns_zone(state, &site.name, &names).await.is_some();
    Ok(json!({ "ok": why.is_none(), "problem": why, "hint": hint.trim(), "dns": dns,
        "names": seen.iter().map(|(n, _, o)| json!({ "name": n, "ok": *o == Seen::Right, "detail": match o { Seen::Right => "", Seen::Wrong(w) | Seen::Nothing(w) => w } })).collect::<Vec<_>>() }))
}

pub fn names(domain: &str, aliases: &[String]) -> Vec<String> {
    let mut v = vec![domain.to_string()];
    aliases.iter().for_each(|a| if !v.contains(a) { v.push(a.clone()) });
    v
}

// ---------------- certificates ----------------

pub async fn issue(state: &State, site: &Site) -> Res<Value> {
    if !site.ssl {
        return Err(AppError::bad("enable HTTPS on the site first"));
    }
    if !site.managed && crate::model::access::owner(state, "site", &site.name).is_some() {
        return Err(AppError::bad("this site keeps the certificate of its original configuration; upload one, or ask an administrator"));
    }
    prepare(state, &site.name).await?;
    let r = obtain(state, &site.name, &site.aliases).await;
    tried(state, &site.name, r.as_ref().err().map(|e| e.msg.as_str()));
    r
}

/// One at a time: acme.sh keeps its files without a lock.
pub static ISSUING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Get a certificate. The check is answered from the panel's own folder; when
/// something in front of the server is in the way, by a DNS record instead.
pub async fn obtain(state: &State, domain: &str, aliases: &[String]) -> Res<Value> {
    let _one = ISSUING.lock().await;
    let h = hosting(state)?;
    if !std::path::Path::new(&h.acme_bin).exists() {
        return Err(AppError::bad("acme.sh is not installed; install it under Software"));
    }
    let names = names(domain, aliases);
    let wild = names.iter().any(|n| n.starts_with("*."));
    let (why, hint) = if wild { (Some("A certificate for *. names is checked by a DNS record.".into()), String::new()) } else { explain(&probe(state, &names).await?) };
    let zone = if why.is_some() { dns_zone(state, domain, &names).await } else { None };
    if let (Some(w), None) = (&why, &zone) {
        return Err(AppError::bad(format!("{w} Or connect the Cloudflare account of this domain on the Cloudflare page: then the check uses a DNS record and needs no connection to this server.")));
    }
    let root = crate::model::pages::acme_root(state).to_string_lossy().to_string();
    let mut args = vec!["--issue", "--home", &h.acme_home];
    names.iter().for_each(|n| args.extend(["-d", n.as_str()]));
    let env: Vec<(&str, &str)> = match &zone {
        // With the zone's number acme.sh keeps the token with this one
        // certificate and leaves others that were set up by hand alone.
        Some((token, id)) => { args.extend(["--dns", "dns_cf"]); vec![("CF_Token", token), ("CF_Zone_ID", id)] }
        None => { args.extend(["-w", &root]); vec![] }
    };
    // acme.sh 3.1.9 refuses ec-256.
    args.extend(["--keylength", "ec-384", "--force", "--server", "letsencrypt"]);
    let out = crate::model::cmd::run_env(&h.acme_bin, &args, &env, ISSUE_TIMEOUT).await?;
    if !out.success {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("acme.sh failed: {}{hint}", out.error_text())));
    }

    let cert_dir = std::path::Path::new(&h.cert_dir).join(domain);
    tokio::fs::create_dir_all(&cert_dir).await?;
    let (fullchain, privkey) = (cert_dir.join("fullchain.pem"), cert_dir.join("privkey.pem"));
    let (chain, key) = (fullchain.to_string_lossy(), privkey.to_string_lossy());
    let reload = format!("{} -t -c {} && {} -s reload -c {}", h.nginx_bin, h.nginx_conf, h.nginx_bin, h.nginx_conf);
    let out = crate::model::cmd::run(&h.acme_bin, &["--install-cert", "--ecc", "--home", &h.acme_home, "-d", domain, "--fullchain-file", &chain, "--key-file", &key, "--reloadcmd", &reload], ISSUE_TIMEOUT).await?;
    if !out.success {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("certificate issued but install failed: {}", out.error_text()),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(&privkey, std::fs::Permissions::from_mode(0o600)).await;
    }
    // The vhost must point at the new cert, then reload Nginx.
    hosting::nginx_reload(state).await?;
    Ok(json!({ "issued": true, "method": if zone.is_some() { "dns" } else { "http" }, "why_dns": zone.and(why), "cert": hosting::cert_details(&fullchain).0 }))
}

// ---------------- renewals that would fail ----------------

const TRIES: &str = "ssl_tries";
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Try {
    pub at: i64,
    pub failed: u32,
    pub error: String,
}
pub fn tries(state: &State) -> std::collections::BTreeMap<String, Try> {
    state.db.get_setting(TRIES).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
pub fn tried(state: &State, domain: &str, error: Option<&str>) {
    let mut all = tries(state);
    match error {
        Some(e) => {
            let t = all.entry(domain.into()).or_default();
            *t = Try { at: chrono::Utc::now().timestamp(), failed: t.failed + 1, error: e.chars().take(600).collect() };
        }
        None => { all.remove(domain); }
    }
    if let Ok(s) = serde_json::to_string(&all) {
        let _ = state.db.set_setting(TRIES, &s);
    }
}

pub fn conf_value<'a>(text: &'a str, key: &str) -> &'a str {
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map_or("", |v| v.trim_matches('\''))
}
/// Whether to help now: the renewal is overdue by a day, and the last failure
/// is long enough ago (1, 2, 4, then 7 days).
fn due(next: i64, now: i64, t: Option<&Try>) -> bool {
    next > 0 && now > next + 86_400 && t.is_none_or(|t| now - t.at > 86_000 * [1, 1, 2, 4, 7][(t.failed as usize).min(4)])
}

/// acme.sh renews on its own, but only the way it did last time. Shortly
/// before a renewal the website is made ready for it, and if it still fails
/// the panel asks again with everything it knows.
async fn care(state: &State) -> Res<()> {
    let h = hosting(state)?;
    let now = chrono::Utc::now().timestamp();
    let sites = hosting::all_sites(state)?;
    let root = crate::model::pages::acme_root(state).to_string_lossy().to_string();
    let gates = crate::model::gateway::domains(state);
    for e in std::fs::read_dir(&h.acme_home).into_iter().flatten().flatten() {
        let dir = e.file_name().to_string_lossy().to_string();
        let domain = dir.trim_end_matches("_ecc").to_string();
        let Ok(text) = std::fs::read_to_string(e.path().join(format!("{domain}.conf"))) else { continue };
        let next: i64 = conf_value(&text, "Le_NextRenewTime").parse().unwrap_or(0);
        // Another authority or a check the user chose is left alone.
        if !conf_value(&text, "Le_API").contains("letsencrypt") || next == 0 || now < next - 5 * 86_400 {
            continue;
        }
        let site = sites.iter().find(|s| s.name == domain && s.ssl && s.state == "active");
        let gate = gates.contains(&domain);
        if site.is_none() && !gate {
            continue;
        }
        let _one = hosting::EDIT.lock().await;
        if let Some(s) = site {
            if !s.managed && crate::model::access::owner(state, "site", &s.name).is_some() {
                continue;
            }
            if let Err(e) = prepare(state, &s.name).await {
                eprintln!("ssl: {domain}: {}", e.msg);
                continue;
            }
        }
        set_webroot(state, &domain, &root);
        if due(next, now, tries(state).get(&domain)) {
            let r = match site { Some(s) => issue(state, s).await, None => obtain(state, &domain, &[]).await };
            if site.is_none() { tried(state, &domain, r.as_ref().err().map(|e| e.msg.as_str())); }
            match r {
                Ok(_) => { let _ = state.db.audit("panel", "ssl_issue", &format!("{domain} (overdue renewal)")); }
                Err(e) => eprintln!("ssl: {domain} could not be renewed: {}", e.msg),
            }
        }
    }
    Ok(())
}
pub async fn run(state: State) {
    if state.cfg.hosting.is_none() {
        return;
    }
    tokio::time::sleep(Duration::from_secs(120)).await;
    loop {
        if let Err(e) = care(&state).await {
            eprintln!("ssl: {}", e.msg);
        }
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
    }
}

/// The Cloudflare account was disconnected: acme.sh forgets its token too.
pub fn forget_token(state: &State, token: &str) {
    let Ok(h) = hosting(state) else { return };
    for e in std::fs::read_dir(&h.acme_home).into_iter().flatten().flatten() {
        let dir = e.file_name().to_string_lossy().to_string();
        let file = e.path().join(format!("{}.conf", dir.trim_end_matches("_ecc")));
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        if text.contains(token) {
            let _ = std::fs::write(&file, text.lines().filter(|l| !l.contains(token)).map(|l| format!("{l}\n")).collect::<String>());
        }
    }
}

/// Renewals answer their check from the folder used last time; a site that
/// changed hands is answered from another one.
pub fn set_webroot(state: &State, domain: &str, root: &str) {
    let Ok(h) = hosting(state) else { return };
    for dir in [format!("{domain}_ecc"), domain.to_string()] {
        let path = std::path::Path::new(&h.acme_home).join(dir).join(format!("{domain}.conf"));
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        // DNS checks ("dns_...") and comma lists are left alone.
        let new: String = text
            .lines()
            .map(|l| if l.starts_with("Le_Webroot='/") && !l.contains(',') { format!("Le_Webroot='{root}'\n") } else { format!("{l}\n") })
            .collect();
        if new != text {
            let _ = std::fs::write(&path, new);
        }
    }
}

/// Run acme.sh's normal cron pass. Only certificates that are due for renewal
/// are re-issued, so this is safe to click at any time.
pub async fn renew_all(state: &State) -> Res<String> {
    let h = hosting(state)?;
    let out = crate::model::cmd::run(
        &h.acme_bin,
        &["--cron", "--home", &h.acme_home],
        Duration::from_secs(600),
    )
    .await?;
    Ok(format!("{}{}", out.stdout, out.stderr))
}

/// Create a throw-away self-signed certificate so Nginx can start with an SSL
/// block while the real certificate is being issued.
pub async fn ensure_self_signed(dir: &std::path::Path, domain: &str) -> Res<()> {
    tokio::fs::create_dir_all(dir).await?;
    let key = dir.join("privkey.pem");
    let cert = dir.join("fullchain.pem");
    if key.exists() && cert.exists() {
        return Ok(());
    }
    let out = crate::model::cmd::run(
        "openssl",
        &[
            "req",
            "-x509",
            "-nodes",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-keyout",
            &key.to_string_lossy(),
            "-out",
            &cert.to_string_lossy(),
            "-days",
            "30",
            "-subj",
            &format!("/CN={domain}"),
        ],
        Duration::from_secs(30),
    )
    .await?;
    if !out.success {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("openssl: {}", out.error_text()),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_server_block_answers_checks() {
        let hand = "upstream a {\n    server 127.0.0.1:1;\n}\nserver\n{\n    listen 80;\n    return 301 https://$host$request_uri;\n}\nserver { # main\n    listen 443 ssl;\n}\n";
        let new = insert(hand, "/d/x.conf");
        assert_eq!(new.matches(MARK).count(), 2);
        assert!(new.contains("{\n    include /d/x.conf; # rspanel-acme\n    listen 80;"));
        assert_eq!(insert(&new, "/d/x.conf"), new);
        assert_eq!(new.lines().filter(|l| !l.ends_with(MARK)).map(|l| format!("{l}\n")).collect::<String>(), hand);
    }

    #[test]
    fn reasons_are_told_apart() {
        let s = |a, b| vec![("a.b".to_string(), a, b)];
        assert!(explain(&s(Seen::Right, Seen::Right)).0.is_none());
        assert!(explain(&s(Seen::Right, Seen::Wrong("it is redirected".into()))).0.unwrap().contains("in front of this server"));
        // Behind a router that does not let the server reach itself: try.
        let (why, hint) = explain(&s(Seen::Right, Seen::Nothing("no answer".into())));
        assert!(why.is_none() && hint.contains("port 80"));
        assert!(explain(&s(Seen::Wrong("x".into()), Seen::Nothing("y".into()))).0.is_some());
    }

    #[test]
    fn help_comes_when_it_is_due() {
        let t = |failed, at| Some(Try { failed, at, error: String::new() });
        let day = 86_400;
        assert!(!due(100 * day, 100 * day, None) && due(100 * day, 102 * day, None) && !due(0, 102 * day, None));
        assert!(!due(100 * day, 110 * day, t(3, 107 * day).as_ref()) && due(100 * day, 112 * day, t(3, 107 * day).as_ref()));
        assert_eq!(conf_value("Le_API='https://acme-v02.api.letsencrypt.org/directory'\n", "Le_API"), "https://acme-v02.api.letsencrypt.org/directory");
    }
}
