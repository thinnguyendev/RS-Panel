//! Reads Nginx access logs, and counts the last 24 hours of every website.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

pub struct Hit<'a> {
    pub ip: &'a str,
    pub ts: i64,
    pub path: &'a str,
    pub status: u16,
    pub bytes: u64,
    pub referer: &'a str,
}

/// Combined log format: `ip - user [time] "request" status bytes "ref" "ua"`.
pub fn parse(line: &str) -> Option<Hit<'_>> {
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
    fn lines_are_understood() {
        let h = parse("2.2.2.2 - - [26/Dec/2026:11:05:00 +0000] \"GET /b?x=1 HTTP/1.1\" 404 50 \"https://x.y/\" \"UA\"").unwrap();
        assert_eq!((h.ip, h.path, h.status, h.bytes, h.referer), ("2.2.2.2", "/b", 404, 50, "https://x.y/"));
        assert!(parse("garbage line").is_none());
    }
}
