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

#[cfg(test)]
mod tests {
    use super::*;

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
