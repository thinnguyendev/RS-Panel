//! Download a file from an address into the file manager.
//!
//! The address comes from the user, so the panel must not become a way into
//! the server's own network: names are resolved here, private addresses are
//! refused at the moment of connecting, and every redirect is checked again.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::Url;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;

use crate::model::config::State;
use crate::model::db::Account;
use crate::model::err::{AppError, Res};
use crate::model::files::{self, Fs, Op};
use crate::model::{access, isolate, net};

const MAX_BYTES: u64 = 20 * 1024 * 1024 * 1024;
/// Never fill the disk completely.
const KEEP_FREE: u64 = 1024 * 1024 * 1024;
const PARALLEL: usize = 3;
const STALLED: Duration = Duration::from_secs(60);

struct Task {
    id: u64,
    owner: i64,
    path: String,
    host: String,
    total: Option<u64>,
    done: AtomicU64,
    /// None while it runs.
    result: Mutex<Option<Result<(), String>>>,
    stop: tokio::sync::Notify,
}
static TASKS: Mutex<Vec<Arc<Task>>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

fn reachable(state: &State, ip: IpAddr) -> bool {
    net::is_public(ip) && !net::is_own(ip) && state.cfg.public_ip() != Some(ip)
}

struct PublicOnly(State);
impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        let state = self.0.clone();
        Box::pin(async move {
            let all: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0)).await?.filter(|a| reachable(&state, a.ip())).collect();
            if all.is_empty() {
                return Err("this address points into a private network".into());
            }
            Ok(Box::new(all.into_iter()) as Addrs)
        })
    }
}

/// Names go through the resolver above; plain addresses do not, so they are
/// checked here, for the first request and for every redirect.
fn check_url(state: &State, u: &Url) -> Result<(), &'static str> {
    if !matches!(u.scheme(), "http" | "https") {
        return Err("only http and https addresses can be downloaded");
    }
    let host = u.host_str().ok_or("enter a full address")?;
    match host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() {
        Ok(ip) if !reachable(state, ip) => Err("this address points into a private network"),
        _ => Ok(()),
    }
}

fn reason(e: &reqwest::Error) -> String {
    // The innermost cause says what went wrong; the address itself may hold a token.
    let mut cause: &dyn std::error::Error = e;
    while let Some(c) = cause.source() {
        cause = c;
    }
    let text = cause.to_string();
    if e.is_timeout() { "the other server did not answer in time".into() } else { text.chars().take(200).collect() }
}

fn unpercent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(x)) => { out.push(x); i += 3; }
            (c, _) => { out.push(c); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A plain file name out of what the user, the other server or the address says.
fn file_name(wanted: &str, disposition: &str, url: &Url) -> String {
    let star = disposition.split(';').find_map(|p| p.trim().strip_prefix("filename*=")).and_then(|v| v.split_once("''")).map(|(_, v)| unpercent(v.trim_matches('"')));
    let plain = disposition.split(';').find_map(|p| p.trim().strip_prefix("filename=")).map(|v| v.trim_matches('"').to_string());
    let last = url.path_segments().and_then(|mut s| s.next_back()).map(unpercent);
    for n in [Some(wanted.trim().to_string()), star, plain, last].into_iter().flatten() {
        let n: String = n.rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control()).collect();
        let n = n.trim().trim_start_matches('-');
        if !n.is_empty() && n != "." && n != ".." {
            let mut n = n.to_string();
            while n.len() > 200 {
                n.pop();
            }
            return n;
        }
    }
    "download".into()
}

fn free_space(dir: &str) -> u64 {
    let Ok(c) = std::ffi::CString::new(dir) else { return u64::MAX };
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(c.as_ptr(), s.as_mut_ptr()) } != 0 {
        return u64::MAX;
    }
    let s = unsafe { s.assume_init() };
    s.f_bavail as u64 * s.f_frsize as u64
}

async fn op(state: &State, who: &Option<Arc<Account>>, fs: &Fs, op: Op) -> Res<Value> {
    match who {
        Some(a) => isolate::file_op(state, a, fs, &op).await,
        None => files::run(fs, op).await,
    }
}

/// Connect, choose the name and start copying in the background.
pub async fn start(state: &State, url: &str, dir: &str, name: &str) -> Res<Value> {
    let who = access::sub();
    let owner = who.as_ref().map_or(0, |a| a.id);
    if url.len() > 4000 {
        return Err(AppError::bad("the address is too long"));
    }
    let url = Url::parse(url.trim()).map_err(|_| AppError::bad("enter a full address such as https://example.com/file.zip"))?;
    check_url(state, &url).map_err(AppError::bad)?;
    if TASKS.lock().unwrap().iter().filter(|t| t.owner == owner && t.result.lock().unwrap().is_none()).count() >= PARALLEL {
        return Err(AppError::new(StatusCode::TOO_MANY_REQUESTS, format!("wait until one of the {PARALLEL} running downloads is finished")));
    }
    let fs = Fs::for_request(state)?;
    let s = state.clone();
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(15))
        .dns_resolver(Arc::new(PublicOnly(state.clone())))
        .redirect(reqwest::redirect::Policy::custom(move |a| {
            if a.previous().len() > 8 {
                return a.error("too many redirects");
            }
            match check_url(&s, a.url()) {
                Ok(()) => a.follow(),
                Err(e) => a.error(e),
            }
        }))
        .build()?;
    let refused = |m: String| AppError::new(StatusCode::BAD_GATEWAY, format!("The download did not start: {m}"));
    let res = tokio::time::timeout(Duration::from_secs(30), client.get(url).header("User-Agent", "rspanel").send())
        .await
        .map_err(|_| refused("the other server did not answer in time".into()))?
        .map_err(|e| refused(reason(&e)))?;
    if !res.status().is_success() {
        return Err(refused(format!("the other server answered {}", res.status())));
    }
    let total = res.content_length();
    let room = free_space(&state.cfg.hosting.as_ref().map_or(state.cfg.files_root.clone(), |h| h.sites_root.clone())).saturating_sub(KEEP_FREE);
    let limit = MAX_BYTES.min(room);
    if total.is_some_and(|t| t > limit) {
        return Err(AppError::bad("the file is larger than the space that is left on this server, or over 20 GB"));
    }
    let disposition = res.headers().get("content-disposition").and_then(|v| v.to_str().ok()).unwrap_or("");
    let name = file_name(name, disposition, res.url());
    let path = match dir.trim_matches('/') { "" => name, d => format!("{d}/{name}") };
    // Takes the name, and fails when something is already there.
    op(state, &who, &fs, Op::Write { path: path.clone(), content: String::new(), create_only: true }).await?;

    let task = Arc::new(Task {
        id: NEXT.fetch_add(1, Ordering::Relaxed), owner, path: path.clone(), host: res.url().host_str().unwrap_or("").into(), total,
        done: AtomicU64::new(0), result: Mutex::new(None), stop: tokio::sync::Notify::new(),
    });
    {
        let mut all = TASKS.lock().unwrap();
        // Finished ones are kept only for a last look at their result.
        while all.len() >= 50 {
            let Some(i) = all.iter().position(|t| t.result.lock().unwrap().is_some()) else { break };
            all.remove(i);
        }
        all.push(task.clone());
    }
    let (state, t) = (state.clone(), task.clone());
    tokio::spawn(async move {
        let r = tokio::select! {
            r = copy(&state, &who, &fs, &t, res, limit) => r,
            _ = t.stop.notified() => Err("cancelled".to_string()),
        };
        if r.is_err() {
            let _ = op(&state, &who, &fs, Op::Delete { path: t.path.clone() }).await;
        }
        *t.result.lock().unwrap() = Some(r);
    });
    Ok(json!({ "id": task.id, "path": path, "host": task.host }))
}

async fn copy(state: &State, who: &Option<Arc<Account>>, fs: &Fs, t: &Task, mut res: reqwest::Response, limit: u64) -> Result<(), String> {
    enum To {
        Own(tokio::fs::File),
        Sub(isolate::In),
    }
    let mut to = match who {
        Some(a) => To::Sub(isolate::file_in(state, a, fs, &t.path).await.map_err(|e| e.msg)?),
        None => {
            let p = files::resolve(fs, &t.path).map_err(|e| e.msg)?.1;
            To::Own(tokio::fs::File::from_std(files::open_new(&p, false).map_err(|e| e.to_string())?))
        }
    };
    loop {
        let chunk = tokio::time::timeout(STALLED, res.chunk()).await.map_err(|_| "the other server stopped sending".to_string())?.map_err(|e| reason(&e))?;
        let Some(chunk) = chunk else { break };
        if t.done.fetch_add(chunk.len() as u64, Ordering::Relaxed) + chunk.len() as u64 > limit {
            return Err("the file does not fit on this server".into());
        }
        let r = match &mut to {
            To::Own(f) => f.write_all(&chunk).await,
            To::Sub(f) => f.write(&chunk).await,
        };
        if let Err(e) = r {
            return Err(match to { To::Sub(f) => f.finish().await.err().map_or(e.to_string(), |e| e.msg), _ => e.to_string() });
        }
    }
    match to {
        To::Own(mut f) => f.flush().await.map_err(|e| e.to_string()),
        To::Sub(f) => f.finish().await.map_err(|e| e.msg),
    }
}

fn mine() -> i64 {
    access::sub().map_or(0, |a| a.id)
}

pub fn list() -> Value {
    let me = mine();
    let all: Vec<Value> = TASKS.lock().unwrap().iter().filter(|t| t.owner == me).map(|t| {
        let r = t.result.lock().unwrap();
        json!({ "id": t.id, "path": t.path, "host": t.host, "total": t.total, "done": t.done.load(Ordering::Relaxed),
            "state": match &*r { None => "running", Some(Ok(())) => "done", Some(Err(_)) => "failed" }, "error": match &*r { Some(Err(e)) => Some(e), _ => None } })
    }).collect();
    json!({ "downloads": all })
}

/// Stop a running download, or forget a finished one.
pub fn remove(id: u64) -> Res<()> {
    let me = mine();
    let mut all = TASKS.lock().unwrap();
    let i = all.iter().position(|t| t.id == id && t.owner == me).ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "no such download"))?;
    if all[i].result.lock().unwrap().is_none() {
        all[i].stop.notify_one();
    } else {
        all.remove(i);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside_the_folder() {
        let u = Url::parse("https://example.com/a/my%20file.zip?x=1").unwrap();
        assert_eq!(file_name("", "", &u), "my file.zip");
        assert_eq!(file_name("", "attachment; filename=\"../../etc/cron.d/x\"", &u), "x");
        assert_eq!(file_name("", "attachment; filename*=UTF-8''..%2F..%2Fb%C3%A9.zip", &u), "bé.zip");
        assert_eq!(file_name("/tmp/../own.zip", "", &u), "own.zip");
        assert_eq!(file_name("--checkpoint", "", &u), "checkpoint");
        assert_eq!(file_name("..", "", &Url::parse("https://example.com/").unwrap()), "download");
    }
}
