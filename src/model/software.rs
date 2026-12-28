//! Software manager: installs, upgrades, downgrades, configures and removes
//! server software from each vendor's own package repository.
//!
//! Every change to packages is a background job. The catalogue is fixed:
//! request values only select from it, or are validated and quoted.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::cmd;
use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::jobs::{self, sq, Job};

const T: Duration = Duration::from_secs(30);
const LIB: &str = include_str!("software.sh");

// ---------------- vendor feeds ----------------

static FEEDS: Mutex<Option<HashMap<String, (Instant, Value)>>> = Mutex::new(None);

/// Fetch a public JSON document, cached for six hours. Failures are cached
/// briefly so an unreachable vendor cannot slow every page load down.
pub async fn feed(state: &State, url: &str) -> Value {
    if let Some((at, v)) = FEEDS.lock().unwrap().as_ref().and_then(|m| m.get(url)) {
        if at.elapsed() < Duration::from_secs(if v.is_null() { 120 } else { 6 * 3600 }) {
            return v.clone();
        }
    }
    let got = async {
        let r = state.http.get(url).header("User-Agent", "rspanel").timeout(Duration::from_secs(8)).send().await.ok()?;
        r.error_for_status().ok()?.json::<Value>().await.ok()
    };
    let v = got.await.unwrap_or(Value::Null);
    FEEDS.lock().unwrap().get_or_insert_with(HashMap::new).insert(url.into(), (Instant::now(), v.clone()));
    v
}

// ---------------- catalogue ----------------

pub struct Product {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub vendor: &'static str,
    /// Several series can be installed side by side (PHP, PostgreSQL).
    pub multi: bool,
    /// Holds user data: only safe version changes are offered, after a dump.
    pub data: bool,
}

pub const PRODUCTS: &[Product] = &[
    Product { id: "nginx", name: "Nginx", about: "Web server and reverse proxy. Used by the Websites page.", vendor: "nginx.org", multi: false, data: false },
    Product { id: "apache", name: "Apache", about: "Web server with .htaccess support.", vendor: "your distribution", multi: false, data: false },
    Product { id: "php", name: "PHP", about: "PHP-FPM with common extensions. Versions run side by side.", vendor: "deb.sury.org", multi: true, data: false },
    Product { id: "mariadb", name: "MariaDB", about: "SQL database, compatible with MySQL.", vendor: "mariadb.org", multi: false, data: true },
    Product { id: "mysql", name: "MySQL", about: "SQL database by Oracle.", vendor: "mysql.com", multi: false, data: true },
    Product { id: "postgresql", name: "PostgreSQL", about: "SQL database. Versions run side by side on their own ports.", vendor: "postgresql.org", multi: true, data: true },
    Product { id: "redis", name: "Redis", about: "In-memory cache and data store.", vendor: "redis.io", multi: false, data: true },
    Product { id: "docker", name: "Docker", about: "Containers, with Compose and Buildx.", vendor: "docker.com", multi: false, data: false },
];

pub fn product(id: &str) -> Res<&'static Product> {
    PRODUCTS.iter().find(|p| p.id == id).ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "unknown software"))
}

fn valid_series(s: &str) -> bool {
    !s.is_empty() && s.len() <= 12 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') && s.starts_with(|c: char| c.is_ascii_alphanumeric())
}
fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 80 && v.starts_with(|c: char| c.is_ascii_digit()) && v.chars().all(|c| c.is_ascii_alphanumeric() || ".+-~:".contains(c))
}
/// "11.4" -> [11, 4]; used to order series.
fn nums(s: &str) -> Vec<u32> {
    s.split(['.', '-']).map_while(|p| p.parse().ok()).collect()
}
/// "1:11.4.5+maria~ubu2404" -> "11.4.5"
pub fn upstream(v: &str) -> &str {
    let v = v.split_once(':').map_or(v, |x| x.1);
    let end = v.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(v.len());
    v[..end].trim_end_matches('.')
}
fn major_minor(v: &str) -> String {
    upstream(v).split('.').take(2).collect::<Vec<_>>().join(".")
}

/// Debian package whose version stands for the product.
fn package(id: &str, series: &str) -> String {
    match id {
        "nginx" => "nginx".into(),
        "apache" => "apache2".into(),
        "php" => format!("php{series}-fpm"),
        "mariadb" => "mariadb-server".into(),
        "mysql" => "mysql-community-server".into(),
        "postgresql" => format!("postgresql-{series}"),
        "redis" => "redis-server".into(),
        _ => "docker-ce".into(),
    }
}
fn unit(id: &str, series: &str) -> String {
    match id {
        "apache" => "apache2".into(),
        "php" => format!("php{series}-fpm"),
        "postgresql" => format!("postgresql@{series}-main"),
        "redis" => "redis-server".into(),
        other => other.into(),
    }
}

struct Os {
    id: String,
    codename: String,
    name: String,
    arch: &'static str,
}
fn os() -> Os {
    let text = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").trim_matches('"').to_string();
    Os {
        id: get("ID"),
        codename: get("VERSION_CODENAME"),
        name: get("PRETTY_NAME"),
        arch: match std::env::consts::ARCH { "x86_64" => "amd64", "aarch64" => "arm64", a => a },
    }
}

/// Series a product can be installed in, newest first: (id, label).
async fn series(state: &State, id: &str) -> Vec<(String, String)> {
    let plain = |v: Vec<String>| v.into_iter().map(|s| (s.clone(), s)).collect::<Vec<_>>();
    let or = |v: Vec<(String, String)>, d: &[&str]| if v.is_empty() { plain(d.iter().map(|s| s.to_string()).collect()) } else { v };
    match id {
        "nginx" => vec![("stable".into(), "Stable".into()), ("mainline".into(), "Mainline (newest features)".into())],
        "mysql" => vec![("9.7-lts".into(), "9.7 LTS".into()), ("8.4-lts".into(), "8.4 LTS".into())],
        "php" => {
            let v = feed(state, "https://www.php.net/releases/active.php").await;
            let mut all: Vec<String> = v.as_object().into_iter().flatten().filter_map(|(_, b)| b.as_object()).flat_map(|b| b.keys().cloned()).filter(|s| valid_series(s)).collect();
            all.sort_by_key(|s| std::cmp::Reverse(nums(s)));
            let mut out = or(plain(all), &["8.5", "8.4", "8.3", "8.2"]);
            for old in ["8.1", "8.0", "7.4"] {
                if !out.iter().any(|(s, _)| s == old) {
                    out.push((old.into(), format!("{old} (no longer supported)")));
                }
            }
            out
        }
        "mariadb" => {
            let v = feed(state, "https://downloads.mariadb.org/rest-api/mariadb/").await;
            let mut all: Vec<(String, String)> = v["major_releases"].as_array().into_iter().flatten()
                .filter(|r| r["release_status"] == "Stable")
                .filter_map(|r| {
                    let id = r["release_id"].as_str().filter(|s| valid_series(s))?;
                    let lts = r["release_support_type"] == "Long Term Support" || r["release_support_type"] == "LongTermSupport";
                    Some((id.into(), format!("{id}{}", if lts { " LTS" } else { " (short-term)" })))
                })
                .collect();
            all.sort_by_key(|s| (!s.1.ends_with("LTS"), std::cmp::Reverse(nums(&s.0))));
            or(all, &["11.8", "11.4", "10.11"])
        }
        "postgresql" => {
            let v = feed(state, "https://www.postgresql.org/versions.json").await;
            let mut all: Vec<String> = v.as_array().into_iter().flatten().filter(|r| r["supported"] == true).filter_map(|r| r["major"].as_str()).filter(|s| valid_series(s)).map(str::to_string).collect();
            all.sort_by_key(|s| std::cmp::Reverse(nums(s)));
            or(plain(all), &["18", "17", "16", "15"])
        }
        _ => vec![],
    }
}

/// Shell call that sets up the vendor repository.
fn repo(id: &str, series: &str, os: &Os) -> String {
    let deb = if os.id == "debian" { "debian" } else { "ubuntu" };
    let c = &os.codename;
    let (key, uri, suite, comps, fpr) = match id {
        "nginx" => {
            let ch = if series == "mainline" { "mainline/" } else { "" };
            ("https://nginx.org/keys/nginx_signing.key", format!("https://nginx.org/packages/{ch}{deb}"), c.clone(), "nginx".to_string(), "")
        }
        // The PHP maintainer's archive for Debian and Ubuntu, linked from php.net.
        "php" if deb == "debian" => ("https://packages.sury.org/php/apt.gpg", "https://packages.sury.org/php/".into(), c.clone(), "main".into(), ""),
        "php" => (
            "https://keyserver.ubuntu.com/pks/lookup?op=get&options=mr&search=0xB8DC7E53946656EFBCE4C1DD71DAEAAB4AD4CAB6",
            "https://ppa.launchpadcontent.net/ondrej/php/ubuntu".into(), c.clone(), "main".into(), "B8DC7E53946656EFBCE4C1DD71DAEAAB4AD4CAB6",
        ),
        "mariadb" => ("https://mariadb.org/mariadb_release_signing_key.pgp", format!("https://deb.mariadb.org/{series}/{deb}"), c.clone(), "main".into(), ""),
        "mysql" => ("https://repo.mysql.com/RPM-GPG-KEY-mysql-2025", format!("https://repo.mysql.com/apt/{deb}"), c.clone(), format!("mysql-{series}"), ""),
        "postgresql" => ("https://www.postgresql.org/media/keys/ACCC4CF8.asc", "https://apt.postgresql.org/pub/repos/apt".into(), format!("{c}-pgdg"), "main".into(), ""),
        "redis" => ("https://packages.redis.io/keys/deb", "https://packages.redis.io/deb".into(), c.clone(), "main".into(), "7D18B3118601AE8E7164060C1DAFBC586C45B649"),
        "docker" => return format!("add_repo docker https://download.docker.com/linux/{deb}/gpg https://download.docker.com/linux/{deb} {} stable", sq(c)),
        _ => return String::new(),
    };
    format!("add_repo {id} {} {} {} {} {fpr}", sq(key), sq(&uri), sq(&suite), sq(&comps))
}

// ---------------- state ----------------

#[derive(Default, Clone, Debug)]
struct Pkg {
    installed: String,
    candidate: String,
    origin: String,
}

/// Parse `apt-cache policy`: installed and candidate versions and where the
/// installed one came from.
fn parse_policy(text: &str) -> HashMap<String, Pkg> {
    let mut out: HashMap<String, Pkg> = HashMap::new();
    let mut name = String::new();
    let mut in_installed = false;
    for line in text.lines() {
        if !line.starts_with(' ') {
            name = line.trim_end_matches(':').to_string();
            out.insert(name.clone(), Pkg::default());
            in_installed = false;
            continue;
        }
        let Some(p) = out.get_mut(&name) else { continue };
        let t = line.trim();
        let val = |v: &str| if v.trim() == "(none)" { String::new() } else { v.trim().to_string() };
        if let Some(v) = t.strip_prefix("Installed:") {
            p.installed = val(v);
        } else if let Some(v) = t.strip_prefix("Candidate:") {
            p.candidate = val(v);
        } else if t.starts_with("*** ") {
            in_installed = true;
        } else if in_installed && p.origin.is_empty() {
            // "500 https://host/path suite/comp arch Packages"; a version line ends the block.
            let mut it = t.split_whitespace();
            match (it.next(), it.next()) {
                (Some(n), Some(u)) if n.parse::<i32>().is_ok() && u.contains("://") => {
                    p.origin = u.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("").to_string();
                }
                (Some(n), _) if n.parse::<i32>().is_ok() => {}
                _ => in_installed = false,
            }
        }
    }
    out
}

/// Name of the vendor behind an apt host.
fn vendor(host: &str) -> &str {
    match host {
        "" => "local package",
        h if h.ends_with("ubuntu.com") => "Ubuntu",
        h if h.ends_with("debian.org") => "Debian",
        "ppa.launchpadcontent.net" | "packages.sury.org" => "deb.sury.org",
        "deb.mariadb.org" => "mariadb.org",
        "apt.postgresql.org" => "postgresql.org",
        "packages.redis.io" => "redis.io",
        "repo.mysql.com" => "mysql.com",
        "download.docker.com" => "docker.com",
        h => h,
    }
}

/// Where installed packages came from: "Ubuntu", "Debian" or a vendor.
pub async fn origins(names: &[String]) -> HashMap<String, String> {
    if names.is_empty() {
        return HashMap::new();
    }
    let args: Vec<&str> = std::iter::once("policy").chain(names.iter().map(String::as_str)).collect();
    let text = cmd::run("apt-cache", &args, T).await.map(|o| o.stdout).unwrap_or_default();
    parse_policy(&text).into_iter().map(|(k, p)| (k, vendor(&p.origin).to_string())).collect()
}

async fn units(names: &[String]) -> HashMap<String, (bool, bool)> {
    let mut args = vec!["show", "--property=Id,ActiveState,UnitFileState"];
    args.extend(names.iter().map(String::as_str));
    let text = cmd::run("systemctl", &args, T).await.map(|o| o.stdout).unwrap_or_default();
    text.split("\n\n")
        .filter_map(|b| {
            let get = |k: &str| b.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("");
            let id = get("Id=").trim_end_matches(".service");
            (!id.is_empty()).then(|| (id.to_string(), (get("ActiveState=") == "active", ["enabled", "generated"].iter().any(|s| get("UnitFileState=").starts_with(s)))))
        })
        .collect()
}

/// Installed versioned packages such as php8.3-fpm or postgresql-17.
fn side_by_side(id: &str) -> Vec<String> {
    let dir = match id { "php" => "/etc/php", "postgresql" => "/usr/lib/postgresql", _ => return vec![] };
    let mut v: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|s| !nums(s).is_empty() && valid_series(s))
        .collect();
    v.sort_by_key(|s| std::cmp::Reverse(nums(s)));
    v
}

/// Software built outside apt (aaPanel layout): (id, series, binary, unit).
fn foreign() -> Vec<(&'static str, String, String, String)> {
    let mut v = Vec::new();
    if Path::new("/www/server/nginx/sbin/nginx").exists() {
        v.push(("nginx", String::new(), "/www/server/nginx/sbin/nginx".into(), "nginx".into()));
    }
    if Path::new("/www/server/apache/bin/httpd").exists() {
        v.push(("apache", String::new(), "/www/server/apache/bin/httpd".into(), "httpd".into()));
    }
    for (code, series) in aapanel_php() {
        v.push(("php", series, format!("/www/server/php/{code}/bin/php"), format!("php-fpm-{code}")));
    }
    v
}
fn aapanel_php() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = std::fs::read_dir("/www/server/php").into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|c| c.len() == 2 && c.chars().all(|x| x.is_ascii_digit()) && Path::new(&format!("/www/server/php/{c}/bin/php")).exists())
        .map(|c| (c.clone(), format!("{}.{}", &c[..1], &c[1..])))
        .collect();
    v.sort();
    v.reverse();
    v
}

/// PHP versions a website can use, newest first: (site code, label, CLI binary, FPM socket).
pub fn php_versions() -> Vec<(String, String, String, String)> {
    let mut v: Vec<_> = aapanel_php().into_iter()
        .map(|(c, s)| (c.clone(), s, format!("/www/server/php/{c}/bin/php"), format!("/tmp/php-cgi-{c}.sock")))
        .collect();
    for s in side_by_side("php") {
        let code = s.replace('.', "");
        let bin = format!("/usr/bin/php{s}");
        if Path::new(&format!("/etc/php/{s}/fpm/pool.d/rspanel.conf")).exists() && Path::new(&bin).exists() && !v.iter().any(|x| x.0 == code) {
            v.push((code.clone(), s, bin, format!("/run/php/rspanel-{code}.sock")));
        }
    }
    v.sort_by_key(|x| std::cmp::Reverse(nums(&x.1)));
    v
}

pub async fn list(state: &State) -> Res<Value> {
    let os = os();
    let supported = Path::new("/usr/bin/apt-get").exists() && matches!(os.id.as_str(), "ubuntu" | "debian") && !os.codename.is_empty();
    let foreign = foreign();
    let mut wanted: Vec<(usize, String, String, String)> = Vec::new(); // product index, series, package, unit
    for (i, p) in PRODUCTS.iter().enumerate() {
        if p.multi {
            wanted.extend(side_by_side(p.id).into_iter().map(|s| { let (k, u) = (package(p.id, &s), unit(p.id, &s)); (i, s, k, u) }));
        } else {
            wanted.push((i, String::new(), package(p.id, ""), unit(p.id, "")));
            if p.id == "docker" {
                wanted.push((i, String::new(), "docker.io".into(), "docker".into()));
            }
            if p.id == "mysql" {
                // The distribution splits it per series; the newest installed one is enough.
                for s in ["8.4", "8.0"] {
                    wanted.push((i, String::new(), format!("mysql-server-{s}"), "mysql".into()));
                }
            }
        }
    }
    let mut args = vec!["policy".to_string()];
    args.extend(wanted.iter().map(|w| w.2.clone()));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut names: Vec<String> = wanted.iter().map(|w| w.3.clone()).chain(foreign.iter().map(|f| f.3.clone())).collect();
    names.sort();
    names.dedup();
    let all_series = futures_util::future::join_all(PRODUCTS.iter().map(|p| series(state, p.id)));
    let (policy, held, unit_state, all_series) = tokio::join!(
        async { if supported { cmd::run("apt-cache", &refs, T).await.map(|o| parse_policy(&o.stdout)).unwrap_or_default() } else { HashMap::new() } },
        async { if supported { cmd::run("apt-mark", &["showhold"], T).await.map(|o| o.stdout).unwrap_or_default() } else { String::new() } },
        units(&names),
        all_series,
    );
    let mut out = Vec::new();
    for (i, p) in PRODUCTS.iter().enumerate() {
        let mut inst = Vec::new();
        for (_, s, bin, u) in foreign.iter().filter(|f| f.0 == p.id) {
            let (a, e) = unit_state.get(u).copied().unwrap_or_default();
            let v = cmd::run(bin, &["-v"], T).await.map(|o| format!("{}{}", o.stdout, o.stderr)).unwrap_or_default();
            let v = v.lines().next().unwrap_or("").split(['/', ' ']).find(|w| w.starts_with(|c: char| c.is_ascii_digit())).unwrap_or("").to_string();
            inst.push(json!({ "series": s, "version": v, "origin": "aaPanel build", "external": true, "unit": u, "active": a, "enabled": e, "configs": configs(p.id, s, true), "settings": false }));
        }
        for (_, s, pkg, u) in wanted.iter().filter(|w| w.0 == i) {
            let Some(k) = policy.get(pkg).filter(|k| !k.installed.is_empty()) else { continue };
            if inst.iter().any(|x| x["package"].is_string() && !p.multi) {
                continue;
            }
            let (a, e) = unit_state.get(u).copied().unwrap_or_default();
            let sr = match p.id {
                "nginx" => if major_minor(&k.installed).split('.').nth(1).and_then(|m| m.parse::<u32>().ok()).is_some_and(|m| m % 2 == 1) { "mainline".into() } else { "stable".to_string() },
                "mariadb" | "mysql" => major_minor(&k.installed),
                _ => s.clone(),
            };
            inst.push(json!({
                "series": sr, "package": pkg, "version": upstream(&k.installed), "full": k.installed,
                "update": (k.candidate != k.installed && !k.candidate.is_empty()).then(|| upstream(&k.candidate)),
                "origin": vendor(&k.origin), "external": false, "held": held.lines().any(|h| h == pkg), "unit": u, "active": a, "enabled": e,
                "configs": configs(p.id, s, false), "settings": pkg != "docker.io" || Path::new("/usr/bin/dockerd").exists(),
                "port": (p.id == "postgresql").then(|| pg_port(s)).flatten(),
            }));
        }
        let have = |id: &str| policy.get(&package(id, "")).is_some_and(|k| !k.installed.is_empty());
        let blocked = if !supported {
            Some("Installing needs Ubuntu or Debian.".to_string())
        } else {
            match p.id {
                "nginx" if foreign.iter().any(|f| f.0 == "nginx") => Some("Nginx from aaPanel already serves this server. It is updated in aaPanel.".into()),
                "apache" if foreign.iter().any(|f| f.0 == "apache") => Some("Apache from aaPanel is already installed.".into()),
                "mysql" if os.arch != "amd64" => Some(format!("MySQL has no {} packages. Use MariaDB instead.", os.arch)),
                "mysql" if have("mariadb") => Some("MariaDB is installed, and the two cannot run together.".into()),
                "mariadb" if wanted.iter().any(|w| PRODUCTS[w.0].id == "mysql" && policy.get(&w.2).is_some_and(|k| !k.installed.is_empty())) => Some("MySQL is installed, and the two cannot run together.".into()),
                "mariadb" | "mysql" if inst.is_empty() && Path::new("/www/server/mysql/bin").exists() => Some("A database from aaPanel is already installed.".into()),
                _ => None,
            }
        };
        out.push(json!({
            "id": p.id, "name": p.name, "about": p.about, "vendor": p.vendor, "multi": p.multi, "data": p.data,
            "instances": inst, "blocked": blocked,
            "series": all_series[i].iter().map(|(id, label)| json!({ "id": id, "label": label })).collect::<Vec<_>>(),
        }));
    }
    Ok(json!({ "os": os.name, "arch": os.arch, "supported": supported, "products": out, "tools": crate::model::tools::list(state), "websites": state.cfg.hosting.as_ref().is_some_and(|h| Path::new(&h.nginx_bin).exists()) }))
}

fn pg_port(series: &str) -> Option<String> {
    let t = std::fs::read_to_string(format!("/etc/postgresql/{series}/main/postgresql.conf")).ok()?;
    ini_get(&t, "port")
}

/// The single installed copy a request refers to.
async fn installed(state: &State, id: &str, sr: &str) -> Res<Value> {
    let all = list(state).await?;
    let p = all["products"].as_array().into_iter().flatten().find(|p| p["id"] == id).cloned().unwrap_or(Value::Null);
    let multi = p["multi"] == true;
    p["instances"].as_array().into_iter().flatten()
        .find(|i| !multi || i["series"] == sr)
        .cloned()
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "this software is not installed"))
}

// ---------------- versions ----------------

/// Exact versions that apt can switch to, newest first. For databases only
/// those that can read the current data files are returned.
pub async fn versions(state: &State, id: &str, sr: &str) -> Res<Value> {
    let p = product(id)?;
    let cur = installed(state, id, sr).await?;
    if cur["external"] == true {
        return Err(AppError::bad("this copy was not installed from a package repository"));
    }
    let full = cur["full"].as_str().unwrap_or("");
    let text = cmd::run_ok("apt-cache", &["madison", cur["package"].as_str().unwrap_or("")], T).await?.stdout;
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for l in text.lines() {
        let f: Vec<&str> = l.split('|').map(str::trim).collect();
        if f.len() < 3 || f[2].ends_with("Sources") || seen.iter().any(|s| s == f[1]) {
            continue;
        }
        seen.push(f[1].into());
        if p.data && major_minor(f[1]) != major_minor(full) && !p.multi {
            continue;
        }
        let host = f[2].split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("");
        out.push(json!({ "full": f[1], "version": upstream(f[1]), "origin": vendor(host), "current": f[1] == full }));
    }
    // apt lists only what the repositories still carry.
    if !seen.iter().any(|s| s == full) {
        out.insert(0, json!({ "full": full, "version": upstream(full), "origin": "installed", "current": true }));
    }
    Ok(json!({ "versions": out, "held": cur["held"] }))
}

// ---------------- package jobs ----------------

#[derive(Deserialize)]
pub struct ChangeReq {
    /// install, update, version, release or remove
    pub action: String,
    #[serde(default)]
    pub series: String,
    #[serde(default)]
    pub version: String,
}

fn web_user(state: &State) -> String {
    let own = state.cfg.hosting.as_ref().filter(|h| Path::new(&h.nginx_bin).exists());
    own.map_or("www-data".into(), |h| h.web_user.clone())
}

/// Shell that dumps all data before a database changes version.
fn dump(state: &State, id: &str, sr: &str) -> String {
    let dir = state.cfg.data_path("backups");
    let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
    let file = dir.join(format!("before-{id}-{}.sql.gz", chrono::Utc::now().format("%Y%m%d-%H%M%S")));
    let (m, tool) = match id {
        "mariadb" | "mysql" => {
            let (u, pw) = state.cfg.mysql.as_ref().map(|c| (c.user.as_str(), c.password.as_str())).unwrap_or(("root", ""));
            let bin = if id == "mariadb" { "mariadb-dump" } else { "mysqldump" };
            (format!("export MYSQL_PWD={}", sq(pw)), format!("{bin} -u {} --all-databases --single-transaction --routines --events", sq(u)))
        }
        "postgresql" => (String::new(), format!("runuser -u postgres -- pg_dumpall --cluster {}/main", sq(sr))),
        _ => return "redis-cli save >/dev/null 2>&1 && cp -a /var/lib/redis/dump.rdb /var/lib/redis/dump-before-update.rdb && echo 'Saved a copy of the data: /var/lib/redis/dump-before-update.rdb' || echo 'No Redis snapshot was made'".into(),
    };
    let f = sq(&file.to_string_lossy());
    format!(
        "echo 'Saving a copy of all databases first'\nmkdir -p {d}\numask 077\n{m}\n{{ {tool} || touch {f}.failed; }} | gzip > {f}\nif [ -e {f}.failed ]; then rm -f {f} {f}.failed; fail 'the databases could not be saved, so nothing was changed'; fi\numask 022\necho {msg}",
        d = sq(&dir.to_string_lossy()), msg = sq(&format!("Saved: {}", file.display())),
    )
}

/// Packages that may disappear as part of the product's own change.
fn own_packages(id: &str, sr: &str) -> String {
    match id {
        "nginx" => "^(nginx|libnginx)".into(),
        "apache" => "^(apache2|libapache2)".into(),
        "php" => format!("^php{}-", sr.replace('.', "\\.")),
        "mariadb" => "^(mariadb|galera|mysql-common|libdbd-mysql|libdbd-mariadb|mariadb-plugin)".into(),
        "mysql" => "^(mysql)".into(),
        "postgresql" => format!("^(postgresql(-[a-z-]+)?-{sr}|postgresql-client-{sr}|postgresql|postgresql-contrib)(-|$)"),
        "redis" => "^redis".into(),
        _ => "^(docker|containerd|runc|pigz)".into(),
    }
}

/// A body with the helpers it may use, for a job of its own.
pub fn wrap(body: &str) -> String {
    format!("{}{LIB}\n{body}\necho Done", crate::model::host::APT)
}

pub async fn change(state: &State, user: &str, id: &str, r: &ChangeReq) -> Res<Job> {
    let (title, body) = plan(state, id, r).await?;
    jobs::start(state, "software", &title, user, &wrap(&body)).await
}

/// Title and shell of one change.
pub async fn plan(state: &State, id: &str, r: &ChangeReq) -> Res<(String, String)> {
    let p = product(id)?;
    let all = list(state).await?;
    let info = all["products"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap();
    if all["supported"] != true {
        return Err(AppError::bad("installing needs Ubuntu or Debian"));
    }
    let os = os();
    if !r.series.is_empty() && !valid_series(&r.series) {
        return Err(AppError::bad("invalid series"));
    }
    let cur = info["instances"].as_array().unwrap().iter().find(|i| i["external"] == false && (!p.multi || i["series"] == r.series));
    let full = cur.and_then(|c| c["full"].as_str()).unwrap_or("");
    let pkg = cur.and_then(|c| c["package"].as_str()).map_or_else(|| package(id, &r.series), str::to_string);
    let sr = if p.multi { r.series.as_str() } else { "" };
    let u = unit(id, sr);
    let allow = sq(&own_packages(id, sr));
    let label = if p.multi { format!("{} {}", p.name, r.series) } else { p.name.to_string() };
    let need = |c: bool, m: &str| if c { Ok(()) } else { Err(AppError::bad(m)) };

    let (title, body) = match r.action.as_str() {
        "install" => {
            if let Some(b) = info["blocked"].as_str() {
                return Err(AppError::bad(b));
            }
            let known = info["series"].as_array().unwrap();
            need(known.is_empty() || known.iter().any(|s| s["id"] == r.series.as_str()), "choose a version from the list")?;
            if p.data && !p.multi && cur.is_some() && id != "redis" && nums(&r.series) < nums(&major_minor(full)) {
                return Err(AppError::bad("a database cannot move back to an older series, because it cannot read the newer data files"));
            }
            let mut s = String::new();
            if id == "nginx" {
                s += "o=$(port_owner 80); [ -z \"$o\" ] || [ \"$o\" = nginx ] || fail \"port 80 is used by $o; stop it first\"\n";
            }
            if id == "redis" {
                // The key used before December 2026 was compromised and revoked.
                s += "command -v gpg >/dev/null && for f in /usr/share/keyrings/* /etc/apt/keyrings/* /etc/apt/trusted.gpg /etc/apt/trusted.gpg.d/*; do if [ -f \"$f\" ] && gpg --show-keys --with-colons \"$f\" 2>/dev/null | grep -q 54318FA4052D1E61A6B6F7BB5F4349D6BF53AA0C; then fail \"$f holds the old Redis signing key, which was compromised and revoked. Remove that file and its repository entry first\"; fi; done\n";
            }
            if id == "mariadb" || id == "mysql" {
                let other = if id == "mariadb" { "mysql.ibd" } else { "aria_log_control" };
                s += &format!("[ ! -e /var/lib/mysql/{other} ] || fail 'data of another database server is still in /var/lib/mysql; move it away first'\n");
            }
            if p.data && !p.multi && cur.is_some() {
                s += &dump(state, id, sr);
                s.push('\n');
            }
            s += "prepare\n";
            if id == "apache" {
                s += "apt_get update\n";
            } else {
                s += &repo(id, &r.series, &os);
                s.push('\n');
            }
            s += &install_script(state, id, &r.series, &allow, full);
            (if cur.is_some() { format!("Change {} to {}", p.name, if r.series.is_empty() { p.vendor } else { &r.series }) } else { format!("Install {}", label_series(p, &r.series)) }, s)
        }
        "update" | "version" => {
            need(cur.is_some(), "this software is not installed")?;
            let pin = r.action == "version";
            if pin {
                need(valid_version(&r.version), "invalid version")?;
                let v = versions(state, id, sr).await?;
                need(v["versions"].as_array().unwrap().iter().any(|x| x["full"] == r.version.as_str()), "this version is not available")?;
            }
            let mut s = String::new();
            if p.data {
                s += &dump(state, id, sr);
                s.push('\n');
            }
            s += "apt_get update\n";
            let k = sq(&pkg);
            s += &if pin {
                format!("v={v}\nset --\nfor p in $(siblings {k}); do apt-cache madison \"$p\" | awk -F' *[|] *' '{{print $2}}' | grep -qxF -- \"$v\" && set -- \"$@\" \"$p=$v\"; done\n[ $# -gt 0 ] || fail 'version not found'\n", v = sq(&r.version))
            } else {
                format!("set -- $(siblings {k})\napt-mark unhold \"$@\" >/dev/null\n")
            };
            s += &format!("guard {allow} install -y --allow-downgrades --allow-change-held-packages {only}\"$@\"\napt_get install -y --allow-downgrades --allow-change-held-packages {only}\"$@\"\n", only = if pin { "" } else { "--only-upgrade " });
            if pin {
                // Keep the chosen version when the rest of the system is upgraded.
                s += &format!("apt-mark hold $(siblings {k})\n");
            }
            s += &after(id, &u);
            (if pin { format!("Change {label} to {}", upstream(&r.version)) } else { format!("Update {label}") }, s)
        }
        "release" => {
            need(cur.is_some(), "this software is not installed")?;
            (format!("Allow updates of {label}"), format!("apt-mark unhold $(siblings {})\n", sq(&pkg)))
        }
        "remove" => {
            need(cur.is_some(), "this software is not installed")?;
            if id == "php" {
                let code = r.series.replace('.', "");
                let used: Vec<String> = if state.cfg.hosting.is_some() { crate::model::hosting::all_sites(state)?.into_iter().filter(|s| s.kind == "php" && s.php_version == code).map(|s| s.name).collect() } else { vec![] };
                need(used.is_empty(), &format!("still used by {}", used.join(", ")))?;
            }
            // Data and configuration stay on disk; nothing is purged.
            let pk = match id {
                "php" => format!("$(dpkg-query -W -f='${{Package}}\\n' 'php{sr}-*')"),
                "apache" => "apache2 apache2-bin".into(),
                "mysql" => format!("$(dpkg-query -W -f='${{db:Status-Abbrev}} ${{Package}}\\n' 'mysql-server*' 'mysql-community-server*' 2>/dev/null | awk '$1 ~ /^.i/ {{ print $2 }}') {}", sq(&pkg)),
                "mariadb" => "mariadb-server $(dpkg-query -W -f='${Package}\\n' 'mariadb-server-core*')".into(),
                "redis" => "redis-server".into(),
                "docker" if pkg == "docker-ce" => "docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin docker-ce-rootless-extras".into(),
                _ => sq(&pkg),
            };
            (format!("Remove {label}"), format!("set -- {pk}\napt-mark unhold \"$@\" >/dev/null 2>&1 || true\nguard {allow} remove -y \"$@\"\napt_get remove -y \"$@\"\necho 'Settings and data were kept on disk.'\n"))
        }
        _ => return Err(AppError::bad("unknown action")),
    };
    Ok((title, body))
}

fn label_series(p: &Product, s: &str) -> String {
    if s.is_empty() { p.name.into() } else { format!("{} {s}", p.name) }
}

/// Steps after any package change: bring data files up to date, check the service.
fn after(id: &str, unit: &str) -> String {
    match id {
        "mariadb" => format!("check_unit {unit}\nmariadb-upgrade || echo 'mariadb-upgrade reported a problem, see above'\n"),
        // Replacing the package stops the socket that dockerd is activated from.
        "docker" => "systemctl daemon-reload\nsystemctl reset-failed docker.service docker.socket 2>/dev/null || true\nsystemctl stop docker.service docker.socket || true\nsystemctl enable docker.socket >/dev/null 2>&1 || true\nsystemctl start docker.socket\ncheck_unit docker\ndocker version --format 'Docker {{.Server.Version}} answers'\n".into(),
        _ => format!("check_unit {}\n", sq(unit)),
    }
}

fn install_script(state: &State, id: &str, sr: &str, allow: &str, current: &str) -> String {
    let u = unit(id, sr);
    let done = after(id, &u);
    let hold = "apt-mark unhold";
    let get = "apt_get install -y --allow-downgrades --allow-change-held-packages";
    // Install the newest version from the vendor repository, by exact version,
    // so a distribution package never wins.
    let exact = |main: &str, more: &str| format!("v=$(newest {main}); [ -n \"$v\" ] || fail 'no package found for this system'\n{hold} {main} >/dev/null 2>&1 || true\nset -- \"{main}=$v\" {more}\nguard {allow} install -y --allow-downgrades --allow-change-held-packages \"$@\"\n{get} \"$@\"\n");
    match id {
        "nginx" => format!("{}{done}{}{}", exact("nginx", ""), install_acme(state), connect_nginx(state)),
        "apache" => format!(
            "o=$(port_owner 80)\nguard {allow} install -y apache2\n{get} apache2\n\
             if [ -n \"$o\" ] && [ \"$o\" != apache2 ] && grep -q '^Listen 80$' /etc/apache2/ports.conf; then\n\
             for n in 8081 8082 8083 8090 8091; do [ -n \"$(port_owner $n)\" ] || break; done\n\
             sed -i \"s/^Listen 80\\$/Listen $n/\" /etc/apache2/ports.conf\n\
             sed -i \"s/<VirtualHost \\*:80>/<VirtualHost *:$n>/\" /etc/apache2/sites-available/000-default.conf\n\
             echo \"Port 80 is used by $o, so Apache listens on port $n\"\nfi\n{done}"
        ),
        "php" => {
            let user = web_user(state);
            let code = sr.replace('.', "");
            let pool = format!(
                "; Pool for websites managed by RS Panel.\n[rspanel]\nuser = {user}\ngroup = {user}\nlisten = /run/php/rspanel-{code}.sock\nlisten.owner = {user}\nlisten.group = {user}\nlisten.mode = 0660\npm = ondemand\npm.max_children = 20\npm.process_idle_timeout = 60s\npm.max_requests = 500\n"
            );
            format!(
                "set -- php{sr}-fpm php{sr}-cli\n\
                 for e in mysql pgsql sqlite3 curl gd mbstring xml zip intl bcmath soap opcache redis; do apt-cache madison php{sr}-$e | grep -q . && set -- \"$@\" php{sr}-$e; done\n\
                 guard {allow} install -y \"$@\"\n{get} \"$@\"\n\
                 id {user} >/dev/null 2>&1 || fail 'the web user {user} does not exist'\n\
                 printf '%s' {pool} > /etc/php/{sr}/fpm/pool.d/rspanel.conf\n{done}",
                user = sq(&user), pool = sq(&pool),
            )
        }
        // The compat package provides the classic "mysql" command names.
        "mariadb" => format!("compat=; apt-cache madison mariadb-client-compat | grep -qF \"$REPO_URI\" && compat=\"mariadb-client-compat mariadb-server-compat\"\n{}{done}", exact("mariadb-server", "mariadb-client mariadb-backup $compat")),
        "mysql" => format!("{}{done}", exact("mysql-community-server", "mysql-server mysql-client")),
        // Debian creates a data cluster only for the first installed version.
        "postgresql" => format!("{}[ -d /etc/postgresql/{sr}/main ] || pg_createcluster --locale=C.UTF-8 {sr} main\n{done}pg_lsclusters\n", exact(&format!("postgresql-{sr}"), "")),
        "redis" => format!("{}{done}", exact("redis-server", "redis-tools=$v")),
        _ => {
            let note = if current.is_empty() { "" } else { "echo 'Containers stop while Docker is replaced and start again by their restart policy.'\n" };
            format!("{note}{}{done}", exact("docker-ce", "docker-ce-cli=$v containerd.io docker-buildx-plugin docker-compose-plugin"))
        }
    }
}

/// acme.sh issues the certificates of websites.
pub fn install_acme(state: &State) -> &'static str {
    let bin = state.cfg.hosting.as_ref().map_or("/root/.acme.sh/acme.sh", |h| h.acme_bin.as_str());
    if bin != "/root/.acme.sh/acme.sh" || Path::new(bin).exists() {
        return "";
    }
    "echo 'Installing acme.sh for certificates'\n(cd /root && fetch https://get.acme.sh | sh -s -- force) || echo 'acme.sh was not installed; certificates cannot be issued yet'\n"
}

/// The panel configuration with these [hosting] values. A new section goes to
/// the very end: anywhere else it would swallow top-level keys that are still
/// commented out below it, such as the entrance.
fn hosting_config(text: &str, doc: &mut toml_edit::DocumentMut, values: &[(&str, &str)]) -> String {
    if let Some(t) = doc.get_mut("hosting") {
        for (k, v) in values {
            t[*k] = toml_edit::value(*v);
        }
        return doc.to_string();
    }
    let lines: String = values.iter().map(|(k, v)| format!("{k} = {}\n", toml_edit::Value::from(*v))).collect();
    format!("{}\n\n# Written by RS Panel when it installed Nginx.\n[hosting]\n{lines}", text.trim_end())
}

/// After Nginx is installed on a server without a hosting stack, point the
/// Websites section of the panel at it.
fn connect_nginx(state: &State) -> String {
    if state.cfg.hosting.as_ref().is_some_and(|h| Path::new(&h.nginx_bin).exists()) {
        return String::new();
    }
    let Some(path) = crate::model::config::Config::resolve_path() else { return String::new() };
    let Ok(text) = std::fs::read_to_string(&path) else { return String::new() };
    let Ok(mut doc) = text.parse::<toml_edit::DocumentMut>() else { return String::new() };
    let data = std::fs::canonicalize(&state.cfg.data_dir).unwrap_or_else(|_| state.cfg.data_dir.clone().into());
    let data = data.display();
    let (sites, certs, www) = (format!("{data}/nginx/sites"), format!("{data}/nginx/certs"), format!("{}/www", state.cfg.files_root.trim_end_matches('/')));
    let new = hosting_config(&text, &mut doc, &[
        ("vhost_dir", &sites), ("cert_dir", &certs), ("sites_root", &www), ("logs_dir", "/var/log/nginx"),
        ("nginx_bin", "/usr/sbin/nginx"), ("nginx_conf", "/etc/nginx/nginx.conf"), ("web_user", "www-data"),
    ]);
    let conf = format!("# Added by RS Panel: websites managed on the Websites page.\nmap $http_upgrade $connection_upgrade {{\n    default upgrade;\n    '' close;\n}}\ninclude {sites}/*.conf;\n");
    let pathinfo = "fastcgi_split_path_info ^(.+?\\.php)(/.*)$;\nset $path_info $fastcgi_path_info;\nfastcgi_param PATH_INFO $path_info;\n";
    format!(
        "echo 'Connecting Nginx to the Websites page'\n\
         mkdir -p {s} {c} {w}\nprintf '%s' {conf} > /etc/nginx/conf.d/rspanel-sites.conf\n\
         [ -e /etc/nginx/pathinfo.conf ] || printf '%s' {pi} > /etc/nginx/pathinfo.conf\n\
         sed -i 's/^user .*nginx;/user www-data;/' /etc/nginx/nginx.conf\nnginx -t\nsystemctl reload nginx\n\
         cp -p {p} {p}.bak\nprintf '%s' {new} > {p}\n\
         if systemctl is-active --quiet rspanel; then echo 'The panel restarts now to show the Websites pages. Sign in again if asked'; systemd-run --quiet --collect --on-active=3 --timer-property=AccuracySec=100ms systemctl restart rspanel; fi\n",
        s = sq(&sites), c = sq(&certs), w = sq(&www), conf = sq(&conf), pi = sq(pathinfo),
        p = sq(&path.display().to_string()), new = sq(&new),
    )
}

// ---------------- service ----------------

pub async fn service(state: &State, id: &str, sr: &str, action: &str) -> Res<()> {
    let i = installed(state, id, sr).await?;
    if !["start", "stop", "restart", "reload", "enable", "disable"].contains(&action) {
        return Err(AppError::bad("unknown action"));
    }
    cmd::run_ok("systemctl", &[action, i["unit"].as_str().unwrap_or("")], Duration::from_secs(90)).await.map(|_| ())
}

// ---------------- configuration ----------------

fn configs(id: &str, sr: &str, external: bool) -> Vec<String> {
    let code = sr.replace('.', "");
    let v: Vec<String> = match (id, external) {
        ("nginx", true) => vec!["/www/server/nginx/conf/nginx.conf".into(), "/www/server/nginx/conf/proxy.conf".into()],
        ("apache", true) => vec!["/www/server/apache/conf/httpd.conf".into()],
        ("php", true) => vec![format!("/www/server/php/{code}/etc/php.ini"), format!("/www/server/php/{code}/etc/php-fpm.conf"), format!("/www/server/php/{code}/etc/php-cli.ini")],
        ("nginx", _) => vec!["/etc/nginx/nginx.conf".into(), "/etc/nginx/conf.d/default.conf".into()],
        ("apache", _) => vec!["/etc/apache2/apache2.conf".into(), "/etc/apache2/ports.conf".into(), "/etc/apache2/sites-available/000-default.conf".into()],
        ("php", _) => vec![format!("/etc/php/{sr}/fpm/php.ini"), format!("/etc/php/{sr}/fpm/pool.d/rspanel.conf"), format!("/etc/php/{sr}/fpm/pool.d/www.conf"), format!("/etc/php/{sr}/cli/php.ini")],
        ("mariadb", _) => vec!["/etc/mysql/mariadb.conf.d/50-server.cnf".into(), "/etc/mysql/my.cnf".into()],
        ("mysql", _) => vec!["/etc/mysql/mysql.conf.d/mysqld.cnf".into(), "/etc/mysql/my.cnf".into()],
        ("postgresql", _) => vec![format!("/etc/postgresql/{sr}/main/postgresql.conf"), format!("/etc/postgresql/{sr}/main/pg_hba.conf")],
        ("redis", _) => vec!["/etc/redis/redis.conf".into()],
        _ => vec!["/etc/docker/daemon.json".into()],
    };
    v.into_iter().filter(|p| Path::new(p).exists() || p.ends_with("daemon.json")).collect()
}

fn test_cmd(id: &str, sr: &str, external: bool) -> Option<Vec<String>> {
    let v = |a: &[&str]| Some(a.iter().map(|s| s.to_string()).collect());
    match (id, external) {
        ("nginx", true) => v(&["/www/server/nginx/sbin/nginx", "-t"]),
        ("php", true) => v(&[&format!("/www/server/php/{}/sbin/php-fpm", sr.replace('.', "")), "-t"]),
        ("apache", true) => v(&["/www/server/apache/bin/httpd", "-t"]),
        ("nginx", _) => v(&["/usr/sbin/nginx", "-t"]),
        ("apache", _) => v(&["/usr/sbin/apache2ctl", "configtest"]),
        ("php", _) => v(&[&format!("/usr/sbin/php-fpm{sr}"), "-t"]),
        ("docker", _) => v(&["/usr/bin/dockerd", "--validate", "--config-file=/etc/docker/daemon.json"]),
        _ => None,
    }
}

/// Write a config file, test it and make the service use it. When any step
/// fails the previous file is put back and the service is brought up again.
async fn apply(path: &str, content: Option<&str>, test: Option<Vec<String>>, unit: &str, reload: bool) -> Res<()> {
    let old = tokio::fs::read(path).await.ok();
    let old = match &old {
        Some(b) => Some(std::str::from_utf8(b).map_err(|_| AppError::bad("the current file is not text"))?),
        None => None,
    };
    cmd::write_system_file(path, content).await?;
    let long = Duration::from_secs(120);
    let problem = async {
        if let Some(t) = &test {
            let refs: Vec<&str> = t.iter().map(String::as_str).collect();
            let o = cmd::outside(&refs, None, long).await?;
            if !o.success {
                return Err(AppError::bad(format!("The configuration test failed:\n{}{}", o.stdout, o.stderr)));
            }
        }
        if !cmd::run("systemctl", &["is-active", unit], T).await?.success {
            return Ok(());
        }
        let _ = cmd::run("systemctl", &["reset-failed", unit], T).await;
        let o = cmd::run("systemctl", &[if reload { "reload" } else { "restart" }, unit], long).await?;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        if o.success && cmd::run("systemctl", &["is-active", unit], T).await?.success {
            return Ok(());
        }
        let log = cmd::run("journalctl", &["-u", unit, "-n", "15", "--no-pager", "-o", "cat"], T).await.map(|o| o.stdout).unwrap_or_default();
        Err(AppError::bad(format!("{unit} did not accept the new settings:\n{log}")))
    }
    .await;
    if let Err(e) = problem {
        cmd::write_system_file(path, old).await?;
        if !cmd::run("systemctl", &["is-active", unit], T).await?.success {
            let _ = cmd::run("systemctl", &["reset-failed", unit], T).await;
            let _ = cmd::run("systemctl", &["restart", unit], long).await;
        }
        return Err(AppError::new(e.status, format!("Nothing was changed. {}", e.msg.trim())));
    }
    Ok(())
}

fn can_reload(id: &str) -> bool {
    matches!(id, "nginx" | "apache" | "php")
}

async fn config_file(state: &State, id: &str, sr: &str, file: &str) -> Res<(Value, String)> {
    let i = installed(state, id, sr).await?;
    let ok = i["configs"].as_array().into_iter().flatten().any(|c| c == file);
    if !ok {
        return Err(AppError::new(StatusCode::NOT_FOUND, "this file cannot be edited here"));
    }
    Ok((i, file.to_string()))
}

pub async fn config_get(state: &State, id: &str, sr: &str, file: &str) -> Res<Value> {
    let (_, path) = config_file(state, id, sr, file).await?;
    let text = match tokio::fs::read(&path).await {
        Ok(b) if b.len() > 2 << 20 => return Err(AppError::bad("the file is too large to edit here")),
        Ok(b) => String::from_utf8(b).map_err(|_| AppError::bad("the file is not text"))?,
        Err(_) => "{}\n".into(),
    };
    Ok(json!({ "path": path, "content": text }))
}

pub async fn config_put(state: &State, id: &str, sr: &str, file: &str, content: &str) -> Res<()> {
    let (i, path) = config_file(state, id, sr, file).await?;
    if content.len() > 2 << 20 {
        return Err(AppError::bad("the file is too large"));
    }
    apply(&path, Some(content), test_cmd(id, sr, i["external"] == true), i["unit"].as_str().unwrap_or(""), can_reload(id)).await
}

/// One common setting shown as a form field.
struct Setting(&'static str, &'static str, Kind);
enum Kind {
    Size,
    Int(u64, u64),
    One(&'static [&'static str]),
}
use Kind::*;

fn settings_of(id: &str) -> &'static [Setting] {
    match id {
        "php" => &[
            Setting("memory_limit", "Memory per request", Size),
            Setting("upload_max_filesize", "Largest uploaded file", Size),
            Setting("post_max_size", "Largest form submission", Size),
            Setting("max_execution_time", "Time limit (seconds)", Int(0, 86400)),
            Setting("max_input_vars", "Form fields allowed", Int(100, 1_000_000)),
            Setting("opcache.memory_consumption", "OPcache memory (MB)", Int(8, 4096)),
            Setting("display_errors", "Show errors to visitors", One(&["Off", "On"])),
        ],
        "nginx" => &[
            Setting("client_max_body_size", "Largest upload", Size),
            Setting("proxy_read_timeout", "Proxy time limit (seconds)", Int(1, 86400)),
            Setting("fastcgi_read_timeout", "PHP time limit (seconds)", Int(1, 86400)),
            Setting("server_tokens", "Show the Nginx version", One(&["off", "on"])),
            Setting("gzip", "Compress responses", One(&["on", "off"])),
        ],
        "apache" => &[
            Setting("Timeout", "Request time limit (seconds)", Int(1, 86400)),
            Setting("KeepAliveTimeout", "Keep-alive (seconds)", Int(1, 3600)),
            Setting("LimitRequestBody", "Largest upload (bytes, 0 = no limit)", Int(0, 1 << 40)),
            Setting("ServerTokens", "Server details shown", One(&["Prod", "OS", "Full"])),
        ],
        "mariadb" | "mysql" => &[
            Setting("innodb_buffer_pool_size", "Memory for data (buffer pool)", Size),
            Setting("max_connections", "Connections allowed", Int(10, 100_000)),
            Setting("max_allowed_packet", "Largest query", Size),
            Setting("slow_query_log", "Log slow queries", One(&["OFF", "ON"])),
            Setting("long_query_time", "Slow means longer than (seconds)", Int(0, 3600)),
        ],
        "postgresql" => &[
            Setting("shared_buffers", "Memory for data (shared buffers)", Size),
            Setting("effective_cache_size", "Memory the planner may count on", Size),
            Setting("work_mem", "Memory per sort", Size),
            Setting("max_connections", "Connections allowed", Int(10, 10_000)),
            Setting("log_min_duration_statement", "Log queries slower than (ms)", Int(0, 86_400_000)),
        ],
        "redis" => &[
            Setting("maxmemory", "Memory limit", Size),
            Setting("maxmemory-policy", "When memory is full", One(&["noeviction", "allkeys-lru", "allkeys-lfu", "volatile-lru", "volatile-ttl"])),
            Setting("appendonly", "Write every change to disk", One(&["no", "yes"])),
        ],
        _ => &[
            Setting("max-size", "Log file size per container", Size),
            Setting("max-file", "Log files kept per container", Int(1, 100)),
            Setting("live-restore", "Keep containers running while Docker restarts", One(&["false", "true"])),
        ],
    }
}

/// The panel's own drop-in file, so the vendor's file stays untouched.
fn drop_in(id: &str, sr: &str) -> String {
    match id {
        "php" => format!("/etc/php/{sr}/fpm/conf.d/99-rspanel.ini"),
        "nginx" => "/etc/nginx/conf.d/00-rspanel.conf".into(),
        "apache" => "/etc/apache2/conf-enabled/zz-rspanel.conf".into(),
        "mariadb" => "/etc/mysql/mariadb.conf.d/99-rspanel.cnf".into(),
        "mysql" => "/etc/mysql/mysql.conf.d/zz-rspanel.cnf".into(),
        "postgresql" => format!("/etc/postgresql/{sr}/main/conf.d/99-rspanel.conf"),
        "redis" => "/etc/redis/rspanel.conf".into(),
        _ => "/etc/docker/daemon.json".into(),
    }
}

/// Last value of a key in "key = value", "key value" or "key value;" files.
fn ini_get(text: &str, key: &str) -> Option<String> {
    text.lines().rev().map(str::trim).filter(|l| !l.starts_with(['#', ';'])).find_map(|l| {
        let rest = l.strip_prefix(key)?;
        if !rest.starts_with([' ', '\t', '=']) {
            return None;
        }
        let v = rest.trim_start_matches([' ', '\t', '=']);
        let v = v.split([';', '#']).next().unwrap_or("").trim().trim_matches(['"', '\'']);
        (!v.is_empty()).then(|| v.to_string())
    })
}

fn check_value(id: &str, s: &Setting, v: &str) -> Res<()> {
    let ok = match s.2 {
        Int(lo, hi) => v.parse::<u64>().is_ok_and(|n| (lo..=hi).contains(&n)),
        One(all) => all.contains(&v),
        Size => {
            let n = v.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let unit = &v[n.len()..];
            let units: &[&str] = match id {
                "postgresql" => &["kB", "MB", "GB"],
                "redis" => &["", "mb", "gb"],
                "docker" => &["k", "m", "g"],
                _ => &["", "K", "M", "G", "k", "m", "g"],
            };
            n.len() <= 12 && n.parse::<u64>().is_ok() && units.contains(&unit)
        }
    };
    if ok { Ok(()) } else { Err(AppError::bad(format!("{}: “{v}” is not a valid value", s.1))) }
}

fn docker_get(doc: &Value, key: &str) -> Option<String> {
    let v = if key == "live-restore" { &doc[key] } else { &doc["log-opts"][key] };
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        o => Some(o.to_string()),
    }
}

pub async fn settings_get(state: &State, id: &str, sr: &str) -> Res<Value> {
    let i = installed(state, id, sr).await?;
    if i["settings"] != true {
        return Err(AppError::bad("edit the configuration file instead"));
    }
    let path = drop_in(id, sr);
    let own = tokio::fs::read_to_string(&path).await.unwrap_or_default();
    let doc: Value = serde_json::from_str(&own).unwrap_or(Value::Null);
    let mut base = String::new();
    for c in i["configs"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|c| !c.contains("/cli/") && !c.ends_with("pg_hba.conf")).take(1) {
        base = tokio::fs::read_to_string(c).await.unwrap_or_default();
    }
    let fields: Vec<Value> = settings_of(id).iter().map(|s| {
        let (value, now) = if id == "docker" { (docker_get(&doc, s.0), None) } else { (ini_get(&own, s.0), ini_get(&base, s.0)) };
        let hint = match (id, &s.2) { ("postgresql", Size) => "for example 512MB", ("redis", Size) => "for example 256mb", ("docker", Size) => "for example 10m", (_, Size) => "for example 256M", _ => "" };
        json!({ "key": s.0, "label": s.1, "value": value.unwrap_or_default(), "base": now, "hint": hint, "options": if let One(o) = s.2 { json!(o) } else { Value::Null }, "number": matches!(s.2, Int(..)) })
    }).collect();
    Ok(json!({ "path": path, "fields": fields, "restart": !can_reload(id), "unit": i["unit"] }))
}

pub async fn settings_put(state: &State, id: &str, sr: &str, values: &HashMap<String, String>) -> Res<()> {
    let i = installed(state, id, sr).await?;
    if i["settings"] != true {
        return Err(AppError::bad("edit the configuration file instead"));
    }
    let path = drop_in(id, sr);
    let mut set: Vec<(&str, String)> = Vec::new();
    for s in settings_of(id) {
        let v = values.get(s.0).map(|v| v.trim()).unwrap_or("");
        if !v.is_empty() {
            check_value(id, s, v)?;
            set.push((s.0, v.into()));
        }
    }
    let line = |k: &str, v: &str| match id {
        "nginx" => format!("{k} {v};\n"),
        "apache" | "redis" => format!("{k} {v}\n"),
        _ => format!("{k} = {v}\n"),
    };
    let note = if id == "php" { ";" } else { "#" };
    let mut text = format!("{note} Written by RS Panel (Software page).\n");
    if id == "mariadb" || id == "mysql" {
        text += "[mysqld]\n";
    }
    for (k, v) in &set {
        text += &line(k, v);
    }
    if id == "docker" {
        let old = tokio::fs::read_to_string(&path).await.unwrap_or_else(|_| "{}".into());
        let mut doc: Value = serde_json::from_str(if old.trim().is_empty() { "{}" } else { &old }).map_err(|_| AppError::bad("daemon.json is not valid JSON; fix it in the editor first"))?;
        let o = doc.as_object_mut().ok_or_else(|| AppError::bad("daemon.json is not a JSON object"))?;
        let val = |k: &str| set.iter().find(|s| s.0 == k).map(|s| s.1.clone());
        match val("live-restore") { Some(v) => { o.insert("live-restore".into(), json!(v == "true")); } None => { o.remove("live-restore"); } }
        let mut opts = o.get("log-opts").and_then(Value::as_object).cloned().unwrap_or_default();
        for k in ["max-size", "max-file"] {
            match val(k) { Some(v) => { opts.insert(k.into(), json!(v)); } None => { opts.remove(k); } }
        }
        if opts.is_empty() { o.remove("log-opts"); } else { o.insert("log-opts".into(), json!(opts)); }
        text = format!("{}\n", serde_json::to_string_pretty(&doc)?);
    }
    if id == "redis" {
        // Redis has no drop-in folder: include ours last so it wins.
        let main = tokio::fs::read_to_string("/etc/redis/redis.conf").await.unwrap_or_default();
        if !main.lines().any(|l| l.trim() == "include /etc/redis/rspanel.conf") {
            cmd::write_system_file(&path, Some(&text)).await?;
            cmd::write_system_file("/etc/redis/redis.conf", Some(&format!("{}\n\ninclude /etc/redis/rspanel.conf\n", main.trim_end()))).await?;
        }
    }
    apply(&path, Some(&text), test_cmd(id, sr, false), i["unit"].as_str().unwrap_or(""), can_reload(id)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_series() {
        assert_eq!(upstream("1:11.4.5+maria~ubu2404"), "11.4.5");
        assert_eq!(upstream("5:29.1.3-1~ubuntu.24.04~noble"), "29.1.3");
        assert_eq!(major_minor("8.3.38-1+ubuntu24.04.1+deb.sury.org+1"), "8.3");
        assert!(nums("9.7-lts") > nums("8.4"));
        assert!(nums("10.11") < nums("11.4"));
        assert!(valid_series("9.7-lts") && !valid_series("8.3;id") && !valid_series("../x") && !valid_series(""));
        assert!(valid_version("5:29.1.3-1~ubuntu") && !valid_version("$(id)") && !valid_version("1 2") && !valid_version("-o"));
    }

    #[test]
    fn policy_output() {
        let t = "nginx:\n  Installed: 1.30.2-1~noble\n  Candidate: 1.30.3-1~noble\n  Version table:\n     1.30.3-1~noble 500\n        500 https://nginx.org/packages/ubuntu noble/nginx arm64 Packages\n *** 1.30.2-1~noble 500\n        500 https://nginx.org/packages/ubuntu noble/nginx arm64 Packages\n        100 /var/lib/dpkg/status\n     1.24.0-2ubuntu7 500\n        500 http://ports.ubuntu.com/ubuntu-ports noble/main arm64 Packages\napache2:\n  Installed: (none)\n  Candidate: 2.4.58\n  Version table:\n";
        let p = parse_policy(t);
        assert_eq!(p["nginx"].installed, "1.30.2-1~noble");
        assert_eq!(p["nginx"].candidate, "1.30.3-1~noble");
        assert_eq!(vendor(&p["nginx"].origin), "nginx.org");
        assert!(p["apache2"].installed.is_empty());
        let local = parse_policy("x:\n  Installed: 1\n  Candidate: 1\n  Version table:\n *** 1 100\n        100 /var/lib/dpkg/status\n     0.9 500\n        500 http://a.b/c d e\n");
        assert_eq!(local["x"].origin, "");
    }

    #[test]
    fn setting_values() {
        assert_eq!(ini_get("; memory_limit = 1\nmemory_limit = 128M ; note\n", "memory_limit").as_deref(), Some("128M"));
        assert_eq!(ini_get("client_max_body_size 50m;\n", "client_max_body_size").as_deref(), Some("50m"));
        assert_eq!(ini_get("gzip_types a;\n", "gzip"), None);
        let size = Setting("a", "A", Size);
        assert!(check_value("php", &size, "256M").is_ok());
        assert!(check_value("postgresql", &size, "256M").is_err());
        for bad in ["1M;x", "M", "1M\nx=1", "", "-1"] {
            assert!(check_value("php", &size, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hosting_section() {
        let text = "bind = \"a\"\n# entrance = \"/x\"\n";
        let out = hosting_config(text, &mut text.parse().unwrap(), &[("web_user", "www-data")]);
        assert!(out.find("# entrance").unwrap() < out.find("[hosting]").unwrap());
        assert_eq!(out.parse::<toml_edit::DocumentMut>().unwrap()["hosting"]["web_user"].as_str(), Some("www-data"));
        let old = "[hosting]\nweb_user = \"www\"\nacme_bin = \"/a\"\n";
        let out = hosting_config(old, &mut old.parse().unwrap(), &[("web_user", "www-data")]);
        assert_eq!(out, "[hosting]\nweb_user = \"www-data\"\nacme_bin = \"/a\"\n");
    }

    #[test]
    fn catalogue() {
        let os = Os { id: "ubuntu".into(), codename: "noble".into(), name: String::new(), arch: "amd64" };
        for p in PRODUCTS {
            assert!(!settings_of(p.id).is_empty());
            if p.id != "apache" {
                assert!(repo(p.id, "1.0", &os).starts_with(&format!("add_repo {} ", p.id)));
            }
        }
    }
}
