//! Counts the requests of every website and reacts to unusual numbers: bans
//! addresses that ask for too much, and guards a website that suddenly gets
//! many times its usual traffic.
//!
//! Nginx writes one short line per page request; images, styles and scripts
//! are left out. A ban is an empty file Nginx looks for, so it works from the
//! next request on and nothing has to be reloaded.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{Flood, Mode, Spike, Waf};
use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::{cmd, net, shield};

const BANS: &str = "waf_bans";
const EVENTS: &str = "waf_events";
const TICK: Duration = Duration::from_secs(3);
/// Requests are counted in slots of this many seconds, over one minute.
const SLOT: i64 = 5;
const DAY: i64 = 24 * 60;
/// Minutes of history before anything is called unusual.
const LEARN: usize = 60;
const READ: u64 = 8 << 20;
/// Different addresses remembered per website, so a flood cannot fill the memory.
const ADDRESSES: usize = 20_000;

pub fn log_path(state: &State) -> PathBuf {
    super::data_dir(state).join("waf-traffic.log")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Ban {
    pub site: String,
    pub address: String,
    pub since: i64,
    pub until: i64,
    /// Requests in the minute before; 0 when a person did it.
    pub count: u32,
    pub agent: String,
    pub path: String,
}

#[derive(Default, Clone)]
struct Seen {
    count: u32,
    agent: String,
    path: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Live {
    /// Page requests by minute (Unix time / 60): all, and those turned away.
    minutes: BTreeMap<i64, (u32, u32)>,
    /// Minutes that were unusual, which do not count as usual later.
    odd: HashSet<i64>,
    #[serde(skip)]
    slots: VecDeque<(i64, HashMap<String, u32>)>,
    /// This hour's addresses and the last hour's.
    #[serde(skip)]
    hour: (i64, HashMap<String, Seen>, HashMap<String, Seen>),
    spike: Option<Guard>,
}

/// What is currently done about a whole website.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Guard {
    kind: Spike,
    since: i64,
    until: i64,
    /// Started by a person: ends at its time, whatever the traffic does.
    manual: bool,
    count: u32,
}

struct Line<'a> {
    time: i64,
    site: &'a str,
    address: &'a str,
    refused: bool,
    path: &'a str,
    agent: &'a str,
}
fn parse(l: &str) -> Option<Line<'_>> {
    let mut f = l.splitn(7, '\t');
    let time = f.next()?.split('.').next()?.parse().ok()?;
    let (site, address, status, upstream, path) = (f.next()?, f.next()?, f.next()?, f.next()?, f.next()?);
    // Only Nginx itself answers these without asking the website.
    Some(Line { time, site, address, refused: upstream == "-" && matches!(status, "403" | "429" | "503"), path: path.split('?').next().unwrap_or(path), agent: f.next()? })
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Providers hand out whole /64 networks, so IPv6 is counted by network.
fn group(address: &str) -> String {
    match address.parse::<std::net::Ipv6Addr>() {
        Ok(ip) => { let s = ip.segments(); format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3]) }
        Err(_) => address.into(),
    }
}

impl Live {
    fn add(&mut self, l: &Line) {
        let m = self.minutes.entry(l.time / 60).or_default();
        m.0 += 1;
        m.1 += l.refused as u32;
        let slot = l.time / SLOT;
        if self.slots.back().is_none_or(|s| s.0 < slot) {
            self.slots.push_back((slot, HashMap::new()));
        }
        let now = &mut self.slots.back_mut().unwrap().1;
        if now.len() < ADDRESSES || now.contains_key(l.address) {
            *now.entry(l.address.into()).or_default() += 1;
        }
        let hour = l.time / 3600;
        if self.hour.0 < hour {
            let last = std::mem::take(&mut self.hour.1);
            self.hour = (hour, HashMap::new(), if self.hour.0 == hour - 1 { last } else { HashMap::new() });
        }
        if self.hour.1.len() < ADDRESSES || self.hour.1.contains_key(l.address) {
            let s = self.hour.1.entry(l.address.into()).or_default();
            s.count += 1;
            if s.agent != l.agent {
                s.agent = cut(l.agent, 200);
            }
            if s.path != l.path {
                s.path = cut(l.path, 200);
            }
        }
    }
    fn trim(&mut self, now: i64) {
        while self.slots.front().is_some_and(|s| s.0 <= now / SLOT - 60 / SLOT) {
            self.slots.pop_front();
        }
        self.minutes = self.minutes.split_off(&(now / 60 - DAY));
        self.odd.retain(|m| *m > now / 60 - DAY);
    }
    /// Requests of every address in the last minute.
    fn window(&self) -> HashMap<&str, u32> {
        let mut all: HashMap<&str, u32> = HashMap::new();
        for (a, n) in self.slots.iter().flat_map(|s| &s.1) {
            *all.entry(a).or_default() += n;
        }
        all
    }
    fn last_minute(&self) -> u32 {
        self.slots.iter().flat_map(|s| s.1.values()).sum()
    }
    /// Requests a minute that this website reaches in its busiest normal
    /// minutes. Quiet minutes without any request count as zero.
    fn usual(&self, now: i64) -> Option<u32> {
        let from = *self.minutes.keys().next()?;
        let mut all: Vec<u32> = (from..now / 60).filter(|m| !self.odd.contains(m)).map(|m| self.minutes.get(&m).map_or(0, |c| c.0 - c.1)).collect();
        if all.len() < LEARN {
            return None;
        }
        all.sort_unstable();
        Some(all[(all.len() * 95 / 100).min(all.len() - 1)])
    }
    fn limit(&self, f: &Flood, now: i64) -> Option<u32> {
        self.usual(now).map(|u| u.saturating_mul(f.factor).max(f.floor))
    }
    /// Groups of addresses over the limit, with the addresses in them.
    fn heavy(&self, per_minute: u32) -> Vec<(u32, Vec<String>)> {
        let mut groups: HashMap<String, (u32, Vec<String>)> = HashMap::new();
        for (a, n) in self.window() {
            let g = groups.entry(group(a)).or_default();
            g.0 += n;
            g.1.push(a.into());
        }
        groups.into_values().filter(|g| g.0 > per_minute).collect()
    }
}

#[derive(Default)]
struct All {
    sites: HashMap<String, Live>,
    inode: u64,
    offset: u64,
    bans: Vec<Ban>,
    events: Vec<Value>,
    loaded: bool,
    /// Crawlers whose name was proven, and until when to believe it.
    known: HashMap<String, (bool, i64)>,
}
static ALL: Mutex<Option<All>> = Mutex::new(None);

fn with<T>(state: &State, f: impl FnOnce(&mut All) -> T) -> T {
    let mut g = ALL.lock().unwrap_or_else(|e| e.into_inner());
    let a = g.get_or_insert_with(All::default);
    if !a.loaded {
        let get = |k: &str| state.db.get_setting(k).ok().flatten();
        a.bans = get(BANS).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        a.events = get(EVENTS).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        a.sites = std::fs::read(history(state)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        a.loaded = true;
    }
    f(a)
}
fn history(state: &State) -> PathBuf {
    super::data_dir(state).join("waf-traffic.json")
}
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn event(a: &mut All, site: &str, kind: &str, text: String) {
    a.events.insert(0, json!({ "time": now(), "site": site, "kind": kind, "text": text }));
    a.events.truncate(300);
}
fn persist(state: &State, a: &All) {
    let _ = state.db.set_setting(BANS, &serde_json::to_string(&a.bans).unwrap_or_default());
    let _ = state.db.set_setting(EVENTS, &serde_json::to_string(&a.events).unwrap_or_default());
}

/// Make the files Nginx looks for match what should be in force.
fn sync(state: &State, a: &All, w: &Waf) {
    let live = super::rules::live_dir(state);
    let mut want: HashSet<PathBuf> = HashSet::new();
    let t = now();
    let on = |site: &str| w.mode(site) == Mode::Block;
    for b in a.bans.iter().filter(|b| b.until > t && on(&b.site) && b.address.parse::<IpAddr>().is_ok()) {
        want.insert(live.join("ban/on").join(&b.site).join(&b.address));
    }
    for (site, l) in &a.sites {
        if let Some(g) = l.spike.as_ref().filter(|g| g.until > t && on(site)) {
            match g.kind {
                Spike::Check => want.insert(live.join("check/on").join(site)),
                Spike::Close => want.insert(live.join("closed/on").join(site)),
                _ => false,
            };
        }
    }
    let mut have = vec![];
    let mut todo = vec![live.join("ban/on"), live.join("check/on"), live.join("closed/on")];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) { todo.push(e.path()) } else { have.push(e.path()) }
        }
    }
    for p in have.iter().filter(|p| !want.contains(*p)) {
        let _ = std::fs::remove_file(p);
    }
    for p in &want {
        if !p.exists() {
            if let Err(e) = p.parent().map_or(Ok(()), open_dir).and_then(|_| std::fs::write(p, "")) {
                eprintln!("waf: {}: {e}", p.display());
            }
        }
    }
}
/// Nginx must be able to look into the folder, but nobody can list it.
fn open_dir(d: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if d.is_dir() {
        return Ok(());
    }
    if let Some(p) = d.parent() {
        open_dir(p)?;
    }
    std::fs::create_dir(d)?;
    std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o711))
}

/// Addresses that are never banned by themselves.
fn spared(sh: &shield::Shield, address: &str) -> bool {
    let Ok(ip) = address.parse::<IpAddr>() else { return true };
    !net::is_public(ip) || sh.allow.iter().any(|n| net::contains(n, ip)) || shield::CLOUDFLARE.iter().any(|n| net::contains(n, ip)) || net::is_own(ip)
}

/// Search engines whose addresses can be proven by their name.
const SEARCH: &[(&str, &[&str])] = &[
    ("google", &[".googlebot.com", ".google.com"]), ("bing", &[".search.msn.com"]), ("applebot", &[".applebot.apple.com"]), ("coccoc", &[".coccoc.com"]),
    ("yandex", &[".yandex.ru", ".yandex.net", ".yandex.com"]), ("baidu", &[".baidu.com", ".baidu.jp"]), ("duckduck", &[".duckduckgo.com"]),
];
/// The name of the address must belong to the search engine and lead back.
async fn is_search_engine(address: &str, agent: &str) -> bool {
    let agent = agent.to_lowercase();
    let Some((_, ends)) = SEARCH.iter().find(|(n, _)| agent.contains(n)) else { return false };
    let t = Duration::from_secs(5);
    let Ok(r) = cmd::run("getent", &["hosts", address], t).await else { return false };
    let Some(host) = r.stdout.split_whitespace().nth(1).map(|h| h.trim_end_matches('.').to_lowercase()) else { return false };
    if !ends.iter().any(|e| host.ends_with(e)) {
        return false;
    }
    let ip = address.parse::<IpAddr>().ok();
    cmd::run("getent", &["ahosts", &host], t).await.is_ok_and(|r| r.stdout.lines().any(|l| l.split_whitespace().next().and_then(|a| a.parse().ok()) == ip))
}

/// What was added to the log since the last look.
fn read_new(state: &State, a: &mut All) -> String {
    use std::os::unix::fs::MetadataExt;
    let path = log_path(state);
    let Ok(mut f) = std::fs::File::open(&path) else { return String::new() };
    let Ok(m) = f.metadata() else { return String::new() };
    let mut text = vec![];
    if a.inode != 0 && a.inode != m.ino() {
        // The end of the file that was just put aside.
        if let Ok(mut old) = std::fs::File::open(path.with_extension("log.1")) {
            if old.metadata().is_ok_and(|o| o.ino() == a.inode) && old.seek(SeekFrom::Start(a.offset)).is_ok() {
                let _ = old.take(READ).read_to_end(&mut text);
            }
        }
        a.offset = 0;
    } else if a.inode == 0 || m.len() < a.offset {
        // After a start only what is new; the history has the rest.
        a.offset = if a.inode == 0 { m.len() } else { 0 };
    }
    a.inode = m.ino();
    let from = a.offset.max(m.len().saturating_sub(READ));
    let mut raw = vec![];
    if f.seek(SeekFrom::Start(from)).is_ok() && f.take(READ).read_to_end(&mut raw).is_ok() {
        // Leave a line that is still being written for the next time.
        let end = raw.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        a.offset = from + end as u64;
        text.extend(&raw[..end]);
    }
    String::from_utf8_lossy(&text).into_owned()
}

struct Heavy {
    site: String,
    count: u32,
    addresses: Vec<String>,
    agent: String,
    path: String,
}

/// Count what is new and tell which addresses ask for too much.
fn count(state: &State, w: &Waf, sh: &shield::Shield) -> Vec<Heavy> {
    with(state, |a| {
        let t = now();
        for l in read_new(state, a).lines().filter_map(parse).filter(|l| l.time > t - 3600 && w.sites.contains_key(l.site)) {
            a.sites.entry(l.site.into()).or_default().add(&l);
        }
        let banned: HashSet<(&str, &str)> = a.bans.iter().filter(|b| b.until > t).map(|b| (b.site.as_str(), b.address.as_str())).collect();
        let mut out = vec![];
        for (site, l) in &mut a.sites {
            l.trim(t);
            let f = w.flood(site);
            if !f.ban || w.mode(site) == Mode::Off {
                continue;
            }
            for (count, mut addresses) in l.heavy(f.per_minute) {
                addresses.retain(|x| !banned.contains(&(site.as_str(), x.as_str())) && !spared(sh, x));
                if let Some(s) = addresses.first().map(|x| l.hour.1.get(x).or(l.hour.2.get(x)).cloned().unwrap_or_default()) {
                    out.push(Heavy { site: site.clone(), count, addresses, agent: s.agent, path: s.path });
                }
            }
        }
        out
    })
}

/// Each further ban within a day lasts twice as long, up to a day.
fn length(bans: &[Ban], site: &str, address: &str, minutes: u32, t: i64) -> i64 {
    let before = bans.iter().filter(|b| b.site == site && b.address == address && b.count > 0 && b.since > t - 86_400).count() as u32;
    (minutes as i64 * 60) << before.min(10)
}

fn ban(a: &mut All, w: &Waf, h: Heavy) {
    let t = now();
    let f = w.flood(&h.site);
    let block = w.mode(&h.site) == Mode::Block;
    let mut longest = 0;
    for address in &h.addresses {
        let secs = length(&a.bans, &h.site, address, f.ban_minutes, t).min(86_400.max(f.ban_minutes as i64 * 60));
        longest = longest.max(secs);
        // Watching remembers it too, to write each address down only once.
        a.bans.push(Ban { site: h.site.clone(), address: address.clone(), since: t, until: t + secs, count: h.count, agent: h.agent.clone(), path: h.path.clone() });
    }
    let who = if h.addresses.len() > 1 { format!("{} and {} more", h.addresses[0], h.addresses.len() - 1) } else { h.addresses[0].clone() };
    let what = if block { format!("banned for {} min", longest / 60) } else { "would have been banned".into() };
    event(a, &h.site, if block { "ban" } else { "watch" }, format!("{who} sent {} requests in a minute, {what}", h.count));
}

/// Start, keep or end the guard of a whole website. True when it changed.
fn spikes(a: &mut All, w: &Waf) -> bool {
    let t = now();
    let mut news = vec![];
    for (site, l) in &mut a.sites {
        let f = w.flood(site);
        if w.mode(site) == Mode::Off {
            if l.spike.take().is_some() {
                news.push((site.clone(), "end", "Protection was turned off".to_string()));
            }
            continue;
        }
        let count = l.last_minute();
        let over = l.limit(f, t).filter(|limit| count > *limit);
        if let Some(limit) = over {
            l.odd.insert(t / 60);
            l.odd.insert(t / 60 - 1);
            match &mut l.spike {
                Some(g) if !g.manual => (g.until, g.count) = (t + f.hold_minutes as i64 * 60, g.count.max(count)),
                None if f.spike != Spike::Ignore => {
                    l.spike = Some(Guard { kind: f.spike, since: t, until: t + f.hold_minutes as i64 * 60, manual: false, count });
                    let done = match (f.spike, w.mode(site)) {
                        (Spike::Check, Mode::Block) => ", browsers are checked",
                        (Spike::Close, Mode::Block) => ", the website is closed for now",
                        _ => "",
                    };
                    news.push((site.clone(), "spike", format!("{count} requests in a minute, more than {limit}{done}")));
                }
                _ => {}
            }
        }
        if l.spike.as_ref().is_some_and(|g| g.until <= t) {
            l.spike = None;
            news.push((site.clone(), "end", "Back to normal".to_string()));
        }
    }
    let changed = !news.is_empty();
    for (site, kind, text) in news {
        event(a, &site, kind, text);
    }
    changed
}

pub async fn run(state: State) {
    let mut turn = 0u32;
    loop {
        tokio::time::sleep(TICK).await;
        turn = turn.wrapping_add(1);
        let (w, sh) = (super::load(&state), shield::load(&state));
        if !w.needed() {
            continue;
        }
        let (st, w1) = (state.clone(), w.clone());
        let Ok(mut heavy) = tokio::task::spawn_blocking(move || count(&st, &w1, &sh)).await else { continue };
        for h in &mut heavy {
            let mut keep = vec![];
            for x in h.addresses.drain(..) {
                let known = with(&state, |a| a.known.get(&x).filter(|k| k.1 > now()).map(|k| k.0));
                let real = match known {
                    Some(k) => k,
                    None => {
                        let k = is_search_engine(&x, &h.agent).await;
                        with(&state, |a| {
                            a.known.retain(|_, k| k.1 > now());
                            a.known.insert(x.clone(), (k, now() + if k { 86_400 } else { 600 }));
                        });
                        k
                    }
                };
                if !real {
                    keep.push(x);
                }
            }
            h.addresses = keep;
        }
        with(&state, |a| {
            let mut changed = spikes(a, &w);
            for h in heavy.into_iter().filter(|h| !h.addresses.is_empty()) {
                ban(a, &w, h);
                changed = true;
            }
            // Ended bans stay a day, to make the next one longer.
            let n = a.bans.len();
            a.bans.retain(|b| b.since > now() - 86_400 || b.until > now());
            if a.bans.len() > 5000 {
                let extra = a.bans.len() - 5000;
                a.bans.drain(..extra);
            }
            if changed || n != a.bans.len() {
                persist(&state, a);
            }
            sync(&state, a, &w);
            if turn % 100 == 0 {
                save_history(&state, a);
            }
        });
    }
}
fn save_history(state: &State, a: &All) {
    let path = history(state);
    let tmp = path.with_extension("tmp");
    if serde_json::to_vec(&a.sites).is_ok_and(|b| std::fs::write(&tmp, b).is_ok()) {
        let _ = std::fs::rename(&tmp, &path);
    }
}

// ---------------- for the page ----------------

/// The settings changed: what is in force follows at once.
pub fn changed(state: &State) {
    let w = super::load(state);
    with(state, |a| {
        a.sites.retain(|n, _| w.sites.contains_key(n));
        for (n, l) in &mut a.sites {
            // A guard that nobody asks for any more ends with the setting.
            if l.spike.as_ref().is_some_and(|g| !g.manual && g.kind != w.flood(n).spike) {
                l.spike = None;
            }
        }
        sync(state, a, &w);
    });
}
pub fn forget(state: &State, site: &str) {
    with(state, |a| {
        a.sites.remove(site);
        a.bans.retain(|b| b.site != site);
        persist(state, a);
        sync(state, a, &super::load(state));
    });
}

fn state_of(l: &Live, f: &Flood, bans: usize, t: i64) -> Value {
    let minutes: Vec<u32> = (t / 60 - 59..=t / 60).map(|m| l.minutes.get(&m).map_or(0, |c| c.0)).collect();
    json!({ "now": l.last_minute(), "usual": l.usual(t), "limit": l.limit(f, t), "hour": minutes, "guard": l.spike, "banned": bans })
}
pub fn overview(state: &State) -> HashMap<String, Value> {
    let w = super::load(state);
    with(state, |a| {
        let t = now();
        a.sites.iter().map(|(n, l)| (n.clone(), state_of(l, w.flood(n), a.bans.iter().filter(|b| b.site == *n && b.until > t).count(), t))).collect()
    })
}

pub fn detail(state: &State, site: &str) -> Value {
    let w = super::load(state);
    with(state, |a| {
        let t = now();
        let empty = Live::default();
        let l = a.sites.get(site).unwrap_or(&empty);
        let step = 5;
        let end = t / 60 / step;
        let day: Vec<Value> = (end - DAY / step + 1..=end)
            .map(|b| {
                let (all, no) = l.minutes.range(b * step..(b + 1) * step).fold((0, 0), |s, (_, c)| (s.0 + c.0, s.1 + c.1));
                json!({ "ts": b * step * 60, "answered": all - no, "refused": no })
            })
            .collect();
        let window = l.window();
        let mut top: HashMap<&str, Seen> = HashMap::new();
        for (x, s) in l.hour.1.iter().chain(&l.hour.2) {
            let e = top.entry(x).or_insert_with(|| Seen { count: 0, ..s.clone() });
            e.count += s.count;
        }
        let mut top: Vec<_> = top.into_iter().collect();
        top.sort_by(|a, b| b.1.count.cmp(&a.1.count).then(a.0.cmp(b.0)));
        let mut v = state_of(l, w.flood(site), a.bans.iter().filter(|b| b.site == site && b.until > t).count(), t);
        v["day"] = json!(day);
        v["top"] = top.iter().take(20).map(|(x, s)| json!({ "address": x, "count": s.count, "minute": window.get(x), "agent": s.agent, "path": s.path })).collect();
        v
    })
}

pub fn bans(state: &State, site: Option<&str>) -> Vec<Ban> {
    let w = super::load(state);
    with(state, |a| {
        let mut l: Vec<Ban> = a.bans.iter().filter(|b| b.until > now() && w.mode(&b.site) == Mode::Block && site.is_none_or(|s| s == b.site)).cloned().collect();
        l.sort_by_key(|b| -b.since);
        l.truncate(500);
        l
    })
}
pub fn events(state: &State, site: Option<&str>) -> Vec<Value> {
    with(state, |a| a.events.iter().filter(|e| site.is_none_or(|s| e["site"] == s)).take(100).cloned().collect())
}

#[derive(Deserialize)]
pub struct BanReq {
    pub site: String,
    pub address: String,
    #[serde(default)]
    pub minutes: u32,
}
pub fn add_ban(state: &State, r: &BanReq, me: Option<IpAddr>) -> Res<()> {
    let w = super::load(state);
    let ip: IpAddr = r.address.trim().parse().map_err(|_| AppError::bad(format!("“{}” is not an address", r.address)))?;
    if w.mode(&r.site) != Mode::Block {
        return Err(AppError::bad("bans only work while the website is set to Block"));
    }
    if !(1..=525_600).contains(&r.minutes) {
        return Err(AppError::bad("one of the numbers is out of range"));
    }
    if me.map(|m| m.to_canonical()) == Some(ip) {
        return Err(AppError::bad("this is your own address"));
    }
    if shield::CLOUDFLARE.iter().any(|n| net::contains(n, ip)) {
        return Err(AppError::bad("this address belongs to Cloudflare, so many of your visitors come through it. Turn on “Real addresses behind Cloudflare” to see and ban the visitor instead"));
    }
    if ip.is_loopback() || net::is_own(ip) {
        return Err(AppError::bad("this address is this server itself"));
    }
    with(state, |a| {
        let (t, address) = (now(), ip.to_string());
        a.bans.retain(|b| !(b.site == r.site && b.address == address && b.until > t));
        a.bans.push(Ban { site: r.site.clone(), address: address.clone(), since: t, until: t + r.minutes as i64 * 60, ..Default::default() });
        event(a, &r.site, "ban", format!("{address} banned by hand"));
        persist(state, a);
        sync(state, a, &w);
    });
    Ok(())
}
pub fn remove_ban(state: &State, r: &BanReq) -> Res<()> {
    let w = super::load(state);
    with(state, |a| {
        // Forget the past as well: somebody decided that it was a mistake.
        a.bans.retain(|b| !(b.site == r.site && b.address == r.address));
        if let Some(l) = a.sites.get_mut(&r.site) {
            l.slots.iter_mut().for_each(|s| { s.1.remove(&r.address); });
        }
        persist(state, a);
        sync(state, a, &w);
    });
    Ok(())
}

#[derive(Deserialize)]
pub struct GuardReq {
    pub kind: Spike,
    #[serde(default)]
    pub minutes: u32,
}
/// Guard a website by hand, or end it with `ignore`.
pub fn guard(state: &State, site: &str, r: &GuardReq) -> Res<()> {
    let w = super::load(state);
    let on = matches!(r.kind, Spike::Check | Spike::Close);
    if on && w.mode(site) != Mode::Block {
        return Err(AppError::bad("this only works while the website is set to Block"));
    }
    if on && !(1..=10_080).contains(&r.minutes) {
        return Err(AppError::bad("one of the numbers is out of range"));
    }
    with(state, |a| {
        let t = now();
        let l = a.sites.entry(site.into()).or_default();
        l.spike = on.then(|| Guard { kind: r.kind, since: t, until: t + r.minutes as i64 * 60, manual: true, count: l.last_minute() });
        event(a, site, if on { "spike" } else { "end" }, match r.kind { Spike::Check => "Browser check turned on by hand", Spike::Close => "Website closed by hand", _ => "Ended by hand" }.into());
        persist(state, a);
        sync(state, a, &w);
        save_history(state, a);
    });
    Ok(())
}

/// Websites with unusual traffic, for the list of alerts.
pub fn alerts(state: &State) -> Vec<(String, String, String)> {
    let w = super::load(state);
    with(state, |a| {
        a.sites.iter().filter_map(|(n, l)| {
            let g = l.spike.as_ref().filter(|g| !g.manual)?;
            let done = match (g.kind, w.mode(n)) {
                (Spike::Check, Mode::Block) => "Every new visitor's browser is checked until it is quiet again.",
                (Spike::Close, Mode::Block) => "The website is closed until it is quiet again.",
                _ => "Nothing was changed.",
            };
            Some((format!("waf-spike:{n}"), format!("Unusual traffic on {n}"), format!("Up to {} page requests a minute, usually at most {}. {done}", g.count, l.usual(now()).unwrap_or(0))))
        }).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(time: i64, address: &str) -> String {
        format!("{time}.123\ta.test\t{address}\t200\t200\t/x\tUA x")
    }
    fn fill(l: &mut Live, time: i64, address: &str, n: usize) {
        for _ in 0..n {
            l.add(&parse(&line(time, address)).unwrap());
        }
    }

    #[test]
    fn lines() {
        let l = parse("1798300000.5\ta.test\t203.0.113.7\t429\t-\t/a\tUA\twith tab").unwrap();
        assert!(l.refused && l.time == 1798300000 && l.agent == "UA\twith tab");
        assert!(!parse("1.0\ta\t1.1.1.1\t403\t403\t/\t-").unwrap().refused && parse("x").is_none());
    }

    #[test]
    fn heavy_addresses_within_a_minute() {
        let (mut l, t) = (Live::default(), 1_798_300_000);
        fill(&mut l, t - 90, "203.0.113.1", 500);
        fill(&mut l, t - 20, "203.0.113.2", 60);
        fill(&mut l, t, "203.0.113.2", 60);
        for i in 0..100 {
            fill(&mut l, t, &format!("2001:db9:1:2::{i:x}"), 2);
        }
        l.trim(t);
        let mut h = l.heavy(110);
        h.sort_by_key(|h| h.0);
        assert_eq!(h.iter().map(|h| (h.0, h.1.len())).collect::<Vec<_>>(), [(120, 1), (200, 100)]);
        assert_eq!(l.last_minute(), 320);
    }

    #[test]
    fn usual_traffic_ignores_attacks() {
        let (mut l, t) = (Live::default(), 1_798_300_020);
        assert_eq!(l.usual(t), None);
        for m in 1..=100 {
            l.minutes.insert(t / 60 - m, (50, 0));
        }
        let f = Flood { factor: 5, floor: 60, ..Default::default() };
        assert_eq!((l.usual(t), l.limit(&f, t)), (Some(50), Some(250)));
        for m in 1..=20 {
            l.minutes.insert(t / 60 - m, (9000, 0));
        }
        assert_eq!(l.usual(t), Some(9000));
        l.odd.extend((1..=20).map(|m| t / 60 - m));
        assert_eq!(l.usual(t), Some(50));
        // Quiet websites are protected by the lower bound.
        assert_eq!(l.limit(&Flood { floor: 600, ..f }, t), Some(600));
    }

    #[test]
    fn bans_get_longer() {
        let t = 1_798_300_000;
        let b = |since| Ban { site: "a".into(), address: "1.1.1.1".into(), since, until: since + 60, count: 9, ..Default::default() };
        assert_eq!(length(&[], "a", "1.1.1.1", 15, t), 900);
        assert_eq!(length(&[b(t - 5000), b(t - 2000), b(t - 90_000)], "a", "1.1.1.1", 15, t), 3600);
        assert_eq!(length(&[b(t - 5000)], "b", "1.1.1.1", 15, t), 900);
    }

    #[test]
    fn some_addresses_are_spared() {
        let s = shield::Shield { allow: vec!["203.0.114.0/24".into()], ..Default::default() };
        for a in ["127.0.0.1", "10.0.0.1", "203.0.114.9", "104.16.1.1", "unix:"] {
            assert!(spared(&s, a), "{a}");
        }
        assert!(!spared(&s, "8.8.8.8"));
    }
}
