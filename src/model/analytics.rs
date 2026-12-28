//! Traffic of each website for any period. The access logs are read once, in
//! the background, and only their totals are kept: per hour for the last days,
//! per day after that. So a range of dates does not depend on how much of the
//! log still exists.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use chrono::{Datelike, Days, Local, Months, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::hosting;
use crate::model::traffic::parse;

/// Days kept as totals, and days whose lists are kept hour by hour.
const KEEP: u64 = 400;
const DETAIL: u64 = 3;
/// Most names in a list of one hour or day; the rarest are dropped first.
const NAMES: usize = 1000;
const CHUNK: usize = 4 << 20;
/// More unread log than this is left to the background.
const SOON: u64 = 64 << 20;

// ---------------- counting different addresses ----------------

/// HyperLogLog: counts different addresses in a fixed 2 KB, about 2 % exact.
/// Small numbers come from the empty registers and are nearly exact.
#[derive(Clone)]
struct Seen(Vec<u8>);
const REGS: usize = 2048;
impl Default for Seen {
    fn default() -> Self {
        Seen(vec![0; REGS])
    }
}
impl Seen {
    fn add(&mut self, s: &str) {
        // FNV-1a, then mixed: the registers need well spread bits, and the
        // result must stay the same after a restart.
        let mut h = s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        h = (h ^ (h >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
        h = (h ^ (h >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        h ^= h >> 33;
        let i = (h as usize) & (REGS - 1);
        let rank = ((h >> 11) | (1 << 53)).trailing_zeros() as u8 + 1;
        self.0[i] = self.0[i].max(rank);
    }
    fn join(&mut self, o: &Seen) {
        self.0.iter_mut().zip(&o.0).for_each(|(a, b)| *a = (*a).max(*b));
    }
    fn count(&self) -> u64 {
        let m = REGS as f64;
        let zero = self.0.iter().filter(|r| **r == 0).count() as f64;
        let raw = 0.7213 / (1.0 + 1.079 / m) * m * m / self.0.iter().map(|r| 2f64.powi(-(*r as i32))).sum::<f64>();
        (if raw <= 2.5 * m && zero > 0.0 { m * (m / zero).ln() } else { raw }).round() as u64
    }
}
impl Serialize for Seen {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        // Mostly empty registers are written as pairs.
        let used: Vec<u8> = self.0.iter().enumerate().filter(|(_, r)| **r > 0).flat_map(|(i, r)| [(i >> 8) as u8, i as u8, *r]).collect();
        let b = base64::engine::general_purpose::STANDARD_NO_PAD;
        s.serialize_str(&if used.len() < REGS { format!("s{}", b.encode(used)) } else { format!("f{}", b.encode(&self.0)) })
    }
}
impl<'de> Deserialize<'de> for Seen {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let t = String::deserialize(d)?;
        let mut out = Seen::default();
        let (kind, body) = t.split_at_checked(1).unwrap_or(("", ""));
        let raw = base64::engine::general_purpose::STANDARD_NO_PAD.decode(body).unwrap_or_default();
        if kind == "f" && raw.len() == REGS {
            out.0 = raw;
        } else {
            for p in raw.chunks_exact(3) {
                let i = ((p[0] as usize) << 8) | p[1] as usize;
                if i < REGS { out.0[i] = p[2]; }
            }
        }
        Ok(out)
    }
}

// ---------------- totals ----------------

type Names = HashMap<String, u64>;
fn note(m: &mut Names, k: &str) {
    if let Some(n) = m.get_mut(k) {
        *n += 1;
        return;
    }
    if m.len() >= NAMES * 4 {
        shorten(m, NAMES);
    }
    m.insert(k.chars().take(300).collect(), 1);
}
fn shorten(m: &mut Names, n: usize) {
    if m.len() > n {
        let mut v: Vec<(String, u64)> = m.drain().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v.truncate(n);
        m.extend(v);
    }
}

/// What a period is described by besides its numbers.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Bag {
    paths: Names,
    ips: Names,
    refs: Names,
    missing: Names,
    seen: Seen,
}
impl Bag {
    fn join(&mut self, o: &Bag) {
        for (a, b) in [(&mut self.paths, &o.paths), (&mut self.ips, &o.ips), (&mut self.refs, &o.refs), (&mut self.missing, &o.missing)] {
            for (k, n) in b {
                *a.entry(k.clone()).or_default() += n;
            }
        }
        self.seen.join(&o.seen);
    }
    fn shorten(&mut self, n: usize) {
        [&mut self.paths, &mut self.ips, &mut self.refs, &mut self.missing].into_iter().for_each(|m| shorten(m, n));
    }
}

#[derive(Default, Clone, Copy, Serialize, Deserialize)]
struct Cell {
    n: u64,
    b: u64,
    /// 2xx, 3xx, 4xx, 5xx
    s: [u64; 4],
}
impl Cell {
    fn join(&mut self, o: &Cell) {
        self.n += o.n;
        self.b += o.b;
        (0..4).for_each(|i| self.s[i] += o.s[i]);
    }
}

/// One day by the clock of the server.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Day {
    /// By hour, as Unix time / 3600.
    hours: BTreeMap<i64, Cell>,
    /// The same while the day is recent; later only the first entry, for all of it.
    bags: BTreeMap<i64, Bag>,
}
impl Day {
    fn close(&mut self) {
        if self.bags.len() > 1 {
            let first = *self.bags.keys().next().unwrap();
            let mut all = Bag::default();
            self.bags.values().for_each(|b| all.join(b));
            self.bags = BTreeMap::from([(first, all)]);
        }
        self.bags.values_mut().for_each(|b| b.shorten(NAMES / 2));
    }
}

// ---------------- reading the logs ----------------

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Mark {
    inode: u64,
    offset: u64,
    /// Older files that still have to be read when a website is new here.
    queue: Vec<PathBuf>,
    started: bool,
}
#[derive(Default)]
struct Site {
    dir: PathBuf,
    log: PathBuf,
    mark: Mark,
    /// Days that changed since they were written.
    open: BTreeMap<NaiveDate, Day>,
    loaded: bool,
}

fn date_of(ts: i64) -> NaiveDate {
    Local.timestamp_opt(ts, 0).single().unwrap_or_default().date_naive()
}
/// The first second of a day by the clock of the server.
fn start_of(d: NaiveDate) -> i64 {
    // Where a clock change skips midnight, the day starts an hour later.
    (0..3).find_map(|h| Local.from_local_datetime(&d.and_hms_opt(h, 0, 0)?).earliest()).map_or(0, |t| t.timestamp())
}

impl Site {
    fn file(&self, d: NaiveDate) -> PathBuf {
        self.dir.join(format!("{d}.json"))
    }
    fn day(&self, d: NaiveDate) -> Day {
        std::fs::read(self.file(d)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn days(&self) -> Vec<NaiveDate> {
        let mut v: Vec<NaiveDate> = std::fs::read_dir(&self.dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".json")?.parse().ok()).chain(self.open.keys().copied()).collect();
        v.sort();
        v.dedup();
        v
    }

    fn add(&mut self, text: &str) {
        // Neighbouring lines share their hour, so the day is looked up rarely.
        let mut hour = i64::MIN;
        let mut date = NaiveDate::default();
        for h in text.lines().filter_map(parse) {
            let t = h.ts.div_euclid(3600);
            if t != hour {
                (hour, date) = (t, date_of(h.ts));
                if !self.open.contains_key(&date) {
                    let d = self.day(date);
                    self.open.insert(date, d);
                }
            }
            let day = self.open.get_mut(&date).unwrap();
            let c = day.hours.entry(t).or_default();
            c.n += 1;
            c.b += h.bytes;
            if let Some(s) = (h.status as usize / 100).checked_sub(2).and_then(|i| c.s.get_mut(i)) {
                *s += 1;
            }
            let bag = day.bags.entry(t).or_default();
            note(&mut bag.paths, h.path);
            note(&mut bag.ips, h.ip);
            bag.seen.add(h.ip);
            if h.status == 404 {
                note(&mut bag.missing, h.path);
            }
            if h.referer != "-" && !h.referer.is_empty() {
                note(&mut bag.refs, h.referer);
            }
        }
    }

    fn load(&mut self) {
        if !std::mem::replace(&mut self.loaded, true) {
            self.mark = std::fs::read(self.dir.join("mark")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        }
    }
    /// The position and the totals belong together, so the position is
    /// written last: a crash in between counts a few lines twice, never none.
    fn save(&mut self) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(&self.dir)?;
        std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o700))?;
        let put = |p: PathBuf, b: Vec<u8>| { let t = p.with_extension("tmp"); std::fs::write(&t, b)?; std::fs::rename(t, p) };
        let fresh = Local::now().date_naive() - Days::new(DETAIL);
        for (d, day) in &mut self.open {
            if *d < fresh {
                day.close();
            } else {
                day.bags.values_mut().for_each(|b| b.shorten(NAMES));
            }
            put(self.dir.join(format!("{d}.json")), serde_json::to_vec(day)?)?;
        }
        self.open.clear();
        put(self.dir.join("mark"), serde_json::to_vec(&self.mark)?)
    }

    /// The same file under another name, after it was put aside.
    fn moved(&self, inode: u64) -> Option<PathBuf> {
        let dir = self.log.parent()?;
        let subs = std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path());
        std::iter::once(dir.to_path_buf()).chain(subs).find_map(|d| std::fs::read_dir(d).ok()?.flatten().find(|e| e.metadata().is_ok_and(|m| m.is_file() && m.ino() == inode)).map(|e| e.path()))
    }
    /// Files of this log that were put aside before the panel looked, oldest first.
    fn older(&self) -> Vec<PathBuf> {
        let Some(dir) = self.log.parent() else { return vec![] };
        let name = self.log.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir).into_iter().flatten().flatten()
            .filter(|e| e.file_name().to_str().and_then(|n| n.strip_prefix(&name)).is_some_and(|r| r.starts_with(['.', '-']) && (r.ends_with(".gz") || r[1..].chars().all(|c| c.is_ascii_digit()))))
            .filter_map(|e| { let m = e.metadata().ok().filter(|m| m.is_file())?; Some((m.modified().ok()?, e.path())) })
            .collect();
        v.sort();
        v.into_iter().map(|x| x.1).collect()
    }

    /// Bytes that are not counted yet.
    fn behind(&self) -> u64 {
        let len = std::fs::metadata(&self.log).map_or(0, |m| m.len());
        let new = if len < self.mark.offset { len } else { len - self.mark.offset };
        new + self.mark.queue.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum::<u64>()
    }

    /// Whole lines from `from` on; returns how far it got.
    fn read(&mut self, path: &Path, from: u64) -> std::io::Result<u64> {
        let mut f = std::fs::File::open(path)?;
        f.seek(SeekFrom::Start(from))?;
        let mut raw = vec![];
        f.take(CHUNK as u64).read_to_end(&mut raw)?;
        // A line that is still being written waits for the next time.
        let end = match raw.iter().rposition(|b| *b == b'\n') {
            Some(i) => i + 1,
            None if raw.len() == CHUNK => CHUNK,
            None => 0,
        };
        self.add(&String::from_utf8_lossy(&raw[..end]));
        Ok(from + end as u64)
    }

    /// Count one more piece. False when nothing is left.
    fn step(&mut self) -> std::io::Result<bool> {
        self.load();
        if !self.mark.started {
            self.mark.started = true;
            self.mark.queue = self.older();
        }
        if let Some(p) = self.mark.queue.first().cloned() {
            if p.extension().is_some_and(|e| e == "gz") {
                self.unpack(&p)?;
            } else {
                let mut at = 0;
                loop {
                    let next = self.read(&p, at).unwrap_or(at);
                    if next == at { break }
                    at = next;
                }
            }
            self.mark.queue.remove(0);
            self.save()?;
            return Ok(true);
        }
        let m = match std::fs::metadata(&self.log) {
            Ok(m) => m,
            Err(_) => return Ok(false),
        };
        if self.mark.inode != 0 && m.ino() != self.mark.inode {
            // Rotated: first the end of the old file.
            if let Some(old) = self.moved(self.mark.inode) {
                let next = self.read(&old, self.mark.offset)?;
                if next > self.mark.offset {
                    self.mark.offset = next;
                    return Ok(true);
                }
            }
            self.mark.offset = 0;
        } else if m.len() < self.mark.offset {
            self.mark.offset = 0;
        }
        self.mark.inode = m.ino();
        let log = self.log.clone();
        let next = self.read(&log, self.mark.offset)?;
        let more = next > self.mark.offset;
        self.mark.offset = next;
        Ok(more)
    }
    fn unpack(&mut self, p: &Path) -> std::io::Result<()> {
        let mut c = std::process::Command::new("gzip").arg("-dc").arg(p).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn()?;
        let mut out = c.stdout.take().unwrap();
        let mut rest: Vec<u8> = vec![];
        loop {
            let n = (&mut out).take(CHUNK as u64).read_to_end(&mut rest)?;
            let end = if n == 0 { rest.len() } else { rest.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1) };
            self.add(&String::from_utf8_lossy(&rest[..end]));
            rest.drain(..end);
            if n == 0 { break }
        }
        c.wait().map(|_| ())
    }
}

static SITES: Mutex<Option<HashMap<String, Arc<Mutex<Site>>>>> = Mutex::new(None);
fn root(state: &State) -> PathBuf {
    state.cfg.data_path("analytics")
}
fn site(state: &State, name: &str) -> Res<Arc<Mutex<Site>>> {
    let h = state.cfg.hosting.as_ref().ok_or_else(|| AppError::bad("hosting is not configured"))?;
    let mut g = SITES.lock().unwrap_or_else(|e| e.into_inner());
    Ok(g.get_or_insert_with(HashMap::new).entry(name.into()).or_insert_with(|| Arc::new(Mutex::new(Site { dir: root(state).join(name), log: Path::new(&h.logs_dir).join(format!("{name}.log")), ..Default::default() }))).clone())
}

/// A deleted website takes its totals with it.
pub fn forget(state: &State, name: &str) {
    if hosting::valid_domain(name) {
        if let Some(m) = SITES.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            m.remove(name);
        }
        let _ = std::fs::remove_dir_all(root(state).join(name));
    }
}

/// Reads what is new every few minutes, so nothing is lost when logs rotate.
pub async fn run(state: State) {
    tokio::time::sleep(Duration::from_secs(15)).await;
    loop {
        let st = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            for s in hosting::all_sites(&st).unwrap_or_default() {
                let Ok(one) = site(&st, &s.name) else { return };
                let mut n = 0;
                loop {
                    // Released between pieces, so the page can show progress.
                    let mut g = one.lock().unwrap_or_else(|e| e.into_inner());
                    let more = g.step().unwrap_or(false);
                    n += 1;
                    if !more || n % 25 == 0 {
                        if let Err(e) = g.save() { eprintln!("analytics: {}: {e}", s.name) }
                    }
                    if !more {
                        let old = Local::now().date_naive() - Days::new(KEEP);
                        let fresh = Local::now().date_naive() - Days::new(DETAIL);
                        for d in g.days() {
                            if d < old {
                                let _ = std::fs::remove_file(g.file(d));
                            } else if d < fresh && d >= fresh - Days::new(3) {
                                let day = g.day(d);
                                if day.bags.len() > 1 { g.open.insert(d, day); }
                            }
                        }
                        if !g.open.is_empty() { let _ = g.save(); }
                        break;
                    }
                    drop(g);
                    // A big log at the first start must not take a whole core.
                    std::thread::sleep(Duration::from_millis(40));
                }
            }
        }).await;
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

// ---------------- for the page ----------------

#[derive(Deserialize)]
pub struct Range {
    #[serde(default)]
    pub range: String,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
}

/// The first second and the one after the last.
fn period(r: &Range, now: i64) -> Res<(i64, i64)> {
    let today = date_of(now);
    let days = |a: NaiveDate, b: NaiveDate| (start_of(a), start_of(b + Days::new(1)));
    let month = today.with_day(1).unwrap_or(today);
    Ok(match r.range.as_str() {
        "" | "24h" => { let end = (now.div_euclid(3600) + 1) * 3600; (end - 86_400, end) }
        "today" => days(today, today),
        "yesterday" => days(today - Days::new(1), today - Days::new(1)),
        "7d" => days(today - Days::new(6), today),
        "30d" => days(today - Days::new(29), today),
        "month" => days(month, today),
        "last_month" => days(month - Months::new(1), month - Days::new(1)),
        "year" => days(NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today), today),
        "custom" => {
            let get = |s: &str| s.parse::<NaiveDate>().map_err(|_| AppError::bad("choose both dates"));
            let (a, b) = (get(&r.from)?, get(&r.to)?);
            if b < a { return Err(AppError::bad("the first date is after the last one")); }
            if (b - a).num_days() > KEEP as i64 { return Err(AppError::bad("this period is too long")); }
            days(a, b)
        }
        _ => return Err(AppError::bad("unknown period")),
    })
}

fn collect(s: &Site, from: i64, to: i64) -> (BTreeMap<i64, Cell>, Bag) {
    let (mut hours, mut bag) = (BTreeMap::new(), Bag::default());
    let mut d = date_of(from);
    while d <= date_of(to - 1) {
        let own;
        let day = match s.open.get(&d) { Some(x) => x, None => { own = s.day(d); &own } };
        let (a, b) = (from.div_euclid(3600), (to - 1).div_euclid(3600));
        hours.extend(day.hours.range(a..=b).map(|(h, c)| (*h, *c)));
        // A closed day has one entry, which counts when the day starts in the period.
        day.bags.range(a..=b).for_each(|(_, x)| bag.join(x));
        d = d + Days::new(1);
    }
    (hours, bag)
}
fn total(hours: &BTreeMap<i64, Cell>) -> Cell {
    let mut t = Cell::default();
    hours.values().for_each(|c| t.join(c));
    t
}

/// (length, start, time to show) of each bar.
fn bars(from: i64, to: i64) -> (&'static str, Vec<(i64, i64, i64)>) {
    let days = (to - from) / 86_400;
    if days <= 2 {
        return ("hour", (from.div_euclid(3600)..to.div_euclid(3600)).map(|h| (h * 3600, (h + 1) * 3600, h * 3600)).collect());
    }
    let mut out = vec![];
    let mut d = date_of(from);
    let last = date_of(to - 1);
    while d <= last {
        let next = if days > 92 { d.with_day(1).unwrap_or(d) + Months::new(1) } else { d + Days::new(1) };
        let (a, b) = (start_of(d), start_of(next).min(to));
        // Noon is the same date in nearly every time zone the page may use.
        out.push((a, b, a + 43_200));
        d = next;
    }
    (if days > 92 { "month" } else { "day" }, out)
}

fn view(s: &Site, from: i64, to: i64, now: i64) -> Value {
    let (hours, bag) = collect(s, from, to);
    let t = total(&hours);
    let (step, bars) = bars(from, to);
    let list = |m: &Names| { let mut v: Vec<_> = m.iter().collect(); v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0))); v.into_iter().take(10).map(|(k, n)| json!({ "key": k, "count": n })).collect::<Vec<_>>() };
    let days = s.days();
    let first = days.first().map(|d| start_of(*d));
    // The same length of time right before; only when all of it was recorded.
    let until = to.min(now);
    let before = first.filter(|f| *f <= from - (to - from) && until > from).map(|_| {
        let (h, b) = collect(s, from - (to - from), until - (to - from));
        let t = total(&h);
        json!({ "requests": t.n, "bytes": t.b, "visitors": b.seen.count() })
    });
    json!({
        "from": from, "to": to, "from_date": date_of(from).to_string(), "to_date": date_of(to - 1).to_string(), "step": step,
        "first_date": days.first().map(|d| d.to_string()), "today": date_of(now).to_string(), "timezone": crate::model::prefs::server_timezone(),
        "requests": t.n, "bytes": t.b, "visitors": bag.seen.count(), "previous": before,
        "status": { "2xx": t.s[0], "3xx": t.s[1], "4xx": t.s[2], "5xx": t.s[3] },
        "buckets": bars.iter().map(|(a, b, show)| {
            let c = total(&hours.range(a.div_euclid(3600)..b.div_euclid(3600)).map(|(h, c)| (*h, *c)).collect());
            json!({ "ts": show, "requests": c.n, "bytes": c.b, "errors": c.s[3] })
        }).collect::<Vec<_>>(),
        "top_paths": list(&bag.paths), "top_ips": list(&bag.ips), "top_missing": list(&bag.missing), "top_referers": list(&bag.refs),
    })
}

pub async fn report(state: &State, name: &str, r: &Range) -> Res<Value> {
    let name = hosting::get_site(state, name)?.name;
    let now = chrono::Utc::now().timestamp();
    let (from, to) = period(r, now)?;
    let one = site(state, &name)?;
    tokio::task::spawn_blocking(move || {
        let mut s = one.lock().unwrap_or_else(|e| e.into_inner());
        s.load();
        if s.mark.started && s.behind() < SOON && s.mark.queue.is_empty() {
            while s.step().unwrap_or(false) {}
        }
        let left = if s.mark.started { s.behind() } else { std::fs::metadata(&s.log).map_or(0, |m| m.len()).max(1) };
        let mut v = view(&s, from, to, now);
        v["pending"] = json!(if left > 1 << 20 || !s.mark.started { left } else { 0 });
        Ok(v)
    })
    .await
    .map_err(|e| AppError::bad(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(t: i64, ip: &str, path: &str, status: u16) -> String {
        format!("{ip} - - [{}] \"GET {path} HTTP/1.1\" {status} 100 \"-\" \"UA\"\n", chrono::DateTime::from_timestamp(t, 0).unwrap().format("%d/%b/%Y:%H:%M:%S +0000"))
    }
    fn temp(n: &str) -> (PathBuf, Site) {
        let d = std::env::temp_dir().join(format!("rspanel-an-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("logs")).unwrap();
        let s = Site { dir: d.join("data"), log: d.join("logs/a.log"), ..Default::default() };
        (d, s)
    }

    #[test]
    fn different_periods_give_different_numbers() {
        let (dir, mut s) = temp("range");
        let now = start_of(date_of(chrono::Utc::now().timestamp())) + 10 * 3600;
        let mut text = String::new();
        for day in 0..40i64 {
            for n in 0..=day { text += &line(now - day * 86_400 - 60, &format!("10.0.{day}.{n}"), &format!("/{day}"), 200); }
        }
        // Oldest first, as a log is.
        let mut l: Vec<&str> = text.lines().collect();
        l.reverse();
        std::fs::write(&s.log, l.join("\n") + "\n").unwrap();
        while s.step().unwrap() {}
        s.save().unwrap();
        let get = |r: &str, from: &str, to: &str| { let (a, b) = period(&Range { range: r.into(), from: from.into(), to: to.into() }, now).unwrap(); view(&s, a, b, now) };
        assert_eq!(get("today", "", "")["requests"], 1);
        assert_eq!(get("yesterday", "", "")["requests"], 2);
        let week = get("7d", "", "");
        assert_eq!((&week["requests"], &week["visitors"], week["buckets"].as_array().unwrap().len()), (&json!(28), &json!(28), 7));
        assert_eq!(week["top_paths"][0]["key"], "/6");
        assert_eq!(week["previous"]["requests"], (8..=14).sum::<i64>());
        assert_eq!(get("30d", "", "")["requests"], 465);
        let d = |n: i64| date_of(now - n * 86_400).to_string();
        let one = get("custom", &d(12), &d(11));
        assert_eq!((&one["requests"], &one["top_ips"].as_array().unwrap().len()), (&json!(25), &10));
        assert!(period(&Range { range: "custom".into(), from: d(1), to: d(2) }, now).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rotation_loses_and_repeats_nothing() {
        let (dir, mut s) = temp("rotate");
        let t = chrono::Utc::now().timestamp() - 600;
        let count = |s: &Site| view(s, t - 86_400, t + 86_400, t + 700)["requests"].as_u64().unwrap();
        std::fs::write(dir.join("logs/a.log.2"), line(t - 50, "1.1.1.1", "/", 200)).unwrap();
        std::fs::write(&s.log, line(t, "1.1.1.1", "/", 200)).unwrap();
        while s.step().unwrap() {}
        assert_eq!(count(&s), 2);
        use std::io::Write;
        std::fs::OpenOptions::new().append(true).open(&s.log).unwrap().write_all(line(t + 1, "1.1.1.1", "/", 200).as_bytes()).unwrap();
        std::fs::rename(&s.log, dir.join("logs/a.log.1")).unwrap();
        std::fs::write(&s.log, line(t + 2, "1.1.1.1", "/", 404) + "1.1.1.1 - - [half").unwrap();
        while s.step().unwrap() {}
        s.save().unwrap();
        assert_eq!(count(&s), 4);
        // After a restart nothing is counted again.
        let mut again = Site { dir: s.dir.clone(), log: s.log.clone(), ..Default::default() };
        while again.step().unwrap() {}
        assert_eq!(count(&again), 4);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn addresses_are_counted_well() {
        for n in [1u32, 50, 1000, 40_000] {
            let mut s = Seen::default();
            for i in 0..n { s.add(&format!("10.{}.{}.{}", i >> 16, (i >> 8) & 255, i & 255)); s.add("10.0.0.0"); }
            let back: Seen = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
            let got = back.count() as f64;
            assert!((got - n as f64).abs() <= (n as f64 * 0.06).max(1.0), "{n}: {got}");
        }
    }
}
