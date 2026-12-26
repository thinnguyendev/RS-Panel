//! Known vulnerabilities in the software this server runs.
//!
//! Packages of the distribution are looked up at OSV.dev, which carries the
//! security data of Ubuntu and Debian and therefore knows about fixes that keep
//! the old version number. Software from elsewhere (vendor repositories,
//! aaPanel builds, WordPress) is looked up in the NVD by product name. CISA's
//! list tells which vulnerabilities attackers already use.
//!
//! Only product names and versions are sent, never anything about the server.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::access::{Actor, ACTOR};
use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::{cmd, hosting, software, wordpress};

const SETTINGS: &str = "cve";
const RESULT: &str = "cve.result";
const EVERY: i64 = 12 * 3600;
const OSV: &str = "https://api.osv.dev/v1";
const NVD: &str = "https://services.nvd.nist.gov/rest/json/cves/2.0";
const KEV: &str = "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json";
/// NVD allows five requests in thirty seconds without a key.
const NVD_PAUSE: Duration = Duration::from_millis(6500);
const MAX_DETAILS: usize = 600;

/// Source packages worth watching besides the ones on the Software page: they
/// face the network or guard root.
const ALSO: &[&str] = &[
    "openssh", "openssl", "sudo", "curl", "glibc", "containerd", "containerd.io", "runc", "fail2ban", "pure-ftpd", "vsftpd", "proftpd-dfsg", "postfix",
    "exim4", "sendmail", "dovecot", "bind9", "memcached", "nodejs", "haproxy", "phpmyadmin", "mongodb", "rsync", "samba", "wireguard-tools", "openvpn",
];

static RUNNING: AtomicBool = AtomicBool::new(false);
type Details = HashMap<String, (String, Value)>;
static DETAILS: Mutex<Option<Details>> = Mutex::new(None);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// Vulnerabilities somebody looked at and decided not to hear about.
    pub ignored: Vec<String>,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { enabled: true, ignored: Vec::new() }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Finding {
    pub id: String,
    pub product: String,
    pub package: String,
    pub installed: String,
    pub fixed: Option<String>,
    pub severity: String,
    pub score: Option<f64>,
    pub summary: String,
    pub published: String,
    /// On CISA's list of vulnerabilities used in attacks.
    pub exploited: bool,
    pub source: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub at: i64,
    pub findings: Vec<Finding>,
    /// What was looked up: product, version, source.
    pub checked: Vec<(String, String, String)>,
    pub errors: Vec<String>,
}

pub fn settings(state: &State) -> Settings {
    state.db.get_setting(SETTINGS).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
pub fn save_settings(state: &State, s: &Settings) -> Res<()> {
    if s.ignored.len() > 2000 || s.ignored.iter().any(|i| i.len() > 60 || !i.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) {
        return Err(AppError::bad("invalid vulnerability id"));
    }
    state.db.set_setting(SETTINGS, &serde_json::to_string(s)?)
}
fn report(state: &State) -> Report {
    state.db.get_setting(RESULT).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn view(state: &State) -> Value {
    let (s, r) = (settings(state), report(state));
    json!({ "enabled": s.enabled, "ignored": s.ignored, "running": RUNNING.load(Ordering::Relaxed), "at": (r.at > 0).then_some(r.at), "findings": r.findings, "checked": r.checked, "errors": r.errors })
}

// ---------------- what is installed ----------------

#[derive(Debug, Clone, PartialEq)]
enum Lookup {
    /// Distribution package: ecosystem, source package, version.
    Osv(String, String, String),
    /// Anything else: "vendor:product" names and the version.
    Nvd(&'static [&'static str], String),
}
struct Target {
    product: String,
    package: String,
    lookup: Lookup,
}

/// Names the NVD uses for a product.
fn cpe(id: &str) -> Option<&'static [&'static str]> {
    Some(match id {
        "nginx" => &["f5:nginx", "f5:nginx_open_source", "nginx:nginx"],
        "apache" | "apache2" => &["apache:http_server"],
        "php" => &["php:php"],
        "mariadb" => &["mariadb:mariadb"],
        "mysql" => &["oracle:mysql", "oracle:mysql_server"],
        "postgresql" => &["postgresql:postgresql"],
        "redis" => &["redis:redis"],
        "docker" => &["docker:docker", "docker:engine", "mobyproject:moby"],
        "containerd.io" | "containerd" => &["linuxfoundation:containerd"],
        "nodejs" => &["nodejs:node.js"],
        "wordpress" => &["wordpress:wordpress"],
        _ => return None,
    })
}

/// "Ubuntu:24.04:LTS", "Ubuntu:25.10" or "Debian:12".
fn ecosystem(os_release: &str) -> Option<String> {
    let get = |k: &str| os_release.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("").trim_matches('"').to_string();
    let v = get("VERSION_ID=");
    match (get("ID=").as_str(), v.is_empty()) {
        ("ubuntu", false) => Some(format!("Ubuntu:{v}{}", if get("VERSION=").contains("LTS") { ":LTS" } else { "" })),
        ("debian", false) => Some(format!("Debian:{v}")),
        _ => None,
    }
}

async fn inventory(state: &State) -> Res<Vec<Target>> {
    let eco = ecosystem(&std::fs::read_to_string("/etc/os-release").unwrap_or_default());
    // binary package -> (source package, source version)
    let list = cmd::run("dpkg-query", &["-W", "-f", "${db:Status-Abbrev}|${Package}|${source:Package}|${source:Version}\n"], Duration::from_secs(30)).await.map(|o| o.stdout).unwrap_or_default();
    let installed: Vec<Vec<&str>> = list.lines().filter(|l| l.starts_with("ii") || l.starts_with("hi")).map(|l| l.split('|').collect()).filter(|p: &Vec<&str>| p.len() == 4).collect();
    let mut out: Vec<Target> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let all = software::list(state).await?;
    for p in all["products"].as_array().into_iter().flatten() {
        for i in p["instances"].as_array().into_iter().flatten() {
            let text = |k: &str| i[k].as_str().unwrap_or("").to_string();
            let (id, name, origin, package) = (p["id"].as_str().unwrap_or(""), p["name"].as_str().unwrap_or(""), text("origin"), text("package"));
            let product = if p["multi"] == true { format!("{name} {}", text("series")) } else { name.to_string() };
            let source = installed.iter().find(|x| x[1] == package);
            let lookup = match (&eco, source) {
                (Some(eco), Some(s)) if matches!(origin.as_str(), "Ubuntu" | "Debian") => Lookup::Osv(eco.clone(), s[2].into(), s[3].into()),
                _ => match cpe(id) {
                    Some(c) if !text("version").is_empty() => Lookup::Nvd(c, text("version")),
                    _ => continue,
                },
            };
            if let Some(s) = source {
                seen.insert(s[2].into());
            }
            out.push(Target { product, package: if package.is_empty() { id.into() } else { package }, lookup });
        }
    }
    // One binary package for each further source package.
    let mut more: Vec<&Vec<&str>> = Vec::new();
    for x in &installed {
        if ALSO.contains(&x[2]) && seen.insert(x[2].into()) {
            more.push(x);
        }
    }
    let origins = software::origins(&more.iter().map(|x| x[1].to_string()).collect::<Vec<_>>()).await;
    for x in more {
        let from = origins.get(x[1]).map(String::as_str).unwrap_or("");
        let lookup = match (&eco, from) {
            (Some(eco), "Ubuntu" | "Debian") => Lookup::Osv(eco.clone(), x[2].into(), x[3].into()),
            _ => match cpe(x[2]) {
                Some(c) => Lookup::Nvd(c, software::upstream(x[3]).to_string()),
                None => continue,
            },
        };
        out.push(Target { product: x[2].into(), package: x[1].into(), lookup });
    }
    // Several sites on the same WordPress are one question.
    let mut wp: HashMap<String, Vec<String>> = HashMap::new();
    if state.cfg.hosting.is_some() {
        for s in hosting::list_sites(state).await.unwrap_or_default() {
            if let Some(v) = wordpress::core_version(&s.root) {
                wp.entry(v).or_default().push(s.name);
            }
        }
    }
    for (v, sites) in wp {
        out.push(Target { product: "WordPress".into(), package: sites.join(", "), lookup: Lookup::Nvd(cpe("wordpress").unwrap_or_default(), v) });
    }
    Ok(out)
}

// ---------------- severity ----------------

/// Base score of a CVSS 3.x vector.
fn cvss3(vector: &str) -> Option<f64> {
    if !vector.starts_with("CVSS:3") {
        return None;
    }
    let m: HashMap<&str, &str> = vector.split('/').skip(1).filter_map(|p| p.split_once(':')).collect();
    let changed = *m.get("S")? == "C";
    let cia = |k: &str| Some(match *m.get(k)? { "H" => 0.56, "L" => 0.22, _ => 0.0 });
    let av = match *m.get("AV")? { "N" => 0.85, "A" => 0.62, "L" => 0.55, _ => 0.2 };
    let ac = if *m.get("AC")? == "L" { 0.77 } else { 0.44 };
    let pr = match (*m.get("PR")?, changed) { ("N", _) => 0.85, ("L", false) => 0.62, ("L", true) => 0.68, (_, false) => 0.27, (_, true) => 0.5 };
    let ui = if *m.get("UI")? == "N" { 0.85 } else { 0.62 };
    let iss: f64 = 1.0 - (1.0 - cia("C")?) * (1.0 - cia("I")?) * (1.0 - cia("A")?);
    let impact = if changed { 7.52 * (iss - 0.029) - 3.25 * (iss - 0.02).powi(15) } else { 6.42 * iss };
    if impact <= 0.0 {
        return Some(0.0);
    }
    let sum = impact + 8.22 * av * ac * pr * ui;
    let v = if changed { 1.08 * sum } else { sum }.min(10.0);
    // Round up to one decimal the way the standard defines it.
    let i = (v * 100_000.0).round() as i64;
    Some(if i % 10_000 == 0 { i as f64 / 100_000.0 } else { ((i / 10_000) + 1) as f64 / 10.0 })
}
fn level(score: f64) -> &'static str {
    match score {
        s if s >= 9.0 => "critical",
        s if s >= 7.0 => "high",
        s if s >= 4.0 => "medium",
        s if s > 0.0 => "low",
        _ => "unknown",
    }
}
/// (severity, score) of an OSV record. The distribution's own judgement wins:
/// it knows how the package is built.
fn severity(v: &Value) -> Option<(String, Option<f64>)> {
    let list = v["severity"].as_array()?;
    let score = list.iter().find_map(|s| cvss3(s["score"].as_str()?));
    let own = list.iter().find(|s| s["type"] == "Ubuntu").and_then(|s| s["score"].as_str()).map(|s| if s == "negligible" { "low" } else { s });
    match (own, score) {
        (Some(o), s) if ["critical", "high", "medium", "low"].contains(&o) => Some((o.into(), s)),
        (_, Some(s)) => Some((level(s).into(), Some(s))),
        _ => None,
    }
}

fn short(text: &str) -> String {
    let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= 400 { t } else { format!("{}…", t.chars().take(400).collect::<String>().trim_end()) }
}

// ---------------- OSV ----------------

async fn get(state: &State, url: &str) -> Result<Value, String> {
    let r = state.http.get(url).header("User-Agent", "rspanel").timeout(Duration::from_secs(40)).send().await.map_err(|_| "no answer".to_string())?;
    let r = r.error_for_status().map_err(|e| e.status().map_or("no answer".into(), |s| s.to_string()))?;
    r.json().await.map_err(|_| "unreadable answer".into())
}

async fn detail(state: &State, id: &str, modified: &str) -> Option<Value> {
    if let Some((m, v)) = DETAILS.lock().unwrap().as_ref().and_then(|d| d.get(id)) {
        if m == modified {
            return Some(v.clone());
        }
    }
    let mut v = get(state, &format!("{OSV}/vulns/{id}")).await.ok()?;
    if severity(&v).is_none() {
        // Debian leaves the rating to the original record.
        let cve = v["upstream"].as_array().into_iter().flatten().filter_map(Value::as_str).find(|u| u.starts_with("CVE-")).map(str::to_string);
        if let Some(up) = match cve { Some(c) => get(state, &format!("{OSV}/vulns/{c}")).await.ok(), None => None } {
            v["severity"] = up["severity"].clone();
        }
    }
    // Only what is used later; full records list every version ever built.
    let slim = json!({ "id": v["id"], "details": short(v["details"].as_str().or(v["summary"].as_str()).unwrap_or("")), "published": v["published"], "upstream": v["upstream"], "severity": v["severity"],
        "affected": v["affected"].as_array().into_iter().flatten().map(|a| json!({ "package": a["package"], "ranges": a["ranges"] })).collect::<Vec<_>>() });
    DETAILS.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.into(), (modified.into(), slim.clone()));
    Some(slim)
}

fn from_osv(t: &Target, v: &Value) -> Option<Finding> {
    let Lookup::Osv(eco, name, version) = &t.lookup else { return None };
    let id = v["upstream"].as_array().into_iter().flatten().filter_map(Value::as_str).find(|u| u.starts_with("CVE-")).or(v["id"].as_str())?;
    let fixed = v["affected"].as_array()?.iter()
        .filter(|a| a["package"]["ecosystem"] == eco.as_str() && a["package"]["name"] == name.as_str())
        .flat_map(|a| a["ranges"].as_array().into_iter().flatten())
        .flat_map(|r| r["events"].as_array().into_iter().flatten())
        .find_map(|e| e["fixed"].as_str());
    let (severity, score) = severity(v).unwrap_or(("unknown".into(), None));
    let distro = eco.split(':').next().unwrap_or("");
    Some(Finding {
        id: id.into(), product: t.product.clone(), package: name.clone(), installed: version.clone(), fixed: fixed.map(Into::into), severity, score,
        summary: short(v["details"].as_str().unwrap_or("")), published: v["published"].as_str().unwrap_or("").into(), exploited: false,
        source: format!("{distro}, OSV.dev"),
        url: match distro { "Ubuntu" => format!("https://ubuntu.com/security/{id}"), _ => format!("https://security-tracker.debian.org/tracker/{id}") },
    })
}

async fn osv(state: &State, targets: &[&Target]) -> Result<Vec<Finding>, String> {
    if targets.is_empty() {
        return Ok(vec![]);
    }
    let mut hits: Vec<(usize, String, String)> = Vec::new();
    let mut ask: Vec<(usize, Option<String>)> = (0..targets.len()).map(|i| (i, None)).collect();
    // Long answers come in pages.
    for _ in 0..10 {
        let queries: Vec<Value> = ask.iter().map(|(i, page)| {
            let Lookup::Osv(eco, name, version) = &targets[*i].lookup else { return Value::Null };
            let mut q = json!({ "package": { "name": name, "ecosystem": eco }, "version": version });
            if let Some(p) = page { q["page_token"] = json!(p); }
            q
        }).collect();
        let r = state.http.post(format!("{OSV}/querybatch")).header("User-Agent", "rspanel").timeout(Duration::from_secs(60)).json(&json!({ "queries": queries })).send().await.map_err(|_| "no answer".to_string())?;
        let r: Value = r.error_for_status().map_err(|e| e.status().map_or("no answer".into(), |s| s.to_string()))?.json().await.map_err(|_| "unreadable answer".to_string())?;
        let mut next = Vec::new();
        for ((i, _), res) in ask.iter().zip(r["results"].as_array().into_iter().flatten()) {
            for v in res["vulns"].as_array().into_iter().flatten() {
                hits.push((*i, v["id"].as_str().unwrap_or("").into(), v["modified"].as_str().unwrap_or("").into()));
            }
            if let Some(p) = res["next_page_token"].as_str() {
                next.push((*i, Some(p.to_string())));
            }
        }
        if next.is_empty() {
            break;
        }
        ask = next;
    }
    let total = hits.len();
    // Newest ids first, in case there are more than one pass may fetch.
    hits.sort_by(|a, b| b.1.cmp(&a.1));
    hits.truncate(MAX_DETAILS);
    let found: Vec<Option<Finding>> = futures_util::stream::iter(hits)
        .map(|(i, id, modified)| async move { from_osv(targets[i], &detail(state, &id, &modified).await?) })
        .buffer_unordered(8)
        .collect()
        .await;
    if total > 0 && found.iter().all(Option::is_none) {
        return Err("the details could not be read".into());
    }
    Ok(found.into_iter().flatten().collect())
}

// ---------------- NVD ----------------

fn numbers(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect()
}
fn cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (numbers(a), numbers(b));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a.cmp(&b)
}

/// Does this record name our version? The search answers with every record that
/// mentions the product, so each range is checked here. Returns the first
/// version that is no longer affected, when known.
fn nvd_affects(cve: &Value, names: &[&str], version: &str) -> Option<Option<String>> {
    let nodes = cve["configurations"].as_array()?.iter().flat_map(|c| c["nodes"].as_array().into_iter().flatten());
    for m in nodes.flat_map(|n| n["cpeMatch"].as_array().into_iter().flatten()) {
        let parts: Vec<&str> = m["criteria"].as_str().unwrap_or("").split(':').collect();
        if m["vulnerable"] != true || parts.len() < 7 || !names.contains(&format!("{}:{}", parts[3], parts[4]).as_str()) {
            continue;
        }
        let bound = |k: &str| m[k].as_str();
        let exact = parts[5] != "*" && parts[5] != "-";
        let ranged = ["versionStartIncluding", "versionStartExcluding", "versionEndIncluding", "versionEndExcluding"].iter().any(|k| bound(k).is_some());
        // A record that names no version at all says nothing about this one.
        let hit = if exact { (parts[6] == "*" || parts[6] == "-") && cmp(parts[5], version).is_eq() } else {
            ranged && bound("versionStartIncluding").is_none_or(|b| cmp(version, b).is_ge()) && bound("versionStartExcluding").is_none_or(|b| cmp(version, b).is_gt())
                && bound("versionEndIncluding").is_none_or(|b| cmp(version, b).is_le()) && bound("versionEndExcluding").is_none_or(|b| cmp(version, b).is_lt())
        };
        if hit {
            return Some(bound("versionEndExcluding").map(Into::into));
        }
    }
    None
}

fn from_nvd(t: &Target, cve: &Value) -> Option<Finding> {
    let Lookup::Nvd(names, version) = &t.lookup else { return None };
    if cve["vulnStatus"] == "Rejected" || cve["cveTags"].as_array().into_iter().flatten().any(|x| x["tags"].as_array().is_some_and(|x| x.iter().any(|x| x == "disputed"))) {
        return None;
    }
    let fixed = nvd_affects(cve, names, version)?;
    let id = cve["id"].as_str()?;
    let score = ["cvssMetricV31", "cvssMetricV30", "cvssMetricV40", "cvssMetricV2"].iter().find_map(|k| cve["metrics"][*k].as_array()?.iter().find_map(|m| m["cvssData"]["baseScore"].as_f64()));
    let text = cve["descriptions"].as_array().into_iter().flatten().find(|d| d["lang"] == "en").and_then(|d| d["value"].as_str()).unwrap_or("");
    Some(Finding {
        id: id.into(), product: t.product.clone(), package: t.package.clone(), installed: version.clone(), fixed, severity: score.map_or("unknown", level).into(), score,
        summary: short(text), published: cve["published"].as_str().unwrap_or("").into(), exploited: false, source: "NVD".into(), url: format!("https://nvd.nist.gov/vuln/detail/{id}"),
    })
}

async fn nvd(state: &State, t: &Target) -> Result<Vec<Finding>, String> {
    let Lookup::Nvd(names, version) = &t.lookup else { return Ok(vec![]) };
    let mut out: Vec<Finding> = Vec::new();
    for name in *names {
        let mut start = 0u64;
        loop {
            let url = format!("{NVD}?virtualMatchString=cpe:2.3:a:{name}:{version}&resultsPerPage=1000&startIndex={start}");
            let r = get(state, &url).await;
            tokio::time::sleep(NVD_PAUSE).await;
            let r = match r {
                Ok(r) => r,
                // 404 is how the NVD says that it does not know a product.
                Err(e) if e.starts_with("404") => break,
                Err(e) => return Err(e),
            };
            for v in r["vulnerabilities"].as_array().into_iter().flatten() {
                if let Some(f) = from_nvd(t, &v["cve"]) {
                    if !out.iter().any(|o| o.id == f.id) {
                        out.push(f);
                    }
                }
            }
            start += 1000;
            if start >= r["totalResults"].as_u64().unwrap_or(0) || start >= 5000 {
                break;
            }
        }
    }
    Ok(out)
}

// ---------------- a pass ----------------

fn rank(s: &str) -> u8 {
    match s { "critical" => 4, "high" => 3, "medium" => 2, "low" => 1, _ => 0 }
}

async fn run_scan(state: &State) -> Res<Report> {
    // As an administrator: websites of private accounts stay out of it.
    let targets = ACTOR.scope(Actor::Admin, inventory(state)).await?;
    let (distro, other): (Vec<&Target>, Vec<&Target>) = targets.iter().partition(|t| matches!(t.lookup, Lookup::Osv(..)));
    let old = report(state);
    let mut rep = Report { at: chrono::Utc::now().timestamp(), ..Default::default() };
    rep.checked = targets.iter().map(|t| match &t.lookup {
        Lookup::Osv(eco, _, v) => (t.product.clone(), v.clone(), format!("{} via OSV.dev", eco.replace(':', " "))),
        Lookup::Nvd(_, v) => (t.product.clone(), v.clone(), "NVD".into()),
    }).collect();
    let (kev, a) = tokio::join!(get(state, KEV), osv(state, &distro));
    // A source that does not answer keeps its previous findings.
    match a {
        Ok(f) => rep.findings.extend(f),
        Err(e) => {
            rep.errors.push(format!("OSV.dev: {e}"));
            rep.findings.extend(old.findings.iter().filter(|f| f.source.ends_with("OSV.dev") && distro.iter().any(|t| t.product == f.product)).cloned());
        }
    }
    for t in other {
        match nvd(state, t).await {
            Ok(f) => rep.findings.extend(f),
            Err(e) => {
                rep.errors.push(format!("NVD, {}: {e}", t.product));
                rep.findings.extend(old.findings.iter().filter(|f| f.source == "NVD" && f.product == t.product).cloned());
            }
        }
    }
    match kev {
        Ok(k) => {
            let used: HashSet<&str> = k["vulnerabilities"].as_array().into_iter().flatten().filter_map(|v| v["cveID"].as_str()).collect();
            for f in &mut rep.findings {
                f.exploited = used.contains(f.id.as_str());
            }
        }
        Err(e) => {
            rep.errors.push(format!("CISA: {e}"));
            let used: HashSet<&str> = old.findings.iter().filter(|f| f.exploited).map(|f| f.id.as_str()).collect();
            for f in &mut rep.findings {
                f.exploited = used.contains(f.id.as_str());
            }
        }
    }
    rep.findings.sort_by(|a, b| (b.exploited, rank(&b.severity), &b.published).cmp(&(a.exploited, rank(&a.severity), &a.published)));
    state.db.set_setting(RESULT, &serde_json::to_string(&rep)?)?;
    Ok(rep)
}

/// Start a pass in the background; false when one is already running.
pub fn scan(state: &State) -> bool {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return false;
    }
    let s = state.clone();
    tokio::spawn(async move {
        struct Done;
        impl Drop for Done {
            fn drop(&mut self) {
                RUNNING.store(false, Ordering::SeqCst);
            }
        }
        let _done = Done;
        if let Err(e) = run_scan(&s).await {
            eprintln!("vulnerability check: {e}");
        }
    });
    true
}

pub async fn run(state: State) {
    tokio::time::sleep(Duration::from_secs(120)).await;
    loop {
        if settings(&state).enabled && chrono::Utc::now().timestamp() - report(&state).at >= EVERY {
            scan(&state);
        }
        tokio::time::sleep(Duration::from_secs(1800)).await;
    }
}

/// Alerts: (key, severity, title, detail). One per product, named after its
/// newest serious vulnerability, so a new one is announced and a long list of
/// old ones is not repeated one by one.
pub fn alerts(state: &State) -> Vec<(String, &'static str, String, String)> {
    let s = settings(state);
    if !s.enabled {
        return vec![];
    }
    group(&report(state).findings, &s.ignored)
}
fn group(findings: &[Finding], ignored: &[String]) -> Vec<(String, &'static str, String, String)> {
    let mut by: Vec<(&str, Vec<&Finding>)> = Vec::new();
    for f in findings.iter().filter(|f| (f.exploited || rank(&f.severity) >= 3) && !ignored.contains(&f.id)) {
        match by.iter_mut().find(|b| b.0 == f.product) {
            Some(b) => b.1.push(f),
            None => by.push((&f.product, vec![f])),
        }
    }
    by.into_iter().map(|(product, list)| {
        let newest = list.iter().max_by(|a, b| (&a.published, &a.id).cmp(&(&b.published, &b.id))).expect("not empty");
        let used = list.iter().any(|f| f.exploited);
        let more = if list.len() > 1 { format!(" and {} more", list.len() - 1) } else { String::new() };
        let fix = match &newest.fixed { Some(v) => format!("Fixed in {v}."), None => "No fixed version is known yet.".into() };
        (
            format!("cve:{product}:{}", newest.id),
            if used || list.iter().any(|f| f.severity == "critical") { "critical" } else { "warning" },
            format!("Vulnerability in {product}"),
            format!("{}{more}. Installed: {}. {fix}{}", newest.id, newest.installed, if used { " Attackers already use it." } else { "" }),
        )
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_follow_the_standard() {
        for (v, s) in [("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H", 9.8), ("CVSS:3.1/AV:N/AC:L/PR:N/UI:R/S:C/C:L/I:L/A:N", 6.1), ("CVSS:3.1/AV:L/AC:H/PR:L/UI:N/S:U/C:N/I:N/A:H", 4.7), ("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H", 10.0), ("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:N/I:N/A:N", 0.0)] {
            assert_eq!(cvss3(v), Some(s), "{v}");
        }
        assert_eq!(cvss3("CVSS:4.0/AV:N"), None);
    }

    #[test]
    fn systems() {
        assert_eq!(ecosystem("ID=ubuntu\nVERSION_ID=\"24.04\"\nVERSION=\"24.04.1 LTS (Noble Numbat)\"").as_deref(), Some("Ubuntu:24.04:LTS"));
        assert_eq!(ecosystem("ID=ubuntu\nVERSION_ID=\"25.10\"\nVERSION=\"25.10 (Q)\"").as_deref(), Some("Ubuntu:25.10"));
        assert_eq!(ecosystem("ID=debian\nVERSION_ID=\"12\"").as_deref(), Some("Debian:12"));
        assert_eq!(ecosystem("ID=fedora\nVERSION_ID=43"), None);
    }

    #[test]
    fn nvd_ranges_are_checked_here() {
        let c = |m: Value| json!({ "configurations": [{ "nodes": [{ "cpeMatch": [m] }] }] });
        let n = &["php:php"][..];
        let range = c(json!({ "vulnerable": true, "criteria": "cpe:2.3:a:php:php:*:*:*:*:*:*:*:*", "versionStartIncluding": "8.3.0", "versionEndExcluding": "8.3.12" }));
        assert_eq!(nvd_affects(&range, n, "8.3.10"), Some(Some("8.3.12".into())));
        assert_eq!(nvd_affects(&range, n, "8.3.12"), None);
        assert_eq!(nvd_affects(&range, n, "8.2.30"), None);
        assert_eq!(nvd_affects(&range, &["nginx:nginx"], "8.3.10"), None);
        let old = c(json!({ "vulnerable": true, "criteria": "cpe:2.3:a:php:php:1.0:*:*:*:*:*:*:*" }));
        assert_eq!(nvd_affects(&old, n, "8.3.10"), None);
        assert_eq!(nvd_affects(&old, n, "1.0"), Some(None));
        // Without any version the record would match everything.
        assert_eq!(nvd_affects(&c(json!({ "vulnerable": true, "criteria": "cpe:2.3:a:php:php:-:*:*:*:*:*:*:*" })), n, "8.3.10"), None);
        // A release candidate is not the release.
        assert_eq!(nvd_affects(&c(json!({ "vulnerable": true, "criteria": "cpe:2.3:a:php:php:8.3.10:rc1:*:*:*:*:*:*" })), n, "8.3.10"), None);
    }

    #[test]
    fn a_new_vulnerability_makes_a_new_alert() {
        let f = |id: &str, sev: &str, day: &str| Finding { id: id.into(), product: "Nginx".into(), severity: sev.into(), published: day.into(), ..Default::default() };
        let one = group(&[f("CVE-2026-1", "high", "2026-01-01"), f("CVE-2026-9", "medium", "2026-09-01")], &[]);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].0, "cve:Nginx:CVE-2026-1");
        let two = group(&[f("CVE-2026-1", "high", "2026-01-01"), f("CVE-2026-5", "critical", "2026-05-01")], &[]);
        assert_eq!((two[0].0.as_str(), two[0].1), ("cve:Nginx:CVE-2026-5", "critical"));
        assert!(group(&[f("CVE-2026-1", "high", "")], &["CVE-2026-1".into()]).is_empty());
    }
}
