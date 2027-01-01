use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

/// How often an open connection makes sure that its session still exists. It
/// must not outlive signing out, a new password or a deleted account.
const CHECK: Duration = Duration::from_secs(3);

/// WebSocket that streams live system metrics from the broadcast bus.
pub async fn ws_dashboard(mut socket: WebSocket, allowed: impl Fn() -> bool) {
    let mut rx = crate::model::realtime::subscribe();
    let mut check = tokio::time::interval(CHECK);
    loop {
        tokio::select! {
            _ = check.tick() => if !allowed() { break },
            msg = rx.recv() => {
                match msg {
                    Ok(text) => {
                        if socket.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            incoming = socket.next() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(p))) => {
                        if socket.send(Message::Pong(p)).await.is_err() { break; }
                    }
                    Some(Ok(Message::Text(t))) => {
                        if t.as_str() == "ping" {
                            if socket.send(Message::Text("pong".into())).await.is_err() { break; }
                        }
                    }
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
}

// ---------------- shells ----------------

/// Output that a shell remembers, so that a page which comes back shows it.
const MEMORY: usize = 512 * 1024;
/// How far a shell may run ahead of a page before it waits for it.
const AHEAD: u64 = 256 * 1024;
/// A shell that is not kept ends this long after the last page left it. Long
/// enough for reloading, a phone that sleeps or a bad connection.
const GRACE: Duration = Duration::from_secs(10 * 60);
/// What an ended shell printed last stays readable for a day.
const READABLE: Duration = Duration::from_secs(86_400);
const MAX_SHELLS: usize = 20;

static SHELLS: Mutex<BTreeMap<String, Arc<Shell>>> = Mutex::new(BTreeMap::new());

#[derive(Default)]
struct Output {
    data: VecDeque<u8>,
    /// Bytes printed since the start; `data` holds the last ones.
    end: u64,
    /// A program such as an editor uses the whole screen now.
    full_screen: bool,
}

impl Output {
    fn push(&mut self, bytes: &[u8]) {
        // The sequence may be split between two reads.
        let old: Vec<u8> = self.data.iter().rev().take(7).rev().copied().collect();
        let seen = [old.as_slice(), bytes].concat();
        if let Some(w) = seen.windows(8).rev().find(|w| *w == b"\x1b[?1049h" || *w == b"\x1b[?1049l") {
            self.full_screen = w[7] == b'h';
        }
        self.data.extend(bytes);
        self.end += bytes.len() as u64;
        let extra = self.data.len().saturating_sub(MEMORY);
        self.data.drain(..extra);
    }
    fn start(&self) -> u64 {
        self.end - self.data.len() as u64
    }
    /// Everything that is remembered, from the start of a line.
    fn replay(&self) -> Vec<u8> {
        let mut v: Vec<u8> = self.data.iter().copied().collect();
        if self.start() > 0 {
            let line = v.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
            v.drain(..line);
            if self.full_screen {
                v.splice(..0, *b"\x1b[?1049h");
            }
        }
        v
    }
    /// What was printed after `pos`, a part at a time. None: that is gone.
    fn after(&self, pos: u64) -> Option<Vec<u8>> {
        let skip = pos.checked_sub(self.start())? as usize;
        Some(self.data.iter().skip(skip).take(64 * 1024).copied().collect())
    }
}

struct Meta {
    name: String,
    keep: bool,
    /// Since when no page shows it.
    alone: Option<Instant>,
}

/// One page that shows a shell: how far it has read, and whether it is too
/// slow to wait for.
#[derive(Default)]
struct Reader {
    at: AtomicU64,
    slow: AtomicBool,
}

/// A shell lives in the panel, not in the page that shows it: pages come and
/// go, and several can show the same one.
pub struct Shell {
    id: String,
    user: i64,
    number: u32,
    root: bool,
    /// Folder it was started in, as the file manager names it.
    from: Option<String>,
    created: i64,
    meta: Mutex<Meta>,
    out: Mutex<Output>,
    news: watch::Sender<()>,
    input: mpsc::Sender<Vec<u8>>,
    pty: Mutex<Box<dyn MasterPty + Send>>,
    pid: i32,
    readers: Mutex<Vec<Arc<Reader>>>,
    ended: Mutex<Option<Instant>>,
}

impl Shell {
    fn json(&self) -> Value {
        let m = self.meta.lock().unwrap();
        json!({ "id": self.id, "number": self.number, "name": m.name, "keep": m.keep, "root": self.root, "dir": self.from, "created": self.created, "ended": self.ended.lock().unwrap().is_some() })
    }
    fn print(&self, bytes: &[u8]) {
        self.out.lock().unwrap().push(bytes);
        self.news.send_replace(());
    }
    fn resize(&self, cols: u64, rows: u64) {
        let (cols, rows) = (cols.clamp(2, 1000) as u16, rows.clamp(2, 1000) as u16);
        let _ = self.pty.lock().unwrap().resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
    }
    /// Let a page that is behind catch up, but not for long: one that hangs
    /// must not stop the work in the shell.
    fn wait_for_readers(&self) {
        let end = self.out.lock().unwrap().end;
        let started = Instant::now();
        loop {
            let late: Vec<Arc<Reader>> = self.readers.lock().unwrap().iter().filter(|r| !r.slow.load(Relaxed) && end - r.at.load(Relaxed).min(end) > AHEAD).cloned().collect();
            if late.is_empty() {
                return;
            }
            if started.elapsed() > Duration::from_secs(3) {
                late.iter().for_each(|r| r.slow.store(true, Relaxed));
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    /// End the shell and everything that still belongs to it.
    async fn stop(&self) {
        if self.ended.lock().unwrap().is_some() {
            return;
        }
        if self.root {
            let _ = crate::model::cmd::run("systemctl", &["stop", &unit(&self.id)], Duration::from_secs(20)).await;
        }
        // The same as closing the window of a terminal.
        unsafe { libc::kill(-self.pid, libc::SIGHUP) };
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if self.ended.lock().unwrap().is_some() {
                return;
            }
        }
        unsafe { libc::kill(-self.pid, libc::SIGKILL) };
    }
}

fn unit(id: &str) -> String {
    format!("rspanel-terminal-{id}.service")
}

/// One word for a shell, whatever the folder is called.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn command(user: Option<&str>, root: bool, dir: Option<&str>, id: &str) -> CommandBuilder {
    let mut cmd = if root {
        // A transient unit is not bound by the panel's own sandbox.
        let mut c = CommandBuilder::new("systemd-run");
        c.args(["--quiet", "--collect", "--wait", "--pty", "--setenv=TERM=xterm-256color", "--setenv=HOME=/root"]);
        c.arg(format!("--unit={}", unit(id)));
        c.arg(format!("--working-directory={}", dir.unwrap_or("/root")));
        c.args(["/bin/bash", "-l"]);
        c
    } else if let Some(user) = user.filter(|u| valid_unix_user(u) && unsafe { libc::geteuid() } == 0) {
        // Running as root: drop to the configured user for the shell.
        let mut c = CommandBuilder::new("runuser");
        c.arg("-l");
        c.arg(user);
        if let Some(d) = dir {
            // Without access the shell says so and stays in the home folder.
            c.arg("--session-command");
            c.arg(format!("cd {}; exec \"$SHELL\" -l", quoted(d)));
        }
        c
    } else {
        CommandBuilder::new_default_prog()
    };
    cmd.env("TERM", "xterm-256color");
    if let (false, Some(d)) = (root, dir) {
        cmd.cwd(d);
    }
    cmd
}

fn mine(user: i64) -> Vec<Arc<Shell>> {
    SHELLS.lock().unwrap().values().filter(|s| s.user == user).cloned().collect()
}

pub fn list(user: i64) -> Value {
    let mut all = mine(user);
    all.sort_by_key(|s| (s.created, s.number));
    json!({ "terminals": all.iter().map(|s| s.json()).collect::<Vec<_>>() })
}

pub fn open(state: &State, user: i64, from: Option<String>, keep: bool) -> Res<Value> {
    watch_over(state);
    let used = mine(user);
    if used.len() >= MAX_SHELLS {
        return Err(AppError::bad(format!("{MAX_SHELLS} terminals are open; close one first")));
    }
    let number = (1..).find(|n| !used.iter().any(|s| s.number == *n)).unwrap_or(1);
    let root = crate::model::rootmode::load(state).terminal;
    let dir = from.as_deref().map(|d| crate::model::files::folder(state, d)).transpose()?;
    let id = hex::encode(rand::random::<[u8; 12]>());
    let failed = |e: String| AppError::bad(format!("the shell could not be started: {e}"));
    let pair = native_pty_system().openpty(PtySize { rows: 24, cols: 100, pixel_width: 0, pixel_height: 0 }).map_err(|e| failed(e.to_string()))?;
    let mut reader = pair.master.try_clone_reader().map_err(|e| failed(e.to_string()))?;
    let mut writer = pair.master.take_writer().map_err(|e| failed(e.to_string()))?;
    let mut child = pair.slave.spawn_command(command(state.terminal_user.as_deref(), root, dir.as_deref(), &id)).map_err(|e| failed(e.to_string()))?;
    drop(pair.slave);
    let (input, mut typed) = mpsc::channel::<Vec<u8>>(128);
    let shell = Arc::new(Shell {
        id: id.clone(),
        user,
        number,
        root,
        from,
        created: chrono::Utc::now().timestamp(),
        meta: Mutex::new(Meta { name: String::new(), keep, alone: Some(Instant::now()) }),
        out: Default::default(),
        news: watch::Sender::new(()),
        input,
        pid: child.process_id().map_or(0, |p| p as i32).max(2),
        pty: Mutex::new(pair.master),
        readers: Default::default(),
        ended: Default::default(),
    });
    SHELLS.lock().unwrap().insert(id, shell.clone());

    let s = shell.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while let Ok(n @ 1..) = reader.read(&mut buf) {
            s.print(&buf[..n]);
            s.wait_for_readers();
        }
    });
    std::thread::spawn(move || {
        while let Some(bytes) = typed.blocking_recv() {
            if writer.write_all(&bytes).is_err() || writer.flush().is_err() {
                break;
            }
        }
    });
    let s = shell.clone();
    std::thread::spawn(move || {
        let _ = child.wait();
        // Its last words are still on the way.
        std::thread::sleep(Duration::from_millis(200));
        *s.ended.lock().unwrap() = Some(Instant::now());
        s.news.send_replace(());
    });
    Ok(shell.json())
}

fn find(user: i64, id: &str) -> Res<Arc<Shell>> {
    SHELLS.lock().unwrap().get(id).filter(|s| s.user == user).cloned().ok_or_else(|| AppError::new(axum::http::StatusCode::NOT_FOUND, "this terminal has ended"))
}

#[derive(Deserialize)]
pub struct Change {
    name: Option<String>,
    keep: Option<bool>,
}

pub fn change(user: i64, id: &str, c: Change) -> Res<Value> {
    let s = find(user, id)?;
    {
        let mut m = s.meta.lock().unwrap();
        if let Some(n) = c.name {
            m.name = n.chars().filter(|c| !c.is_control()).take(40).collect::<String>().trim().into();
        }
        m.keep = c.keep.unwrap_or(m.keep);
    }
    Ok(s.json())
}

pub async fn close(user: i64, id: &str) -> Res<()> {
    let s = find(user, id)?;
    SHELLS.lock().unwrap().remove(id);
    s.stop().await;
    Ok(())
}

/// Whether a shell has to go: its owner is no administrator any more, root
/// access was turned off, or nobody wants it.
fn over(s: &Shell, admin: bool, root_allowed: bool) -> bool {
    if !admin || s.root && !root_allowed {
        return true;
    }
    if let Some(t) = *s.ended.lock().unwrap() {
        return t.elapsed() > READABLE;
    }
    let m = s.meta.lock().unwrap();
    !m.keep && m.alone.is_some_and(|t| t.elapsed() > GRACE)
}

fn watch_over(state: &State) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let state = state.clone();
    ONCE.call_once(|| {
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let all: Vec<Arc<Shell>> = SHELLS.lock().unwrap().values().cloned().collect();
                if all.is_empty() {
                    continue;
                }
                let root = crate::model::rootmode::load(&state).terminal;
                for s in all {
                    // A database that does not answer now is no reason to end work.
                    let admin = state.db.account(s.user).map_or(true, |a| a.is_some_and(|a| !a.sub && !a.profile.suspended));
                    if over(&s, admin, root) {
                        SHELLS.lock().unwrap().remove(&s.id);
                        s.stop().await;
                    }
                }
            }
        });
    });
}

/// Keeps count of the pages that show a shell, however they leave.
struct Present(Arc<Shell>, Arc<Reader>);
impl Present {
    fn new(s: Arc<Shell>) -> Self {
        let r = Arc::new(Reader::default());
        r.at.store(s.out.lock().unwrap().end, Relaxed);
        s.readers.lock().unwrap().push(r.clone());
        s.meta.lock().unwrap().alone = None;
        Self(s, r)
    }
}
impl Drop for Present {
    fn drop(&mut self) {
        let mut all = self.0.readers.lock().unwrap();
        all.retain(|r| !Arc::ptr_eq(r, &self.1));
        if all.is_empty() {
            self.0.meta.lock().unwrap().alone = Some(Instant::now());
        }
    }
}

pub fn attachable(user: i64, id: &str) -> Res<Arc<Shell>> {
    find(user, id)
}

/// Show a shell on a page. Output goes out as binary messages; text messages
/// are about the connection: "hello" announces that the next binary message
/// repeats what was printed before, "exit" that the shell has ended.
pub async fn ws_terminal(socket: WebSocket, shell: Arc<Shell>, allowed: impl Fn() -> bool) {
    let here = Present::new(shell.clone());
    let mut news = shell.news.subscribe();
    news.mark_changed();
    let (mut tx, mut rx) = socket.split();
    let mut check = tokio::time::interval(CHECK);
    let mut pos: Option<u64> = None;
    let mut redraw = false;
    let text = |v: Value| Message::Text(v.to_string().into());

    loop {
        tokio::select! {
            _ = check.tick() => if !allowed() {
                let _ = tx.send(text(json!({ "type": "signed_out" }))).await;
                break;
            },
            r = news.changed() => {
                if r.is_err() { break; }
                // Read before the output, so that nothing printed last is missed.
                let ended = shell.ended.lock().unwrap().is_some();
                loop {
                    let (data, hello, end) = {
                        let o = shell.out.lock().unwrap();
                        match pos.and_then(|p| o.after(p)) {
                            Some(d) => { pos = pos.map(|p| p + d.len() as u64); (d, false, o.end) }
                            None => {
                                redraw = o.full_screen;
                                pos = Some(o.end);
                                (o.replay(), true, o.end)
                            }
                        }
                    };
                    if hello && tx.send(text(json!({ "type": "hello", "replay": !data.is_empty() }))).await.is_err() { return; }
                    if !data.is_empty() && tx.send(Message::Binary(data.into())).await.is_err() { return; }
                    let at = pos.unwrap_or(end);
                    here.1.at.store(at, Relaxed);
                    if at >= end {
                        here.1.slow.store(false, Relaxed);
                        break;
                    }
                }
                if ended {
                    let _ = tx.send(text(json!({ "type": "exit" }))).await;
                    // Somebody has seen how it ended.
                    SHELLS.lock().unwrap().remove(&shell.id);
                    break;
                }
            }
            msg = rx.next() => {
                // Keys arrive as binary, requests about the connection as text.
                let v = match msg {
                    Some(Ok(Message::Binary(b))) => {
                        if shell.input.send(b.to_vec()).await.is_err() { break; }
                        continue;
                    }
                    Some(Ok(Message::Text(t))) => serde_json::from_str::<Value>(&t).unwrap_or_default(),
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => continue,
                };
                match v["type"].as_str() {
                    Some("resize") => {
                        let (cols, rows) = (v["cols"].as_u64().unwrap_or(100), v["rows"].as_u64().unwrap_or(24));
                        if std::mem::take(&mut redraw) {
                            // Programs draw the screen again only when its size changes.
                            shell.resize(cols, rows + 1);
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                        shell.resize(cols, rows);
                    }
                    Some("ping") => if tx.send(text(json!({ "type": "pong" }))).await.is_err() { break; },
                    _ => {}
                }
            }
        }
    }
}

fn valid_unix_user(u: &str) -> bool {
    !u.is_empty()
        && u.len() <= 32
        && !u.starts_with('-')
        && u.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

#[cfg(test)]
mod tests {
    #[test]
    fn folder_names_are_one_word() {
        for name in ["plain", "it's; $(id) `id` \"x\" $HOME", "-n", "a\nb"] {
            let out = std::process::Command::new("sh").arg("-c").arg(format!("printf %s {}", super::quoted(&format!("/{name}")))).output().unwrap();
            assert_eq!(String::from_utf8(out.stdout).unwrap(), format!("/{name}"));
        }
    }

    #[test]
    fn remembers_the_latest_output() {
        let mut o = super::Output::default();
        o.push(b"one\ntwo");
        assert_eq!((o.replay(), o.after(4), o.after(7)), (b"one\ntwo".to_vec(), Some(b"two".to_vec()), Some(vec![])));
        o.push(b"\x1b[?10");
        o.push(b"49h");
        assert!(o.full_screen);
        o.push(&[b"x".repeat(super::MEMORY), b"\nlast".to_vec()].concat());
        assert_eq!(o.data.len(), super::MEMORY);
        // The start is gone: begin at a whole line, on the screen of the program.
        assert_eq!(o.replay(), b"\x1b[?1049hlast");
        assert_eq!(o.after(3), None);
        o.push(b"\x1b[?1049l");
        assert!(!o.full_screen);
    }
}
