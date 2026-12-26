//! Per-site traffic summary computed from the tail of the Nginx access log.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const READ_CAP: u64 = 32 * 1024 * 1024;

struct Hit<'a> {
    ip: &'a str,
    ts: i64,
    path: &'a str,
    status: u16,
    bytes: u64,
    referer: &'a str,
}

/// Combined log format: `ip - user [time] "request" status bytes "ref" "ua"`.
fn parse(line: &str) -> Option<Hit<'_>> {
    let ip = line.split(' ').next()?;
    let (_, rest) = line.split_once('[')?;
    let (time, rest) = rest.split_once(']')?;
    let ts = chrono::DateTime::parse_from_str(time, "%d/%b/%Y:%H:%M:%S %z").ok()?.timestamp();
    let mut q = rest.split('"');
    q.next()?;
    let request = q.next()?;
    let mut nums = q.next()?.split_whitespace();
    let status = nums.next()?.parse().ok()?;
    let bytes = nums.next().and_then(|b| b.parse().ok()).unwrap_or(0);
    let path = request.split(' ').nth(1).unwrap_or("-").split('?').next().unwrap_or("-");
    Some(Hit { ip, ts, path, status, bytes, referer: q.next().unwrap_or("-") })
}

fn top(map: HashMap<&str, u64>, n: usize) -> Vec<Value> {
    let mut v: Vec<_> = map.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    v.into_iter().take(n).map(|(k, c)| json!({ "key": k, "count": c })).collect()
}

fn summarize(text: &str, now: i64, hours: i64) -> Value {
    let step = if hours <= 48 { 3600 } else { 86400 };
    let end = now.div_euclid(step) * step;
    let buckets_n = (hours * 3600 / step).max(1);
    let start = end - (buckets_n - 1) * step;
    let mut buckets = vec![(0u64, 0u64, 0u64); buckets_n as usize];
    let (mut requests, mut bytes, mut classes) = (0u64, 0u64, [0u64; 6]);
    let mut ips: HashMap<&str, u64> = HashMap::new();
    let mut paths: HashMap<&str, u64> = HashMap::new();
    let mut missing: HashMap<&str, u64> = HashMap::new();
    let mut refs: HashMap<&str, u64> = HashMap::new();
    let mut visitors: HashSet<&str> = HashSet::new();
    let mut oldest = now;
    for h in text.lines().filter_map(parse) {
        oldest = oldest.min(h.ts);
        if h.ts < start || h.ts >= end + step {
            continue;
        }
        let b = &mut buckets[((h.ts - start) / step) as usize];
        b.0 += 1;
        b.1 += h.bytes;
        b.2 += (h.status >= 500) as u64;
        requests += 1;
        bytes += h.bytes;
        classes[(h.status as usize / 100).min(5)] += 1;
        visitors.insert(h.ip);
        *ips.entry(h.ip).or_default() += 1;
        *paths.entry(h.path).or_default() += 1;
        if h.status == 404 {
            *missing.entry(h.path).or_default() += 1;
        }
        if h.referer != "-" && !h.referer.is_empty() {
            *refs.entry(h.referer).or_default() += 1;
        }
    }
    json!({
        "requests": requests, "bytes": bytes, "visitors": visitors.len(), "oldest": oldest, "step": step,
        "status": { "2xx": classes[2], "3xx": classes[3], "4xx": classes[4], "5xx": classes[5] },
        "buckets": buckets.iter().enumerate().map(|(i, b)| json!({
            "ts": start + i as i64 * step, "requests": b.0, "bytes": b.1, "errors": b.2 })).collect::<Vec<_>>(),
        "top_paths": top(paths, 10), "top_ips": top(ips, 10), "top_missing": top(missing, 10), "top_referers": top(refs, 10),
    })
}

pub async fn site(state: &State, name: &str, hours: i64) -> Res<Value> {
    let h = state.cfg.hosting.as_ref().ok_or_else(|| AppError::bad("hosting is not configured"))?;
    let site = crate::model::hosting::get_site(state, name)?;
    let path = std::path::Path::new(&h.logs_dir).join(format!("{}.log", site.name));
    let size = tokio::fs::metadata(&path).await.map(|m| m.len()).unwrap_or(0);
    let text = crate::model::logs::tail_text(&path, READ_CAP).await.unwrap_or_default();
    let hours = hours.clamp(1, 24 * 31);
    let now = chrono::Utc::now().timestamp();
    let mut v = tokio::task::spawn_blocking(move || summarize(&text, now, hours))
        .await
        .map_err(|e| AppError::bad(e.to_string()))?;
    v["truncated"] = json!(size > READ_CAP);
    Ok(v)
}

// ---------------- the last 24 hours of every website ----------------

/// How much of a log is read the first time; after that only what was added.
const FIRST_READ: u64 = 8 * 1024 * 1024;

#[derive(Default)]
struct Tally {
    inode: u64,
    offset: u64,
    /// Requests by hour (Unix time / 3600).
    hours: HashMap<i64, u64>,
    /// Hours before this one were not read completely.
    since: i64,
}
static TALLY: std::sync::Mutex<Option<HashMap<std::path::PathBuf, Tally>>> = std::sync::Mutex::new(None);

impl Tally {
    fn read(&mut self, path: &std::path::Path, now: i64) -> std::io::Result<()> {
        use std::io::{Read, Seek, SeekFrom};
        use std::os::unix::fs::MetadataExt;
        let mut f = std::fs::File::open(path)?;
        let m = f.metadata()?;
        let first = self.inode == 0;
        // Rotated or emptied: start over at the top, keep what was counted.
        if m.ino() != self.inode || m.len() < self.offset {
            (self.inode, self.offset) = (m.ino(), 0);
        }
        let skip = m.len().saturating_sub(self.offset) > FIRST_READ;
        if skip {
            self.offset = m.len() - FIRST_READ;
        }
        f.seek(SeekFrom::Start(self.offset))?;
        let mut raw = Vec::new();
        f.take(FIRST_READ).read_to_end(&mut raw)?;
        // Leave a line that is still being written for the next time.
        let end = raw.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        self.offset += end as u64;
        let text = String::from_utf8_lossy(&raw[..end]);
        let mut oldest = None;
        for h in text.lines().filter_map(parse) {
            oldest.get_or_insert(h.ts / 3600);
            *self.hours.entry(h.ts / 3600).or_default() += 1;
        }
        if skip {
            self.since = oldest.unwrap_or(now / 3600);
        } else if first {
            self.since = 0;
        }
        self.hours.retain(|h, _| *h > now / 3600 - 48);
        Ok(())
    }

    fn view(&self, now: i64) -> Value {
        let last = now / 3600;
        let hours: Vec<u64> = (last - 23..=last).map(|h| self.hours.get(&h).copied().unwrap_or(0)).collect();
        json!({ "requests": hours.iter().sum::<u64>(), "hours": hours, "partial": self.since > last - 23 })
    }
}

/// Requests per hour of every website the caller may see.
pub async fn overview(state: &State) -> Res<Value> {
    let h = state.cfg.hosting.as_ref().ok_or_else(|| AppError::bad("hosting is not configured"))?;
    let dir = std::path::PathBuf::from(&h.logs_dir);
    let names: Vec<String> = crate::model::hosting::list_sites(state).await?.into_iter().map(|s| s.name).collect();
    let now = chrono::Utc::now().timestamp();
    let sites = tokio::task::spawn_blocking(move || {
        let mut all = TALLY.lock().unwrap();
        let all = all.get_or_insert_with(HashMap::new);
        let mut out = serde_json::Map::new();
        for n in names {
            let path = dir.join(format!("{n}.log"));
            let t = all.entry(path.clone()).or_default();
            if t.read(&path, now).is_ok() {
                out.insert(n, t.view(now));
            }
        }
        out
    })
    .await
    .map_err(|e| AppError::bad(e.to_string()))?;
    Ok(json!({ "sites": sites, "now": now }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hourly_counts_only_read_what_is_new() {
        use std::io::Write;
        let p = std::env::temp_dir().join(format!("rspanel-tally-{}", std::process::id()));
        let line = |t: &str| format!("1.1.1.1 - - [26/Dec/2026:{t} +0000] \"GET / HTTP/1.1\" 200 1 \"-\" \"UA\"\n");
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-26T11:30:00Z").unwrap().timestamp();
        std::fs::write(&p, line("10:00:00") + &line("11:00:00") + "1.1.1.1 - - [26/Dec").unwrap();
        let mut t = Tally::default();
        t.read(&p, now).unwrap();
        assert_eq!((t.view(now)["requests"].as_u64(), t.view(now)["partial"].as_bool()), (Some(2), Some(false)));
        // The rest of the half-written line arrives.
        std::fs::OpenOptions::new().append(true).open(&p).unwrap().write_all(b"/2026:11:10:00 +0000] \"GET / HTTP/1.1\" 200 1 \"-\" \"UA\"\n").unwrap();
        t.read(&p, now).unwrap();
        t.read(&p, now).unwrap();
        assert_eq!(t.view(now)["hours"][23], 2);
        // Emptied by rotation.
        std::fs::write(&p, line("11:20:00")).unwrap();
        t.read(&p, now).unwrap();
        assert_eq!(t.view(now)["requests"], 4);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn summary_counts_and_buckets() {
        let log = "1.1.1.1 - - [26/Dec/2026:10:05:00 +0000] \"GET /a?x=1 HTTP/1.1\" 200 100 \"-\" \"UA\"\n\
                   2.2.2.2 - - [26/Dec/2026:11:05:00 +0000] \"GET /b HTTP/1.1\" 404 50 \"https://x.y/\" \"UA\"\n\
                   garbage line\n\
                   1.1.1.1 - - [25/Dec/2026:01:00:00 +0000] \"GET /old HTTP/1.1\" 200 1 \"-\" \"UA\"\n";
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-26T11:30:00Z").unwrap().timestamp();
        let v = summarize(log, now, 24);
        assert_eq!(v["requests"], 2);
        assert_eq!(v["bytes"], 150);
        assert_eq!(v["visitors"], 2);
        assert_eq!(v["status"]["4xx"], 1);
        let b = v["buckets"].as_array().unwrap();
        assert_eq!((b.len(), &b[23]["requests"], &b[22]["requests"]), (24, &json!(1), &json!(1)));
        assert_eq!(v["top_missing"][0]["key"], "/b");
    }
}
