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

mod rules;
pub mod traffic;

const SETTINGS: &str = "waf2";
/// Versions before 0.9 had one set of rules for all websites.
const BEFORE: &str = "waf";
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

/// Groups of rules, each on or off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub probe: bool,
    pub inject: bool,
    pub scanner: bool,
    pub ai: bool,
    pub ai_search: bool,
    pub seo: bool,
    pub library: bool,
    pub empty: bool,
}
impl Default for Rules {
    fn default() -> Self {
        Rules { probe: true, inject: true, scanner: true, ai: true, ai_search: false, seo: true, library: false, empty: false }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lists {
    /// Parts of a User-Agent, and paths ("/x", "/x*", "example.com/x*", "~^/x-[0-9]+$").
    pub agents: Vec<String>,
    pub paths: Vec<String>,
    /// Paths that are never checked.
    pub skip: Vec<String>,
}
impl Lists {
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
            if let Some(r) = p.strip_prefix('~') {
                if p.len() > 300 || r.len() < 4 || r.ends_with('\\') || r.contains("(?<") || r.chars().any(|c| c.is_control() || c == '"') {
                    return Err(AppError::bad(format!("“{p}” cannot be used as a pattern")));
                }
                continue;
            }
            let (host, path) = p.split_at(p.find('/').unwrap_or(p.len()));
            if path.is_empty() || p.len() > 300 || !clean(p) || !(host.is_empty() || hosting::valid_domain(host)) {
                return Err(AppError::bad(format!("“{p}” is not a path: write it like /shop/import, /api/* or example.com/api/*")));
            }
        }
        if let Some(p) = self.paths.iter().find(|p| p[p.find('/').unwrap_or(0)..].chars().all(|c| matches!(c, '/' | '*' | '~' | '^' | '.' | '$' | '+' | '(' | ')'))) {
            return Err(AppError::bad(format!("“{p}” would block a whole website; pause the website instead")));
        }
        Ok(())
    }
}

/// What happens when a whole website gets far more requests than usual.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Spike {
    Ignore,
    #[default]
    Notify,
    /// Every new visitor's browser has to pass a small script first.
    Check,
    /// Everybody gets “come back later”.
    Close,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Flood {
    /// Ban addresses that send more pages a minute than `per_minute`.
    pub ban: bool,
    pub per_minute: u32,
    pub ban_minutes: u32,
    pub spike: Spike,
    /// Times the usual number of requests, and never below `floor` a minute.
    pub factor: u32,
    pub floor: u32,
    pub hold_minutes: u32,
}
impl Default for Flood {
    fn default() -> Self {
        Flood { ban: false, per_minute: 200, ban_minutes: 15, spike: Spike::Notify, factor: 5, floor: 600, hold_minutes: 10 }
    }
}
impl Flood {
    fn check(&self) -> Res<()> {
        let ok = (20..=100_000).contains(&self.per_minute) && (1..=10_080).contains(&self.ban_minutes) && (2..=100).contains(&self.factor)
            && (60..=1_000_000).contains(&self.floor) && (1..=1_440).contains(&self.hold_minutes);
        if ok { Ok(()) } else { Err(AppError::bad("one of the numbers is out of range")) }
    }
}

/// One website. What it does not set itself comes from the defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Site {
    pub mode: Mode,
    pub rules: Option<Rules>,
    pub flood: Option<Flood>,
    /// In addition to the lists for every website.
    #[serde(flatten)]
    pub lists: Lists,
    /// Only the mode was given; the rest stays as it is.
    #[serde(skip)]
    only_mode: bool,
}
impl<'de> Deserialize<'de> for Site {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum In {
            Mode(Mode),
            Full { mode: Mode, #[serde(default)] rules: Option<Rules>, #[serde(default)] flood: Option<Flood>, #[serde(flatten)] lists: Lists },
        }
        Ok(match In::deserialize(d)? {
            In::Mode(mode) => Site { mode, only_mode: true, ..Default::default() },
            In::Full { mode, rules, flood, lists } => Site { mode, rules, flood, lists, only_mode: false },
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Waf {
    pub sites: BTreeMap<String, Site>,
    /// For websites created from now on.
    pub new_sites: Mode,
    #[serde(flatten)]
    pub rules: Rules,
    #[serde(flatten)]
    pub lists: Lists,
    pub flood: Flood,
    /// What a browser that passed the check answers with.
    #[serde(skip_deserializing)]
    pub token: String,
}
impl Waf {
    fn needed(&self) -> bool {
        self.new_sites != Mode::Off || self.sites.values().any(|s| s.mode != Mode::Off)
    }
    fn mode(&self, site: &str) -> Mode {
        self.sites.get(site).map(|s| s.mode).unwrap_or_default()
    }
    pub fn flood(&self, site: &str) -> &Flood {
        self.sites.get(site).and_then(|s| s.flood.as_ref()).unwrap_or(&self.flood)
    }
    fn check(&mut self) -> Res<()> {
        self.lists.check()?;
        self.flood.check()?;
        for s in self.sites.values_mut() {
            s.lists.check()?;
            s.flood.iter().try_for_each(Flood::check)?;
        }
        Ok(())
    }
}

/// Everything is escaped as well; this only keeps surprises out of the file.
fn clean(s: &str) -> bool {
    !s.chars().any(|c| c.is_control() || matches!(c, '"' | '\'' | '\\' | '$' | '{' | '}' | '`'))
}

pub fn load(state: &State) -> Waf {
    let get = |k: &str| state.db.get_setting(k).ok().flatten().and_then(|s| serde_json::from_str::<Waf>(&s).ok());
    let mut w = get(SETTINGS).or_else(|| get(BEFORE)).unwrap_or_default();
    // The same on every start, and unknown to visitors.
    w.token = state.db.get_setting("waf_token").ok().flatten().unwrap_or_else(|| {
        let t = hex::encode(rand::random::<[u8; 16]>());
        let _ = state.db.set_setting("waf_token", &t);
        t
    });
    w
}
fn store(state: &State, w: &Waf) -> Res<()> {
    let mut v = serde_json::to_value(w)?;
    v.as_object_mut().map(|o| o.remove("token"));
    Ok(state.db.set_setting(SETTINGS, &v.to_string())?)
}

fn log_path(state: &State) -> PathBuf {
    data_dir(state).join("waf.log")
}
fn data_dir(state: &State) -> PathBuf {
    let d = Path::new(&state.cfg.data_dir);
    d.canonicalize().unwrap_or_else(|_| d.into())
}
fn guard_dir(state: &State) -> PathBuf {
    data_dir(state).join("waf")
}
fn rules_file(state: &State) -> Option<PathBuf> {
    state.cfg.hosting.as_ref().filter(|h| Path::new(&h.nginx_bin).exists()).map(|h| Path::new(&h.vhost_dir).join("0-rspanel-waf.conf"))
}

// ---------------- websites ----------------

/// A website's configuration with its current protection.
pub fn protect(state: &State, site: &str, content: &str) -> String {
    let mode = load(state).mode(site);
    if mode == Mode::Off && !content.contains(MARK) {
        return content.into();
    }
    rules::insert(content, mode, &guard_dir(state))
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
    let mut first = vec![];
    for s in w.sites.iter().filter(|(_, s)| s.mode != Mode::Off).map(|(n, _)| n) {
        let text = hosting::site_file(state, s).and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        first.extend(rules::first_names(&text).filter(|n| n != s).map(|n| (n.to_string(), s.clone())));
    }
    first.sort();
    first.dedup();
    let mut all: Vec<(PathBuf, Option<String>)> = rules::guards(state, &w.token).into_iter().map(|(p, t)| (p, Some(t))).collect();
    all.push((file, Some(rules::rules(w, &shield::load(state).allow, &first))));
    for log in [log_path(state), traffic::log_path(state)] {
        if !log.exists() {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(&log)?;
        }
    }
    Ok(all)
}

/// Websites keep their settings when only the mode, or nothing, was sent.
fn merge(old: BTreeMap<String, Site>, new: &mut BTreeMap<String, Site>) {
    for (n, o) in old {
        match new.get_mut(&n) {
            Some(s) if s.only_mode => *s = Site { mode: s.mode, ..o },
            Some(_) => {}
            None => {
                new.insert(n, o);
            }
        }
    }
}

pub async fn save(state: &State, mut w: Waf) -> Res<()> {
    let _one = hosting::EDIT.lock().await;
    let old = load(state);
    w.token = old.token.clone();
    merge(old.sites, &mut w.sites);
    apply(state, w).await
}

pub async fn save_site(state: &State, name: &str, s: Site) -> Res<()> {
    let _one = hosting::EDIT.lock().await;
    let mut w = load(state);
    let old = std::mem::take(&mut w.sites);
    w.sites.insert(name.into(), s);
    merge(old, &mut w.sites);
    apply(state, w).await
}

async fn apply(state: &State, mut w: Waf) -> Res<()> {
    w.check()?;
    let sites = hosting::all_sites(state)?;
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
            files.push((path, Some(rules::insert(&text, mode, &dir))));
        }
    }
    write_all(state, files).await?;
    store(state, &w)?;
    traffic::changed(state);
    Ok(())
}

/// For a website that is about to be created.
pub async fn adopt(state: &State, site: &str) -> Res<()> {
    let mut w = load(state);
    w.sites.remove(site);
    if w.new_sites == Mode::Off {
        return store(state, &w);
    }
    write_all(state, base_files(state, &w)?).await?;
    w.sites.insert(site.into(), Site { mode: w.new_sites, ..Default::default() });
    store(state, &w)
}
pub fn forget(state: &State, site: &str) {
    let mut w = load(state);
    if w.sites.remove(site).is_some() {
        let _ = store(state, &w);
    }
    traffic::forget(state, site);
}

/// The trusted addresses changed, or a new version of the panel started.
pub async fn refresh(state: &State) -> Res<()> {
    let _one = hosting::EDIT.lock().await;
    let w = load(state);
    if rules_file(state).is_some_and(|p| p.exists()) { write_all(state, base_files(state, &w)?).await } else { Ok(()) }
}

/// Before the panel's folder is deleted nothing may point into it.
pub async fn set_all(state: &State, mode: Mode) -> Res<usize> {
    let sites = hosting::all_sites(state)?;
    let w = Waf { sites: sites.iter().map(|s| (s.name.clone(), Site { mode, only_mode: true, ..Default::default() })).collect(), new_sites: mode, ..load(state) };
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

fn report(text: &str, since: chrono::DateTime<chrono::Utc>, site: Option<&str>) -> Value {
    let (mut blocked, mut seen) = (0u64, 0u64);
    let (mut by_rule, mut by_site, mut by_address): (HashMap<&str, u64>, HashMap<&str, u64>, HashMap<&str, u64>) = Default::default();
    let mut recent = vec![];
    for h in text.lines().rev().filter_map(parse) {
        if h.time < since || site.is_some_and(|s| s != h.site) {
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

async fn last_day(state: &State, site: Option<String>) -> Res<(Value, bool)> {
    let st = state.clone();
    tokio::task::spawn_blocking(move || {
        let (text, cut) = read_log(&st);
        (report(&text, chrono::Utc::now() - chrono::Duration::hours(24), site.as_deref()), cut)
    })
    .await
    .map_err(|e| AppError::from(anyhow::anyhow!("{e}")))
}

fn counted(state: &State, site: &str) -> bool {
    hosting::site_file(state, site).and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|t| t.contains("Managed by RSPanel") || rules::counted(&t))
}

fn settings(w: &Waf) -> Value {
    let mut v = serde_json::to_value(w).unwrap_or_default();
    v.as_object_mut().map(|o| o.remove("token"));
    v
}

pub async fn view(state: &State) -> Res<Value> {
    let w = load(state);
    let live = traffic::overview(state);
    let sites: Vec<Value> = hosting::all_sites(state)?
        .iter()
        .map(|s| {
            let own = w.sites.get(&s.name).is_some_and(|x| x.rules.is_some() || x.flood.is_some() || x.lists != Lists::default());
            json!({ "name": s.name, "mode": w.mode(&s.name), "state": s.state, "own": own, "counted": counted(state, &s.name), "live": live.get(&s.name) })
        })
        .collect();
    let (log, cut) = last_day(state, None).await?;
    let sh = shield::load(state);
    Ok(json!({ "settings": settings(&w), "sites": sites, "log": log, "log_cut": cut, "nginx": rules_file(state).is_some(), "trusted": sh.allow, "real_ip": sh.real_ip, "bans": traffic::bans(state, None), "events": traffic::events(state, None) }))
}

pub async fn view_site(state: &State, name: &str) -> Res<Value> {
    let s = hosting::get_site(state, name)?;
    let w = load(state);
    let (log, cut) = last_day(state, Some(name.into())).await?;
    Ok(json!({
        "name": s.name, "state": s.state, "site": w.sites.get(name).cloned().unwrap_or_default(), "defaults": settings(&w), "counted": counted(state, name),
        "real_ip": shield::load(state).real_ip, "traffic": traffic::detail(state, name), "log": log, "log_cut": cut, "bans": traffic::bans(state, Some(name)), "events": traffic::events(state, Some(name)),
    }))
}

/// Keeps the logs from growing without end.
pub async fn run(state: State) {
    // Files of an older version learn the new rules.
    if let Err(e) = refresh(&state).await {
        eprintln!("waf: {}", e.msg);
    }
    {
        let s = state.clone();
        tokio::spawn(async move { traffic::run(s).await });
    }
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let full: Vec<PathBuf> = [log_path(&state), traffic::log_path(&state)].into_iter().filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > LOG_LIMIT)).collect();
        let moved = full.iter().filter(|p| std::fs::rename(p, p.with_extension("log.1")).is_ok()).count();
        if moved > 0 {
            if let Some(h) = &state.cfg.hosting {
                let _ = cmd::run(&h.nginx_bin, &["-s", "reopen", "-c", &h.nginx_conf], Duration::from_secs(30)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_stays_text() {
        let with = |a: &str, p: &str| Lists { agents: vec![a.into()], paths: vec![p.into()], ..Default::default() }.check();
        assert!(with("Bad.Bot (x)", "/old/*").is_ok() && with("BadBot", "example.com/a.php").is_ok() && with("BadBot", "~^/(?=[^/]*[A-Z])[\\w-]+-\\d{5,7}/?$").is_ok());
        for (a, p) in [("a\"b\" x;", "/a"), ("bot\n}", "/a"), ("ab", "/a"), ("bot", "nothing"), ("bot", "/*"), ("bot", "a.test/"), ("bot", "/x\"; }"), ("bot", "a b/x"), ("$host", "/a"), ("bot", "~^/.*$"), ("bot", "~abc\""), ("bot", "~abc\\")] {
            assert!(with(a, p).is_err(), "{a} {p}");
        }
    }

    #[test]
    fn settings_of_earlier_versions_and_partial_changes() {
        let w: Waf = serde_json::from_str(r#"{"sites":{"a.test":"block","b.test":"off"},"new_sites":"watch","seo":false,"agents":["Bad"],"paths":[]}"#).unwrap();
        assert_eq!((w.mode("a.test"), w.new_sites, w.rules.seo, w.rules.probe, w.lists.agents.len(), w.flood.ban), (Mode::Block, Mode::Watch, false, true, 1, false));
        let full: Site = serde_json::from_str(r#"{"mode":"block","flood":{"ban":true},"skip":["/a"]}"#).unwrap();
        assert!(full.flood.as_ref().unwrap().ban && full.flood.as_ref().unwrap().per_minute == 200 && full.rules.is_none());
        let old = BTreeMap::from([("a".to_string(), full.clone()), ("b".to_string(), full.clone())]);
        let mut new = BTreeMap::from([("a".to_string(), serde_json::from_str::<Site>("\"watch\"").unwrap())]);
        merge(old, &mut new);
        assert_eq!((new["a"].mode, &new["a"].lists, &new["b"]), (Mode::Watch, &full.lists, &full));
        // What is stored can be read again.
        let again: Waf = serde_json::from_str(&serde_json::to_string(&Waf { sites: new.clone(), ..w }).unwrap()).unwrap();
        assert_eq!((again.sites["b"].clone(), again.lists.agents.len()), (full, 1));
    }

    #[test]
    fn log_lines() {
        let t = "2026-12-26T10:00:00+07:00\tprobe\tblock\t203.0.113.7\ta.test\tGET\t/.env\tcurl/8\nbroken\n2026-12-26T10:00:01+07:00\tai\twatch\t203.0.113.8\ta.test\tGET\t/\tGPTBot\n2020-01-01T00:00:00Z\tai\tblock\t1.1.1.1\ta.test\tGET\t/\tx\n";
        let since = chrono::DateTime::parse_from_rfc3339("2026-12-01T00:00:00Z").unwrap().into();
        let r = report(t, since, None);
        assert_eq!((r["blocked"].as_u64(), r["seen"].as_u64(), r["sites"]["a.test"].as_u64()), (Some(1), Some(1), Some(2)));
        assert_eq!(r["recent"][0]["rule"], "ai");
        assert_eq!(report(t, since, Some("b.test"))["blocked"], 0);
    }
}
