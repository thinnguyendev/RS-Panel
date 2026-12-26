//! Web application firewall: Nginx refuses requests that look for secrets, try
//! known attacks or come from unwanted crawlers, before a website sees them.
//!
//! The rules are `map` blocks in one file of their own. A website takes part
//! through a single marked line after each `server_name`, so configurations
//! made by hand keep everything else and can be put back exactly.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::{cmd, hosting, shield};

const SETTINGS: &str = "waf";
const MARK: &str = " # rspanel-waf";
const LOG_LIMIT: u64 = 20 << 20;
/// How much of the end of the log one look at the page reads.
const LOG_READ: u64 = 8 << 20;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Off,
    /// Only written to the log.
    Watch,
    Block,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Waf {
    pub sites: BTreeMap<String, Mode>,
    /// For websites created from now on.
    pub new_sites: Mode,
    pub probe: bool,
    pub inject: bool,
    pub scanner: bool,
    pub ai: bool,
    pub ai_search: bool,
    pub seo: bool,
    pub library: bool,
    pub empty: bool,
    /// Parts of a User-Agent, and paths ("/x", "/x*", "example.com/x*").
    pub agents: Vec<String>,
    pub paths: Vec<String>,
    /// Paths that are never checked.
    pub skip: Vec<String>,
}
impl Default for Waf {
    fn default() -> Self {
        Waf { sites: BTreeMap::new(), new_sites: Mode::Off, probe: true, inject: true, scanner: true, ai: true, ai_search: false, seo: true, library: false, empty: false, agents: vec![], paths: vec![], skip: vec![] }
    }
}
impl Waf {
    fn needed(&self) -> bool {
        self.new_sites != Mode::Off || self.sites.values().any(|m| *m != Mode::Off)
    }
    fn mode(&self, site: &str) -> Mode {
        self.sites.get(site).copied().unwrap_or_default()
    }
    fn check(&mut self) -> Res<()> {
        for l in [&mut self.agents, &mut self.paths, &mut self.skip] {
            *l = l.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            l.dedup();
            if l.len() > 200 {
                return Err(AppError::bad("a list can have at most 200 lines"));
            }
        }
        if let Some(a) = self.agents.iter().find(|a| a.len() < 3 || a.len() > 100 || !clean(a)) {
            return Err(AppError::bad(format!("“{a}” cannot be used: enter 3 to 100 plain characters of the crawler's name")));
        }
        for p in self.paths.iter().chain(&self.skip) {
            let (host, path) = p.split_at(p.find('/').unwrap_or(p.len()));
            if path.is_empty() || p.len() > 300 || !clean(p) || !(host.is_empty() || hosting::valid_domain(host)) {
                return Err(AppError::bad(format!("“{p}” is not a path: write it like /shop/import, /api/* or example.com/api/*")));
            }
        }
        if let Some(p) = self.paths.iter().find(|p| p[p.find('/').unwrap_or(0)..].chars().all(|c| matches!(c, '/' | '*'))) {
            return Err(AppError::bad(format!("“{p}” would block a whole website; pause the website instead")));
        }
        Ok(())
    }
}

/// Everything is escaped as well; this only keeps surprises out of the file.
fn clean(s: &str) -> bool {
    !s.chars().any(|c| c.is_control() || matches!(c, '"' | '\'' | '\\' | '$' | '{' | '}' | '`'))
}

pub fn load(state: &State) -> Waf {
    state.db.get_setting(SETTINGS).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
fn store(state: &State, w: &Waf) -> Res<()> {
    Ok(state.db.set_setting(SETTINGS, &serde_json::to_string(w)?)?)
}

// ---------------- rules ----------------

/// Files nobody links to: secrets, repositories, dumps, and doors of software
/// that scanners try on every address. Matched against the decoded path.
const PROBE: &[&str] = &[
    r"/\.(env[a-z0-9_]*|git|gitignore|gitconfig|gitlab-ci|svn|hg|bzr|aws|azure|ssh|docker|dockercfg|kube|npmrc|pypirc|netrc|pgpass|my\.cnf|ds_store|htaccess|htpasswd|bash_history|bashrc|zsh_history|mysql_history|idea|vscode|travis|terraform|config|credentials|secrets?)([^a-z0-9]|$)",
    r"\.(sql|sqlite3?|bak|old|orig|save|swp|swo|mdb|pem|ppk|p12|pfx|jks|kdbx)(\.(gz|bz2|xz|zip|7z))?$",
    r"/(backups?|dump|db|database|mysql|www|wwwroot|public_html|htdocs|website)[-_.0-9]*\.(zip|rar|7z|tar|tgz|gz|bz2|xz|tar\.(gz|bz2|xz))$",
    r"\.(php|ini|inc|ya?ml|json|conf|env)(~|[._-](bak|old|orig|save|txt|swp|dist|sample|copy|[0-9]+))$",
    r"/(id_(rsa|dsa|ecdsa|ed25519)(\.pub)?|(server|private|privkey)\.key)$",
    r"/(docker-compose[^/]*\.ya?ml|dockerfile|composer\.(json|lock)|web\.config|credentials\.(json|csv|ya?ml)|secrets?\.(json|ya?ml)|appsettings[^/]*\.json|sftp-config\.json|terraform\.tfstate|(php_?)?info\.php)$",
    r"/(vendor/phpunit|phpunit/|_ignition/|telescope/requests|boaform/|hnap1|actuator(/|$)|solr/admin|manager/html|cgi-bin/(luci|\.|bash|sh|php)|server-(status|info)$|\+cscoe\+|jmx-console|invoker/|eval-stdin)",
    r"/(c99|r57|wso[0-9]*|b374k|(web)?shell[0-9]*|alfa[a-z]*|cmd)\.php$",
    r"/wp-content/(uploads|cache)/.*\.ph(p[0-9]?|tml|ar)$",
];

/// Attacks in the address as it was sent, so still percent-encoded.
/// The body of a request is not read.
const INJECT: &[&str] = &[
    r"((\.|%2e|%252e){2}(/|%2f|%5c|%252f|%255c)){2}",
    r"(etc(/|%2f)+(passwd|shadow)|proc(/|%2f)+self|win\.ini|boot\.ini|%00)",
    r"union(\+|%20|%09|%0[ad]|/\*[^&]*\*/)+((all|distinct)(\+|%20|%09|%0[ad]|/\*[^&]*\*/)+)?(\(|%28)*select",
    r"(information_schema|(sleep|benchmark|pg_sleep|extractvalue|updatexml|load_file)(\(|%28)|waitfor(\+|%20)+delay|into(\+|%20)+(out|dump)file)",
    r"('|%27)(\+|%20)*(or|and)(\+|%20)+('|%27|\(|%28)*[0-9]",
    r"(<|%3c)(script|iframe|svg(/|\+|%20)|img[^&]*onerror)",
    r"(\$|%24)(\{|%7b)(jndi|env|sys|lower|upper|(:|%3a))",
    r"(php|phar|expect|data)(:|%3a)(//|%2f%2f)",
    r"(allow_url_include|auto_prepend_file|call_user_func_array|(base64_decode|shell_exec|passthru|eval|system)(\(|%28))",
    r"(;|%3b|\||%7c|`|%60)(\+|%20)*(wget|curl|bash|chmod|busybox|nc)(\+|%20)",
];

const SCANNER: &str = r"(sqlmap|nikto|nmap|masscan|zgrab|nuclei|wpscan|dirbuster|gobuster|ffuf|feroxbuster|acunetix|nessus|openvas|netsparker|w3af|havij|zmeu|morfeus|l9explore|l9tcpid|leakix|censys|shodan|expanse|internetmeasurement|internet-measurement|jndi:|\(\) *\{)";
const AI: &str = r"(gptbot|claudebot|anthropic-ai|claude-web|ccbot|bytespider|meta-externalagent|facebookbot|amazonbot|cohere-|diffbot|imagesiftbot|omgili|timpibot|ai2bot|img2dataset|pangubot)";
const AI_SEARCH: &str = r"(chatgpt-user|oai-searchbot|claude-user|claude-searchbot|perplexitybot|perplexity-user|duckassistbot|youbot|meta-externalfetcher|mistralai-user)";
const SEO: &str = r"(ahrefs|semrush|mj12bot|dotbot|blexbot|dataforseo|serpstat|seekport|barkrowler|megaindex|zoominfobot|rogerbot|linkpadbot|siteauditbot)";
const LIBRARY: &str = r"(^(curl|wget|python|aiohttp|httpx|go-http-client|java/|okhttp|axios|node|undici|libwww|lwp|ruby|php/|guzzle|apache-httpclient|httrack|scrapy)|headlesschrome|phantomjs|scrapy|colly|puppeteer|playwright)";

/// Every rule, in the order in which it names a request.
const RULES: &[&str] = &["custom", "scanner", "probe", "inject", "ai", "aisearch", "seo", "library", "empty"];

fn literal(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || !c.is_ascii() || matches!(c, ' ' | '/' | '-' | '_') { c.to_string() } else { format!("\\{c}") }).collect()
}
fn path_rule(p: &str) -> String {
    let (host, path) = p.split_at(p.find('/').unwrap_or(0));
    let host = if host.is_empty() { "[^/]*".into() } else { literal(&host.to_lowercase()) };
    format!("^{host}{}$", path.split('*').map(literal).collect::<Vec<_>>().join(".*"))
}

fn log_path(state: &State) -> PathBuf {
    let d = Path::new(&state.cfg.data_dir);
    d.canonicalize().unwrap_or_else(|_| d.into()).join("waf.log")
}
fn guard_dir(state: &State) -> PathBuf {
    let d = Path::new(&state.cfg.data_dir);
    d.canonicalize().unwrap_or_else(|_| d.into()).join("waf")
}
fn rules_file(state: &State) -> Option<PathBuf> {
    state.cfg.hosting.as_ref().filter(|h| Path::new(&h.nginx_bin).exists()).map(|h| Path::new(&h.vhost_dir).join("0-rspanel-waf.conf"))
}

fn rules(w: &Waf, trusted: &[String]) -> String {
    let mut out = String::from("# Written by RS Panel (Firewall, Website protection). Changes here are overwritten.\n");
    let mut trusted: Vec<&String> = trusted.iter().collect();
    trusted.sort();
    trusted.dedup();
    out += "geo $rspanel_waf_trusted {\n    default 0;\n";
    for t in trusted {
        out += &format!("    {t} 1;\n");
    }
    out += "}\n";
    let mut map = |from: &str, to: &str, default: &str, lines: Vec<(String, &str)>| {
        out += &format!("map {from} ${to} {{\n    default \"{default}\";\n");
        for (r, v) in lines {
            // Nginx does not try patterns on an empty value.
            let mark = if r.is_empty() { "" } else { "~" };
            out += &format!("    \"{mark}{r}\" \"{v}\";\n");
        }
        out += "}\n";
    };
    // Crawlers may always read what they are allowed to do.
    let always = ["^[^/]*/robots\\.txt$".to_string(), "^[^/]*/\\.well-known/acme-challenge/".into()];
    map("\"$host$uri\"", "rspanel_waf_skip", "0", always.into_iter().chain(w.skip.iter().map(|p| path_rule(p))).map(|r| (r, "1")).collect());
    let mut agents: Vec<(String, &str)> = w.agents.iter().map(|a| (format!("*{}", literal(a)), "custom")).collect();
    for (on, r, v) in [(w.scanner, SCANNER, "scanner"), (w.ai, AI, "ai"), (w.ai_search, AI_SEARCH, "aisearch"), (w.seo, SEO, "seo"), (w.library, LIBRARY, "library")] {
        if on {
            agents.push((format!("*{r}"), v));
        }
    }
    if w.empty {
        agents.extend([(String::new(), "empty"), ("^-$".into(), "empty")]);
    }
    map("$http_user_agent", "rspanel_waf_agent", "", agents);
    let mut paths: Vec<(String, &str)> = w.paths.iter().map(|p| (path_rule(p), "custom")).collect();
    if w.probe {
        paths.extend(PROBE.iter().map(|r| (format!("*{r}"), "probe")));
    }
    map("\"$host$uri\"", "rspanel_waf_path", "", paths);
    map("$request_uri", "rspanel_waf_query", "", if w.inject { INJECT.iter().map(|r| (format!("*{r}"), "inject")).collect() } else { vec![] });
    let order = [("^1".to_string(), ""), ("^0\\|1".into(), "")].into_iter().chain(RULES.iter().map(|r| (format!("\\|{r}(\\||$)"), *r)));
    map("\"$rspanel_waf_trusted|$rspanel_waf_skip|$rspanel_waf_agent|$rspanel_waf_path|$rspanel_waf_query\"", "rspanel_waf_rule", "", order.collect());
    for m in ["block", "watch"] {
        out += &format!("log_format rspanel_waf_{m} '$time_iso8601\\t$rspanel_waf_rule\\t{m}\\t$remote_addr\\t$server_name\\t$request_method\\t$request_uri\\t$http_user_agent';\n").replace("\\t", "\t");
    }
    out
}

/// The files a website's line points to. "quiet" is for server blocks without
/// a log of their own, where adding one would switch off the inherited log.
fn guards(state: &State) -> Vec<(PathBuf, String)> {
    let (d, log) = (guard_dir(state), log_path(state));
    let line = |m: &str| format!("access_log {} rspanel_waf_{m} if=$rspanel_waf_rule;\n", log.display());
    let refuse = "if ($rspanel_waf_rule) {\n    return 403;\n}\n";
    vec![
        (d.join("block.conf"), format!("{refuse}{}", line("block"))),
        (d.join("block-quiet.conf"), refuse.into()),
        // The rule is decided here, before a rewrite can change the path.
        (d.join("watch.conf"), format!("if ($rspanel_waf_rule) {{\n    set $rspanel_waf_seen 1;\n}}\n{}", line("watch"))),
    ]
}

// ---------------- websites ----------------

fn insert(content: &str, mode: Mode, dir: &Path) -> String {
    let ours = content.contains("Managed by RSPanel");
    let lines: Vec<&str> = content.lines().filter(|l| !l.ends_with(MARK)).collect();
    let named = |l: &str| l.trim_start().starts_with("server_name ");
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        out += l;
        out.push('\n');
        if mode == Mode::Off || !named(l) || !l.trim_end().ends_with(';') {
            continue;
        }
        let logged = ours || lines[i + 1..].iter().take_while(|l| !named(l)).any(|l| l.trim_start().starts_with("access_log "));
        let file = match (mode, logged) {
            (Mode::Block, true) => "block.conf",
            (Mode::Block, false) => "block-quiet.conf",
            (_, true) => "watch.conf",
            _ => continue,
        };
        out += &format!("{}include {}/{file};{MARK}\n", &l[..l.len() - l.trim_start().len()], dir.display());
    }
    out
}

/// A website's configuration with its current protection.
pub fn protect(state: &State, site: &str, content: &str) -> String {
    let mode = load(state).mode(site);
    if mode == Mode::Off && !content.contains(MARK) {
        return content.into();
    }
    insert(content, mode, &guard_dir(state))
}

/// Write all files, let Nginx judge the result, and put everything back if it
/// refuses. `None` removes a file.
async fn write_all(state: &State, files: Vec<(PathBuf, Option<String>)>) -> Res<()> {
    let mut before = vec![];
    let result = async {
        for (p, text) in &files {
            let old = std::fs::read_to_string(p).ok();
            if old == *text {
                continue;
            }
            before.push((p.clone(), old));
            match text {
                Some(t) => {
                    if let Some(d) = p.parent() {
                        std::fs::create_dir_all(d)?;
                    }
                    std::fs::write(p, t)?;
                }
                None => std::fs::remove_file(p)?,
            }
        }
        if before.is_empty() { Ok(()) } else { hosting::nginx_reload(state).await }
    }
    .await;
    if result.is_err() {
        for (p, old) in before.iter().rev() {
            let _ = match old {
                Some(t) => std::fs::write(p, t),
                None => std::fs::remove_file(p),
            };
        }
    }
    result
}

fn base_files(state: &State, w: &Waf) -> Res<Vec<(PathBuf, Option<String>)>> {
    let file = rules_file(state).ok_or_else(|| AppError::bad("Nginx is not set up on this server"))?;
    let mut all: Vec<(PathBuf, Option<String>)> = guards(state).into_iter().map(|(p, t)| (p, Some(t))).collect();
    all.push((file, Some(rules(w, &shield::load(state).allow))));
    let log = log_path(state);
    if !log.exists() {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(&log)?;
    }
    Ok(all)
}

pub async fn save(state: &State, mut w: Waf) -> Res<()> {
    let _one = hosting::EDIT.lock().await;
    w.check()?;
    let sites = hosting::all_sites(state)?;
    // A website made after the page was opened keeps what it got.
    for (n, m) in load(state).sites {
        w.sites.entry(n).or_insert(m);
    }
    w.sites.retain(|n, _| sites.iter().any(|s| s.name == *n));
    if rules_file(state).is_none() {
        return if w.needed() { Err(AppError::bad("Nginx is not set up on this server")) } else { store(state, &w) };
    }
    // The rules stay in place when everything is off: they do nothing alone,
    // and a restored copy of a website's configuration may still use them.
    let used = w.needed() || rules_file(state).is_some_and(|p| p.exists());
    let mut files = if used { base_files(state, &w)? } else { vec![] };
    let dir = guard_dir(state);
    for s in &sites {
        // A paused website answers every request with a page of its own.
        if s.state != "active" {
            continue;
        }
        let Some(path) = hosting::site_file(state, &s.name) else { continue };
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let mode = w.mode(&s.name);
        if mode != Mode::Off || text.contains(MARK) {
            files.push((path, Some(insert(&text, mode, &dir))));
        }
    }
    write_all(state, files).await?;
    store(state, &w)
}

/// For a website that is about to be created.
pub async fn adopt(state: &State, site: &str) -> Res<()> {
    let mut w = load(state);
    if w.new_sites == Mode::Off {
        w.sites.remove(site);
        return store(state, &w);
    }
    write_all(state, base_files(state, &w)?).await?;
    w.sites.insert(site.into(), w.new_sites);
    store(state, &w)
}
pub fn forget(state: &State, site: &str) {
    let mut w = load(state);
    if w.sites.remove(site).is_some() {
        let _ = store(state, &w);
    }
}

/// The list of trusted addresses changed.
pub async fn refresh(state: &State) -> Res<()> {
    let _one = hosting::EDIT.lock().await;
    let w = load(state);
    if rules_file(state).is_some_and(|p| p.exists()) { write_all(state, base_files(state, &w)?).await } else { Ok(()) }
}

/// Before the panel's folder is deleted nothing may point into it.
pub async fn set_all(state: &State, mode: Mode) -> Res<usize> {
    let sites = hosting::all_sites(state)?;
    let w = Waf { sites: sites.iter().map(|s| (s.name.clone(), mode)).collect(), new_sites: mode, ..load(state) };
    save(state, w).await?;
    if mode == Mode::Off {
        if let Some(p) = rules_file(state).filter(|p| p.exists()) {
            write_all(state, vec![(p, None)]).await?;
        }
    }
    Ok(sites.len())
}

// ---------------- the log ----------------

pub struct Hit<'a> {
    pub time: chrono::DateTime<chrono::FixedOffset>,
    pub rule: &'a str,
    pub mode: &'a str,
    pub address: &'a str,
    pub site: &'a str,
    pub method: &'a str,
    pub uri: &'a str,
    pub agent: &'a str,
}
fn parse(line: &str) -> Option<Hit<'_>> {
    let mut f = line.splitn(8, '\t');
    Some(Hit { time: chrono::DateTime::parse_from_rfc3339(f.next()?).ok()?, rule: f.next()?, mode: f.next()?, address: f.next()?, site: f.next()?, method: f.next()?, uri: f.next()?, agent: f.next()? })
}

/// The newest part of the log, and whether something older was left out.
fn read_log(state: &State) -> (String, bool) {
    let path = log_path(state);
    let (mut text, mut left, mut cut) = (String::new(), LOG_READ, false);
    for p in [path.clone(), path.with_extension("log.1")] {
        let Ok(mut f) = std::fs::File::open(&p) else { continue };
        let size = f.metadata().map(|m| m.len()).unwrap_or(0);
        let take = size.min(left);
        cut |= take < size;
        let mut b = vec![];
        if f.seek(SeekFrom::Start(size - take)).is_ok() && f.take(take).read_to_end(&mut b).is_ok() {
            text = format!("{}{text}", String::from_utf8_lossy(&b));
        }
        left -= take;
    }
    (text, cut)
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n { s.chars().take(n).chain(['…']).collect() } else { s.into() }
}

fn report(text: &str, since: chrono::DateTime<chrono::Utc>) -> Value {
    let (mut blocked, mut seen) = (0u64, 0u64);
    let (mut by_rule, mut by_site, mut by_address): (HashMap<&str, u64>, HashMap<&str, u64>, HashMap<&str, u64>) = Default::default();
    let mut recent = vec![];
    for h in text.lines().rev().filter_map(parse) {
        if h.time < since {
            continue;
        }
        if h.mode == "block" { blocked += 1 } else { seen += 1 }
        *by_rule.entry(h.rule).or_default() += 1;
        *by_site.entry(h.site).or_default() += 1;
        *by_address.entry(h.address).or_default() += 1;
        if recent.len() < 200 {
            recent.push(json!({ "time": h.time.to_rfc3339(), "rule": h.rule, "mode": h.mode, "address": h.address, "site": h.site, "method": h.method, "uri": short(h.uri, 300), "agent": short(h.agent, 200) }));
        }
    }
    let mut top: Vec<_> = by_address.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    top.truncate(10);
    json!({ "blocked": blocked, "seen": seen, "rules": by_rule, "sites": by_site, "addresses": top.iter().map(|(a, n)| json!({ "address": a, "count": n })).collect::<Vec<_>>(), "recent": recent })
}

pub async fn view(state: &State) -> Res<Value> {
    let w = load(state);
    let sites: Vec<Value> = hosting::all_sites(state)?.iter().map(|s| json!({ "name": s.name, "mode": w.mode(&s.name), "state": s.state })).collect();
    let st = state.clone();
    let (log, cut) = tokio::task::spawn_blocking(move || {
        let (text, cut) = read_log(&st);
        (report(&text, chrono::Utc::now() - chrono::Duration::hours(24)), cut)
    })
    .await
    .map_err(|e| AppError::from(anyhow::anyhow!("{e}")))?;
    Ok(json!({ "settings": w, "sites": sites, "log": log, "log_cut": cut, "nginx": rules_file(state).is_some(), "trusted": shield::load(state).allow }))
}

/// Keeps the log from growing without end.
pub async fn run(state: State) {
    loop {
        tokio::time::sleep(Duration::from_secs(600)).await;
        let path = log_path(&state);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) && std::fs::rename(&path, path.with_extension("log.1")).is_ok() {
            if let Some(h) = &state.cfg.hosting {
                let _ = cmd::run(&h.nginx_bin, &["-s", "reopen", "-c", &h.nginx_conf], Duration::from_secs(30)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HAND: &str = "server\n{\n    listen 80;\n    server_name a.test;\n    location / { return 200; }\n}\nserver {\n\tserver_name b.test;\n\taccess_log /x.log;\n}\n";

    #[test]
    fn a_website_can_be_put_back_exactly() {
        let d = Path::new("/d/waf");
        let on = insert(HAND, Mode::Block, d);
        assert!(on.contains("    include /d/waf/block-quiet.conf; # rspanel-waf\n") && on.contains("\tinclude /d/waf/block.conf; # rspanel-waf\n"));
        assert_eq!(insert(&on, Mode::Block, d), on);
        // Without a log there is nothing to watch.
        assert_eq!(insert(&on, Mode::Watch, d).matches(MARK).count(), 1);
        assert_eq!(insert(&on, Mode::Off, d), HAND);
    }

    #[test]
    fn input_stays_text() {
        let with = |a: &str, p: &str| Waf { agents: vec![a.into()], paths: vec![p.into()], ..Default::default() }.check();
        assert!(with("Bad.Bot (x)", "/old/*").is_ok() && with("BadBot", "example.com/a.php").is_ok());
        for (a, p) in [("a\"b\" x;", "/a"), ("bot\n}", "/a"), ("ab", "/a"), ("bot", "nothing"), ("bot", "/*"), ("bot", "a.test/"), ("bot", "/x\"; }"), ("bot", "a b/x"), ("$host", "/a")] {
            assert!(with(a, p).is_err(), "{a} {p}");
        }
        assert_eq!(path_rule("/a.b/*"), "^[^/]*/a\\.b/.*$");
        assert_eq!(path_rule("X.test/a+"), "^x\\.test/a\\+$");
    }

    #[test]
    fn log_lines() {
        let t = "2026-12-26T10:00:00+07:00\tprobe\tblock\t203.0.113.7\ta.test\tGET\t/.env\tcurl/8\nbroken\n2026-12-26T10:00:01+07:00\tai\twatch\t203.0.113.8\ta.test\tGET\t/\tGPTBot\n2020-01-01T00:00:00Z\tai\tblock\t1.1.1.1\ta.test\tGET\t/\tx\n";
        let r = report(t, chrono::DateTime::parse_from_rfc3339("2026-12-01T00:00:00Z").unwrap().into());
        assert_eq!((r["blocked"].as_u64(), r["seen"].as_u64(), r["sites"]["a.test"].as_u64()), (Some(1), Some(1), Some(2)));
        assert_eq!(r["recent"][0]["rule"], "ai");
    }
}
