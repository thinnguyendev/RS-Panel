//! WordPress sites: one-step installation, core version changes and common
//! settings. Uses WP-CLI and the packages published on wordpress.org.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use axum::http::StatusCode;
use rand::Rng;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::cmd;
use crate::model::config::State;
use crate::model::databases;
use crate::model::err::{AppError, Res};
use crate::model::hosting::{self, Site};
use crate::model::isolate;
use crate::model::jobs::{self, sq, Job};
use crate::model::software::{feed, php_versions};

const WP: &str = "/usr/local/lib/rspanel/wp-cli.phar";
const OFFERS: &str = "https://api.wordpress.org/core/version-check/1.7/";

fn valid_version(v: &str) -> bool {
    let p: Vec<&str> = v.split('.').collect();
    (2..=3).contains(&p.len()) && p.iter().all(|x| !x.is_empty() && x.len() <= 3 && x.chars().all(|c| c.is_ascii_digit()))
}
fn key(v: &str) -> Vec<u32> {
    v.split('.').filter_map(|p| p.parse().ok()).collect()
}

/// Value of `$name = '…';` in version.php.
fn php_var(text: &str, name: &str) -> Option<String> {
    let l = text.lines().map(str::trim).find(|l| l.strip_prefix(name).is_some_and(|r| r.trim_start().starts_with('=')))?;
    l.split(['\'', '"']).nth(1).map(str::to_string)
}
/// Value of `define( 'KEY', value );` in wp-config.php.
fn define(text: &str, key: &str) -> Option<String> {
    text.lines().map(str::trim).filter(|l| l.starts_with("define")).find_map(|l| {
        let args = l.split_once('(')?.1.trim();
        let rest = args.strip_prefix(&format!("'{key}'")).or_else(|| args.strip_prefix(&format!("\"{key}\"")))?;
        let v = rest.trim_start().strip_prefix(',')?.trim();
        let v = &v[..v.rfind(')')?];
        Some(v.trim().trim_matches(['\'', '"']).to_string())
    })
}

/// The folder may belong to a sub account, so what is in it is not trusted.
fn read(root: &str, file: &str) -> Option<String> {
    crate::model::files::read_text(&Path::new(root).join(file), 1 << 20)
}
pub fn core_version(root: &str) -> Option<String> {
    php_var(&read(root, "wp-includes/version.php")?, "$wp_version")
}

async fn offers(state: &State) -> Vec<(String, String)> {
    let v = feed(state, OFFERS).await;
    let mut out: Vec<(String, String)> = Vec::new();
    for o in v["offers"].as_array().into_iter().flatten() {
        if let (Some(ver), Some(php)) = (o["version"].as_str(), o["php_version"].as_str()) {
            if valid_version(ver) && !out.iter().any(|x| x.0 == ver) {
                out.push((ver.into(), php.into()));
            }
        }
    }
    out
}

pub async fn list(state: &State) -> Res<Value> {
    let versions = offers(state).await;
    let latest = versions.first().map(|v| v.0.clone());
    let mut sites = Vec::new();
    let hosting_on = state.cfg.hosting.as_ref().is_some_and(|h| Path::new(&h.nginx_bin).exists());
    if hosting_on {
        for s in hosting::list_sites(state).await? {
            let Some(v) = core_version(&s.root) else { continue };
            let cfg = read(&s.root, "wp-config.php").unwrap_or_default();
            sites.push(json!({ "site": s.name, "root": s.root, "version": v, "update": latest.as_ref().filter(|l| key(l) > key(&v)), "database": define(&cfg, "DB_NAME"), "php": s.php_version, "ssl": s.ssl }));
        }
    }
    let tr = match &latest { Some(l) => feed(state, &format!("https://api.wordpress.org/translations/core/1.0/?version={l}")).await, None => Value::Null };
    let languages: Vec<Value> = tr["translations"].as_array().into_iter().flatten().map(|t| json!([t["language"], t["native_name"]])).collect();
    let sql = databases::list(state).await.map(|d| d["mysql"]["available"] == true).unwrap_or(false);
    Ok(json!({
        "sites": sites, "languages": languages,
        "versions": versions.iter().map(|(v, p)| json!({ "version": v, "php": p })).collect::<Vec<_>>(),
        "php": php_versions().into_iter().map(|p| json!({ "id": p.0, "label": p.1 })).collect::<Vec<_>>(),
        "ready": { "websites": hosting_on, "database": sql },
    }))
}

/// Shell that defines `wp`. WP-CLI runs the code of the website, so it uses the
/// Linux user the website belongs to: the web user, or that of the sub account
/// with the same limits as the PHP of its websites.
fn wp_shell(state: &State, bin: &str, root: &str, owner: Option<i64>) -> String {
    let (user, cache, limits) = match owner {
        Some(id) => {
            let user = isolate::os_user(id);
            let cache = format!("/var/cache/rspanel-wp-{user}");
            let limits = format!("-d disable_functions={} -d ffi.enable=0 -d open_basedir={} -d sys_temp_dir={cache}", isolate::NO_FUNCS, sq(&format!("{}/:{cache}/:{WP}", root.trim_end_matches('/'))));
            (user, cache, limits)
        }
        None => (state.cfg.hosting.as_ref().map(|h| h.web_user.clone()).unwrap_or_else(|| "www-data".into()), "/var/cache/rspanel-wp".into(), "-d disable_functions= -d open_basedir=".into()),
    };
    format!(
        "U={u}\nROOT={r}\nCACHE={cache}\n\
         if [ ! -s {WP} ] || [ -n \"$(find {WP} -mtime +30)\" ]; then\n\
         echo 'Getting WP-CLI'; mkdir -p \"$(dirname {WP})\"; b=https://raw.githubusercontent.com/wp-cli/builds/gh-pages/phar/wp-cli.phar\n\
         if curl -fsSL --retry 3 \"$b\" -o {WP}.new && [ \"$(sha512sum {WP}.new | cut -d' ' -f1)\" = \"$(curl -fsSL --retry 3 \"$b.sha512\" | cut -d' ' -f1)\" ]; then chmod 644 {WP}.new; mv {WP}.new {WP}; else rm -f {WP}.new; [ -s {WP} ] || {{ echo 'WP-CLI could not be downloaded'; exit 1; }}; fi\nfi\n\
         install -d -o \"$U\" -m 750 \"$CACHE\"\n\
         wp() {{ (cd \"$ROOT\" && exec runuser -u \"$U\" -- env HOME=\"$CACHE\" WP_CLI_CACHE_DIR=\"$CACHE\" WP_CLI_PHP_ARGS= {b} {limits} -d memory_limit=512M -d display_errors=stderr -d error_reporting=4437 {WP} --path=\"$ROOT\" --no-color \"$@\"); }}\n",
        u = sq(&user), r = sq(root), b = sq(bin),
    )
}

#[derive(Deserialize)]
pub struct CreateReq {
    pub domain: String,
    #[serde(default)]
    pub www: bool,
    pub php: String,
    pub version: String,
    #[serde(default)]
    pub locale: String,
    pub title: String,
    pub admin: String,
    pub password: String,
    pub email: String,
    #[serde(default)]
    pub ssl: bool,
    /// Create missing address records at Cloudflare first.
    #[serde(default)]
    pub dns: bool,
    #[serde(default)]
    pub dns_proxied: bool,
}

fn random(n: usize) -> String {
    let mut r = rand::thread_rng();
    (0..n).map(|_| r.sample(rand::distributions::Alphanumeric) as char).collect()
}

fn check(r: &CreateReq) -> Res<()> {
    let plain = |s: &str, max: usize| !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control);
    if !valid_version(&r.version) {
        return Err(AppError::bad("invalid WordPress version"));
    }
    if !(r.locale.is_empty() || r.locale.len() <= 20 && r.locale.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
        return Err(AppError::bad("invalid language"));
    }
    if !plain(&r.title, 200) {
        return Err(AppError::bad("enter a site title"));
    }
    if r.admin.len() < 3 || r.admin.len() > 60 || !r.admin.chars().all(|c| c.is_ascii_alphanumeric() || "_-.@".contains(c)) || r.admin.starts_with('-') {
        return Err(AppError::bad("the administrator name needs 3 to 60 letters, digits or _ - . @"));
    }
    if r.password.len() < 10 || !plain(&r.password, 200) {
        return Err(AppError::bad("the password needs at least 10 characters"));
    }
    if !plain(&r.email, 200) || !r.email.contains('@') || r.email.contains(char::is_whitespace) || r.email.starts_with('-') {
        return Err(AppError::bad("enter a valid email address"));
    }
    Ok(())
}

pub async fn create(state: &State, admin: &str, r: &CreateReq) -> Res<Value> {
    check(r)?;
    let h = state.cfg.hosting.as_ref().filter(|h| Path::new(&h.nginx_bin).exists()).ok_or_else(|| AppError::bad("install Nginx first"))?;
    let bin = php_versions().into_iter().find(|p| p.0 == r.php).ok_or_else(|| AppError::bad("this PHP version is not installed"))?;
    if let Some((_, need)) = offers(state).await.iter().find(|o| o.0 == r.version) {
        if key(&bin.1) < key(need) {
            return Err(AppError::bad(format!("WordPress {} needs PHP {need} or newer", r.version)));
        }
    }
    let domain = r.domain.trim().to_lowercase();
    if !hosting::valid_domain(&domain) {
        return Err(AppError::bad("invalid domain"));
    }
    if hosting::list_sites(state).await?.iter().any(|s| s.name == domain || s.aliases.contains(&domain)) {
        return Err(AppError::bad("a site with this domain already exists"));
    }
    let root = format!("{}/{domain}", h.sites_root);
    if std::fs::read_dir(&root).is_ok_and(|mut d| d.next().is_some()) {
        return Err(AppError::bad(format!("the folder {root} already exists and is not empty")));
    }

    // Database first: it fails early when the server is not reachable.
    let slug: String = domain.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(16).collect();
    let db = format!("wp_{slug}_{}", random(5).to_lowercase());
    let pw = random(28);
    databases::create(state, databases::CreateDbReq { name: db.clone(), user: db.clone(), password: pw.clone() }).await?;

    let site: Site = serde_json::from_value(json!({
        "name": domain, "aliases": if r.www { vec![format!("www.{domain}")] } else { vec![] },
        "kind": "php", "root": root, "php_version": r.php, "ssl": r.ssl,
    }))?;
    let made = async {
        let s = hosting::create_site(state, site, true).await?;
        // The placeholder page would be served instead of WordPress.
        let _ = tokio::fs::remove_file(format!("{root}/index.html")).await;
        hosting::nginx_reload(state).await?;
        Ok::<Site, AppError>(s)
    }
    .await;
    let mut site = match made {
        Ok(s) => s,
        Err(e) => {
            let _ = hosting::delete_site(state, &domain, false).await;
            // Only the placeholder is in there; a folder with anything else stays.
            let _ = tokio::fs::remove_file(format!("{root}/index.html")).await;
            let _ = tokio::fs::remove_dir(&root).await;
            drop_database(state, &db).await;
            return Err(e);
        }
    };
    let dns = if r.dns { crate::view::hosting_api::records_for(state, admin, &site.name, &site.aliases, r.dns_proxied).await? } else { vec![] };
    if r.ssl && dns.iter().any(|d| d["result"] == "created") {
        // The name servers need a moment before the certificate check can pass.
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    // Without a certificate visitors would only see a warning, so fall back to HTTP.
    let mut warning = None;
    if r.ssl {
        if let Err(e) = crate::model::ssl::issue(state, &site).await {
            warning = Some(format!("No certificate could be issued, so the site uses HTTP for now: {}", e.msg.lines().last().unwrap_or("")));
            site.ssl = false;
            site = hosting::update_site(state, &domain, site).await?;
        }
        hosting::nginx_reload(state).await?;
    }

    let url = format!("{}://{domain}", if site.ssl { "https" } else { "http" });
    let locale = if r.locale.is_empty() { "en_US" } else { &r.locale };
    let cfg = state.cfg.mysql.as_ref();
    let (mu, mp) = cfg.map(|c| (c.user.as_str(), c.password.as_str())).unwrap_or(("root", ""));
    let script = format!(
        "set -e\n{wp}\n\
         undo() {{ code=$?; [ $code = 0 ] && return; echo 'Installation failed. Removing the new database and files; the website itself is kept.'; find \"$ROOT\" -mindepth 1 -maxdepth 1 ! -name .well-known -exec rm -rf {{}} +; MYSQL_PWD={mp} mysql -u {mu} -e {drop} || true; }}\n\
         trap undo EXIT\n\
         chown \"$U\": \"$ROOT\"\n\
         L={l}\n\
         if ! wp core download --version={v} --locale=\"$L\"; then\n\
         [ \"$L\" != en_US ] || exit 1\n\
         echo 'There is no package in this language yet: using the English one with a language pack'\n\
         L=en_US; wp core download --version={v} --locale=en_US --force\nfi\n\
         printf '%s\\n' {pw} | wp config create --dbname={db} --dbuser={db} --prompt=dbpass --locale=\"$L\" >/dev/null\necho 'Created wp-config.php'\n\
         wp config set DISALLOW_FILE_EDIT true --raw\n\
         chmod 640 \"$ROOT/wp-config.php\"\n\
         printf '%s\\n' {apw} | wp core install --url={url} --title={title} --admin_user={a} --admin_email={e} --skip-email --prompt=admin_password >/dev/null\n\
         wp rewrite structure '/%postname%/' >/dev/null\n\
         [ \"$L\" = {l} ] || wp language core install {l} --activate || echo 'The language pack was not installed'\n\
         wp core verify-checksums --version={v} --locale=\"$L\" || echo 'Checksums are not published for this translation'\n\
         echo {msg}\n",
        wp = wp_shell(state, &bin.2, &root, None), v = r.version, l = sq(locale), pw = sq(&pw), db = sq(&db),
        apw = sq(&r.password), url = sq(&url), title = sq(r.title.trim()), a = sq(&r.admin), e = sq(r.email.trim()),
        mu = sq(mu), mp = sq(mp), drop = sq(&format!("DROP DATABASE IF EXISTS `{db}`; DROP USER IF EXISTS '{db}'@'localhost'")),
        msg = sq(&format!("WordPress is ready: {url}/wp-admin/")),
    );
    let job = jobs::start(state, "wordpress", &format!("Install WordPress on {domain}"), admin, &script).await?;
    Ok(json!({ "job": job, "site": domain, "url": url, "warning": warning, "dns": dns }))
}

async fn drop_database(state: &State, db: &str) {
    let _ = databases::drop_db(state, db).await;
    let _ = databases::drop_user(state, "mysql", db, "localhost").await;
}

struct Install {
    root: String,
    bin: String,
    version: String,
    config: String,
    /// The sub account this website belongs to.
    owner: Option<i64>,
}
async fn find(state: &State, name: &str) -> Res<Install> {
    let missing = || AppError::new(StatusCode::NOT_FOUND, "WordPress was not found on this site");
    let s = hosting::list_sites(state).await?.into_iter().find(|s| s.name == name).ok_or_else(missing)?;
    let version = core_version(&s.root).ok_or_else(missing)?;
    let php = php_versions();
    let bin = php.iter().find(|p| p.0 == s.php_version).or(php.first()).ok_or_else(|| AppError::bad("PHP is not installed"))?.2.clone();
    let config = read(&s.root, "wp-config.php").unwrap_or_default();
    let owner = crate::model::access::owner(state, "site", &s.name).map(|o| o.0);
    if let Some(id) = owner {
        isolate::ensure_user(state, id).await?;
    }
    Ok(Install { root: s.root, bin, version, config, owner })
}

pub async fn set_version(state: &State, admin: &str, name: &str, version: &str) -> Res<Job> {
    let i = find(state, name).await?;
    if !valid_version(version) || !offers(state).await.iter().any(|o| o.0 == version) {
        return Err(AppError::bad("choose a version from the list"));
    }
    // Set only when the installed package is a translated one.
    let text = read(&i.root, "wp-includes/version.php").unwrap_or_default();
    let lang = php_var(&text, "$wp_local_package").filter(|l| l.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    let relang = lang.map_or("wp language core update || true".to_string(), |l| format!("wp language core install {l} --activate || true"));
    let db = define(&i.config, "DB_NAME").filter(|d| databases::valid_db_name(d)).ok_or_else(|| AppError::bad("the database name was not found in wp-config.php"))?;
    let saved = databases::backup(state, &db).await?;
    let script = format!(
        "set -e\n{wp}\necho {msg}\necho 'Current version: '{cur}\nif ! wp core update --version={version} --force; then\necho 'Trying the English package with language packs'\nwp core update --version={version} --force --locale=en_US\n{relang}\nfi\nwp core update-db\nwp core version\n",
        wp = wp_shell(state, &i.bin, &i.root, i.owner), cur = sq(&i.version),
        msg = sq(&format!("Saved a copy of the database: {}", saved["file"].as_str().unwrap_or(""))),
    );
    jobs::start(state, "wordpress", &format!("WordPress {version} on {name}"), admin, &script).await
}

/// (constant, label, is a yes/no value)
const CONSTANTS: &[(&str, &str, bool)] = &[
    ("WP_MEMORY_LIMIT", "Memory limit", false),
    ("WP_DEBUG", "Debug mode", true),
    ("DISALLOW_FILE_EDIT", "Block the theme and plugin editor", true),
    ("DISABLE_WP_CRON", "Turn off the built-in scheduler", true),
    ("FORCE_SSL_ADMIN", "Require HTTPS for the dashboard", true),
];
const AUTO: &str = "WP_AUTO_UPDATE_CORE";

async fn wp_run(state: &State, i: &Install, body: &str) -> Res<String> {
    let script = format!("set -e\n{}\n{body}", wp_shell(state, &i.bin, &i.root, i.owner));
    let o = cmd::outside(&["/bin/sh", "-s"], Some(&script), Duration::from_secs(90)).await?;
    if o.success { Ok(o.stdout) } else { Err(AppError::new(StatusCode::BAD_GATEWAY, format!("WordPress: {}", o.error_text()))) }
}

pub async fn settings_get(state: &State, name: &str) -> Res<Value> {
    let i = find(state, name).await?;
    let url = wp_run(state, &i, "wp option get home --skip-plugins --skip-themes").await?;
    let mut v = json!({ "url": url.lines().last().unwrap_or("").trim(), AUTO: define(&i.config, AUTO).unwrap_or_default() });
    for (k, _, _) in CONSTANTS {
        v[*k] = json!(define(&i.config, k).unwrap_or_default());
    }
    Ok(json!({ "values": v, "fields": CONSTANTS.iter().map(|c| json!({ "key": c.0, "label": c.1, "flag": c.2 })).collect::<Vec<_>>() }))
}

pub async fn settings_put(state: &State, name: &str, r: &HashMap<String, String>) -> Res<()> {
    let i = find(state, name).await?;
    let mut s = String::new();
    let set = |k: &str, v: &str, raw: bool| format!("wp config set {k} {} --type=constant{}\n", sq(v), if raw { " --raw" } else { "" });
    let mut put = |k: &str, raw: bool, ok: &dyn Fn(&str) -> bool| -> Res<()> {
        let Some(v) = r.get(k).map(|v| v.trim()) else { return Ok(()) };
        let old = define(&i.config, k).unwrap_or_default();
        if v == old {
            return Ok(());
        }
        if v.is_empty() {
            s += &format!("wp config delete {k} --type=constant\n");
        } else if ok(v) {
            s += &set(k, v, raw);
        } else {
            return Err(AppError::bad(format!("{k}: “{v}” is not a valid value")));
        }
        Ok(())
    };
    let size = |v: &str| v.len() <= 6 && v.ends_with(['M', 'G']) && v[..v.len() - 1].parse::<u32>().is_ok();
    for (k, _, flag) in CONSTANTS {
        if *flag { put(k, true, &|v| v == "true" || v == "false")?; } else { put(k, false, &size)?; }
    }
    let auto = r.get(AUTO).map(String::as_str).unwrap_or("");
    put(AUTO, auto != "minor", &|v| ["true", "false", "minor"].contains(&v))?;
    if let Some(u) = r.get("url").map(|u| u.trim().trim_end_matches('/')).filter(|u| !u.is_empty()) {
        let host = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).unwrap_or("");
        if !hosting::valid_domain(host.split('/').next().unwrap_or("")) || !u.chars().all(|c| c.is_ascii_alphanumeric() || ":/.-_~".contains(c)) {
            return Err(AppError::bad("the site address must look like https://example.com"));
        }
        s += &format!("[ \"$(wp option get home --skip-plugins --skip-themes)\" = {u} ] || {{ wp option update home {u} --skip-plugins --skip-themes; wp option update siteurl {u} --skip-plugins --skip-themes; }}\n", u = sq(u));
    }
    if !s.is_empty() {
        wp_run(state, &i, &s).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_php_files() {
        assert_eq!(php_var("<?php\n$wp_version_x = 'no';\n$wp_version = '7.2';\n", "$wp_version").as_deref(), Some("7.2"));
        let c = "define( 'DB_NAME', 'wp_a' );\ndefine('WP_DEBUG', false); \n// define('X', 1);\ndefine( \"WP_MEMORY_LIMIT\", '256M' );";
        assert_eq!(define(c, "DB_NAME").as_deref(), Some("wp_a"));
        assert_eq!(define(c, "WP_DEBUG").as_deref(), Some("false"));
        assert_eq!(define(c, "WP_MEMORY_LIMIT").as_deref(), Some("256M"));
        assert_eq!(define(c, "X"), None);
        assert!(valid_version("7.2") && valid_version("6.8.13") && !valid_version("7") && !valid_version("7.2;id") && !valid_version("7.2-RC1"));
    }
}
