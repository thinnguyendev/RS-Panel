//! Keeps sub accounts apart on the system itself, not only in the panel.
//!
//! Every sub account gets a Linux user without a login (`rsp<id>`). It owns the
//! files of its websites, its PHP runs in its own pool as that user, and the
//! file manager works on them from a helper process that has given up root.
//! The pools live in separate PHP-FPM services so that the server's own PHP
//! configuration is never touched.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::model::cmd;
use crate::model::config::State;
use crate::model::db::Account;
use crate::model::err::{AppError, Res};
use crate::model::files::{self, Fs, Op};
use crate::model::hosting::{self, Site};

const T: Duration = Duration::from_secs(60);
const LONG: Duration = Duration::from_secs(900);

pub fn os_user(id: i64) -> String {
    format!("rsp{id}")
}

fn home(state: &State, id: i64) -> PathBuf {
    state.cfg.data_path(&format!("accounts/{id}"))
}

async fn ids(user: &str) -> Option<(u32, u32)> {
    let one = |flag: &'static str| async move { cmd::run("id", &[flag, user], T).await.ok().filter(|o| o.success)?.stdout.trim().parse().ok() };
    Some((one("-u").await?, one("-g").await?))
}

/// systemd drops CAP_SETUID when a unit has both User= and NoNewPrivileges.
fn can_switch_user() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| u64::from_str_radix(s.lines().find_map(|l| l.strip_prefix("CapEff:"))?.trim(), 16).ok())
        .is_none_or(|caps| caps & (1 << 7) != 0)
}

/// The account's Linux user, created on first use.
pub async fn ensure_user(state: &State, id: i64) -> Res<(u32, u32)> {
    let user = os_user(id);
    let found = match ids(&user).await {
        Some(x) => x,
        None => {
            let out = cmd::outside(&["useradd", "--system", "--user-group", "--no-create-home", "--home-dir", "/nonexistent", "--shell", "/usr/sbin/nologin", &user], None, T).await?;
            if !out.success {
                return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("cannot create the Linux user {user}: {}", out.error_text())));
            }
            ids(&user).await.ok_or_else(|| AppError::new(StatusCode::BAD_GATEWAY, format!("the Linux user {user} was not created")))?
        }
    };
    if !can_switch_user() {
        return Err(AppError::bad("the panel's service may not switch users. Install the current deploy/rspanel.service (without \"User=root\") and restart the panel"));
    }
    if found.0 == 0 {
        return Err(AppError::bad("refusing to use root for a sub account"));
    }
    use std::os::unix::fs::PermissionsExt;
    let tmp = home(state, id).join("tmp");
    if !tmp.is_dir() {
        tokio::fs::create_dir_all(&tmp).await?;
        tokio::fs::set_permissions(home(state, id), std::fs::Permissions::from_mode(0o755)).await?;
        tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o700)).await?;
        std::os::unix::fs::chown(&tmp, Some(found.0), Some(found.1))?;
    }
    Ok(found)
}

pub async fn remove_user(state: &State, id: i64) {
    let _ = cmd::outside(&["userdel", &os_user(id)], None, T).await;
    let _ = tokio::fs::remove_dir_all(home(state, id)).await;
}

/// Only sites whose files were handed over are open in the file manager.
fn has_files(s: &Site) -> bool {
    matches!(s.kind.as_str(), "static" | "php")
}

pub fn sites_of(state: &State, id: i64) -> Res<Vec<Site>> {
    let owners = state.db.owners("site")?;
    Ok(hosting::all_sites(state)?.into_iter().filter(|s| owners.get(&s.name).is_some_and(|o| o.0 == id)).collect())
}

pub fn roots(state: &State, id: i64) -> Res<Vec<(String, PathBuf)>> {
    Ok(sites_of(state, id)?.into_iter().filter(has_files).map(|s| (s.name, s.root.into())).collect())
}

/// A site can only change hands when nothing else lives in the same folder.
pub fn check_root(state: &State, site: &Site) -> Res<()> {
    let base = state.cfg.hosting.as_ref().map(|h| PathBuf::from(&h.sites_root)).unwrap_or_default();
    let base = base.canonicalize().unwrap_or(base);
    let root = PathBuf::from(&site.root);
    let root = root.canonicalize().unwrap_or(root);
    if !root.starts_with(&base) || root == base {
        return Err(AppError::bad(format!("{}: its files are outside {}, so they cannot be handed over", site.name, base.display())));
    }
    for other in hosting::all_sites(state)?.into_iter().filter(|s| s.name != site.name && has_files(s) && !s.root.is_empty()) {
        let o = PathBuf::from(&other.root);
        let o = o.canonicalize().unwrap_or(o);
        if o.starts_with(&root) || root.starts_with(&o) {
            return Err(AppError::bad(format!("{} shares its folder with {}", site.name, other.name)));
        }
    }
    Ok(())
}

/// Give the files of a site to an account, or back to the web user.
pub async fn hand_over(state: &State, site: &Site, to: Option<i64>) -> Res<()> {
    if !has_files(site) || !std::path::Path::new(&site.root).is_dir() {
        return Ok(());
    }
    let web = state.cfg.hosting.as_ref().map(|h| h.web_user.clone()).unwrap_or_else(|| "www-data".into());
    let (owner, mode) = match to {
        Some(id) => {
            ensure_user(state, id).await?;
            // Nginx reads through the group; other accounts get nothing.
            (format!("{}:{web}", os_user(id)), "u+rwX,g+rX,g-w,o-rwx")
        }
        None => (format!("{web}:{web}"), "u+rwX,go+rX,go-w"),
    };
    // Neither command follows links inside the tree. Files such as aaPanel's
    // immutable .user.ini may refuse, which is fine as long as the root changed.
    let _ = cmd::run("chown", &["-R", "-h", "-P", "--", &owner, &site.root], LONG).await?;
    let _ = cmd::run("chmod", &["-R", "--", mode, &site.root], LONG).await?;
    let _ = cmd::run("find", &[&site.root, "-type", "d", "-exec", "chmod", if to.is_some() { "g+s" } else { "g-s" }, "{}", "+"], LONG).await?;
    use std::os::unix::fs::MetadataExt;
    let now = std::fs::metadata(&site.root)?.uid();
    let want = ids(owner.split(':').next().unwrap_or("")).await.map(|i| i.0);
    if Some(now) != want {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("could not change the owner of {}", site.root)));
    }
    Ok(())
}

// ---------------- PHP ----------------

pub fn php_socket(code: &str, id: i64) -> String {
    format!("/run/rspanel-php-{code}/{id}.sock")
}

/// PHP code ("84") a site uses, resolving "newest installed".
pub fn php_code(site: &Site) -> Option<String> {
    let all = crate::model::software::php_versions();
    all.iter().find(|v| site.php_version.is_empty() || v.0 == site.php_version).map(|v| v.0.clone())
}

/// Functions that would let PHP leave its pool.
const NO_FUNCS: &str = "exec,passthru,shell_exec,system,proc_open,popen,pcntl_exec,pcntl_fork,pcntl_signal,putenv,dl,imap_open,link,symlink,posix_kill,posix_setuid,posix_setgid,apache_setenv";

fn pool(id: i64, code: &str, web: &str, tmp: &str, roots: &[String]) -> String {
    let user = os_user(id);
    format!(
        "[{user}]\nuser = {user}\ngroup = {user}\nlisten = {}\nlisten.owner = {web}\nlisten.group = {web}\nlisten.mode = 0600\n\
         pm = ondemand\npm.max_children = 10\npm.process_idle_timeout = 20s\npm.max_requests = 500\nrequest_terminate_timeout = 120\n\
         php_admin_value[open_basedir] = {}:{tmp}\nphp_admin_value[disable_functions] = {NO_FUNCS}\nphp_admin_value[ffi.enable] = 0\n\
         php_admin_value[upload_tmp_dir] = {tmp}\nphp_admin_value[session.save_path] = {tmp}\nphp_admin_value[sys_temp_dir] = {tmp}\n\n",
        php_socket(code, id),
        roots.iter().map(|r| format!("{}/", r.trim_end_matches('/'))).collect::<Vec<_>>().join(":"),
    )
}

fn fpm_binary(code: &str) -> Option<String> {
    let label = crate::model::software::php_versions().into_iter().find(|v| v.0 == code)?.1;
    [format!("/www/server/php/{code}/sbin/php-fpm"), format!("/usr/sbin/php-fpm{label}")].into_iter().find(|p| std::path::Path::new(p).exists())
}

/// Write the pools that are needed now and start, reload or stop the services.
pub async fn sync_php(state: &State) -> Res<()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = LOCK.lock().await;
    let web = state.cfg.hosting.as_ref().map(|h| h.web_user.clone()).unwrap_or_default();
    let owners = state.db.owners("site")?;
    let mut want: BTreeMap<String, BTreeMap<i64, Vec<String>>> = BTreeMap::new();
    for s in hosting::all_sites(state)?.into_iter().filter(|s| s.kind == "php") {
        let Some((id, _)) = owners.get(&s.name) else { continue };
        // Listed in open_basedir, where ":" separates entries.
        if s.root.contains(':') || !s.root.starts_with('/') {
            continue;
        }
        if let Some(code) = php_code(&s) {
            want.entry(code).or_default().entry(*id).or_default().push(s.root);
        }
    }
    let dir = state.cfg.data_path("php");
    tokio::fs::create_dir_all(&dir).await?;
    let dir = dir.canonicalize()?;
    let mut codes: Vec<String> = want.keys().cloned().collect();
    codes.extend(std::fs::read_dir(&dir)?.filter_map(|e| Some(e.ok()?.file_name().to_str()?.strip_suffix(".conf")?.to_string())));
    codes.sort();
    codes.dedup();
    let fail = |what: &str, o: cmd::CmdOut| AppError::new(StatusCode::BAD_GATEWAY, format!("{what}: {}", o.error_text()));
    for code in codes {
        let conf = dir.join(format!("{code}.conf"));
        let unit = format!("rspanel-php-{code}.service");
        let unit_path = format!("/etc/systemd/system/{unit}");
        let Some(pools) = want.get(&code) else {
            let _ = cmd::run("systemctl", &["disable", "--now", &unit], T).await;
            let _ = tokio::fs::remove_file(&conf).await;
            cmd::write_system_file(&unit_path, None).await?;
            let _ = cmd::run("systemctl", &["daemon-reload"], T).await;
            continue;
        };
        let Some(bin) = fpm_binary(&code) else {
            return Err(AppError::bad(format!("PHP {code} has no FPM on this server")));
        };
        let mut text = format!("; Written by RS Panel for its sub accounts.\n[global]\nerror_log = syslog\nsyslog.ident = rspanel-php-{code}\ndaemonize = no\n\n");
        for (id, roots) in pools {
            ensure_user(state, *id).await?;
            let tmp = home(state, *id).join("tmp");
            let tmp = tmp.canonicalize().unwrap_or(tmp);
            text += &pool(*id, &code, &web, &tmp.to_string_lossy(), roots);
        }
        let old = tokio::fs::read_to_string(&conf).await.unwrap_or_default();
        let running = cmd::run("systemctl", &["is-active", "--quiet", &unit], T).await.is_ok_and(|o| o.success);
        if old == text && running {
            continue;
        }
        tokio::fs::write(&conf, &text).await?;
        let test = cmd::run(&bin, &["-t", "-y", &conf.to_string_lossy()], T).await?;
        if !test.success {
            let _ = tokio::fs::write(&conf, &old).await;
            return Err(fail("PHP refused the account's settings", test));
        }
        let service = format!(
            "# Written by RS Panel.\n[Unit]\nDescription=PHP {code} for RS Panel sub accounts\nAfter=network.target\n\n[Service]\nType=simple\nExecStart={bin} --nodaemonize --fpm-config {}\nExecReload=/bin/kill -USR2 $MAINPID\nRestart=on-failure\nRuntimeDirectory=rspanel-php-{code}\nPrivateDevices=true\n\n[Install]\nWantedBy=multi-user.target\n",
            conf.display()
        );
        if tokio::fs::read_to_string(&unit_path).await.unwrap_or_default() != service {
            cmd::write_system_file(&unit_path, Some(&service)).await?;
            let _ = cmd::run("systemctl", &["daemon-reload"], T).await;
        }
        let verb: &[&str] = if running { &["reload", &unit] } else { &["enable", "--now", &unit] };
        let out = cmd::run("systemctl", verb, T).await?;
        if !out.success {
            return Err(fail("PHP for sub accounts did not start", out));
        }
    }
    Ok(())
}

// ---------------- helper process ----------------

#[derive(Serialize, Deserialize)]
struct Request<'a> {
    fs: std::borrow::Cow<'a, FsArg>,
    op: Option<Op>,
    path: String,
}
type FsArg = Fs;

fn sh_unavailable(e: std::io::Error) -> AppError {
    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("cannot start the file helper: {e}"))
}

async fn spawn(state: &State, a: &Account, mode: &str, first_line: &[u8]) -> Res<Child> {
    let (uid, gid) = ensure_user(state, a.id).await?;
    let mut child = Command::new("/proc/self/exe")
        .args(["__files", mode, &uid.to_string(), &gid.to_string()])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C.UTF-8")
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(sh_unavailable)?;
    let stdin = child.stdin.as_mut().expect("piped");
    // A helper that stops early explains itself in its reply.
    let _ = stdin.write_all(first_line).await;
    let _ = stdin.write_all(b"\n").await;
    let _ = stdin.flush().await;
    Ok(child)
}

fn reply(raw: &[u8]) -> Res<Value> {
    let v: Value = serde_json::from_slice(raw).map_err(|_| AppError::new(StatusCode::BAD_GATEWAY, "the file helper stopped unexpectedly"))?;
    match v.get("__error").and_then(Value::as_str) {
        Some(m) => Err(AppError::new(StatusCode::from_u16(v["__status"].as_u64().unwrap_or(400) as u16).unwrap_or(StatusCode::BAD_REQUEST), m)),
        None => Ok(v),
    }
}

pub async fn file_op(state: &State, a: &Account, fs: &Fs, op: &Op) -> Res<Value> {
    let line = serde_json::to_vec(&json!({ "fs": fs, "op": op, "path": "" }))?;
    let mut child = spawn(state, a, "op", &line).await?;
    drop(child.stdin.take());
    let out = tokio::time::timeout(LONG, child.wait_with_output())
        .await
        .map_err(|_| AppError::new(StatusCode::GATEWAY_TIMEOUT, "the file operation took too long"))??;
    reply(&out.stdout)
}

/// Stream a file out; the child ends when the reader is dropped.
pub struct Out {
    _child: Child,
    out: ChildStdout,
}
impl tokio::io::AsyncRead for Out {
    fn poll_read(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>, buf: &mut tokio::io::ReadBuf<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.out).poll_read(cx, buf)
    }
}

pub async fn file_out(state: &State, a: &Account, fs: &Fs, path: &str) -> Res<Out> {
    let line = serde_json::to_vec(&json!({ "fs": fs, "op": null, "path": path }))?;
    let mut child = spawn(state, a, "out", &line).await?;
    drop(child.stdin.take());
    let out = child.stdout.take().expect("piped");
    Ok(Out { _child: child, out })
}

pub struct In {
    child: Child,
    stdin: Option<ChildStdin>,
}
impl In {
    pub async fn write(&mut self, b: &[u8]) -> std::io::Result<()> {
        self.stdin.as_mut().expect("open").write_all(b).await
    }
    pub async fn finish(mut self) -> Res<()> {
        if let Some(mut s) = self.stdin.take() {
            let _ = s.shutdown().await;
        }
        reply(&self.child.wait_with_output().await?.stdout).map(|_| ())
    }
}

pub async fn file_in(state: &State, a: &Account, fs: &Fs, path: &str) -> Res<In> {
    let line = serde_json::to_vec(&json!({ "fs": fs, "op": null, "path": path }))?;
    let mut child = spawn(state, a, "in", &line).await?;
    let stdin = child.stdin.take();
    Ok(In { child, stdin })
}

/// Entry point of `rspanel __files <mode> <uid> <gid>`. Gives up root first,
/// then reads the request, so nothing in it is ever handled with privileges.
pub fn helper(args: &[String]) -> ! {
    let num = |i: usize| args.get(i).and_then(|s| s.parse::<u32>().ok()).filter(|n| *n > 0);
    let (Some(uid), Some(gid)) = (num(1), num(2)) else { std::process::exit(2) };
    unsafe {
        if libc::setgroups(0, std::ptr::null()) != 0 || libc::setgid(gid) != 0 || libc::setuid(uid) != 0 || libc::setuid(0) == 0 {
            std::process::exit(3);
        }
        libc::umask(0o027);
    }
    let mode = args[0].clone();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
    let result = rt.block_on(async move {
        let mut input = tokio::io::BufReader::new(tokio::io::stdin());
        let mut line = Vec::new();
        input.read_until(b'\n', &mut line).await?;
        let req: Request = serde_json::from_slice(&line)?;
        match mode.as_str() {
            "op" => files::run(&req.fs, req.op.ok_or_else(|| AppError::bad("no operation"))?).await.map(Some),
            "out" => {
                let mut f = tokio::fs::File::from_std(files::open_read(&files::resolve(&req.fs, &req.path)?.1)?);
                let mut out = tokio::io::stdout();
                tokio::io::copy(&mut f, &mut out).await?;
                out.flush().await?;
                Ok(None)
            }
            "in" => {
                let mut f = tokio::fs::File::from_std(files::open_new(&files::resolve(&req.fs, &req.path)?.1, false)?);
                let mut buf = vec![0u8; 256 * 1024];
                loop {
                    let n = input.read(&mut buf).await?;
                    if n == 0 {
                        break;
                    }
                    f.write_all(&buf[..n]).await?;
                }
                f.flush().await?;
                Ok(Some(json!({ "ok": true })))
            }
            _ => Err(AppError::bad("unknown mode")),
        }
    });
    let failed = result.is_err();
    let v = match result {
        Ok(None) => std::process::exit(0),
        Ok(Some(v)) => v,
        Err(e) => json!({ "__error": e.msg, "__status": if e.status.is_server_error() { 400 } else { e.status.as_u16() } }),
    };
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = serde_json::to_writer(&mut out, &v);
    let _ = out.flush();
    std::process::exit(failed as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pools_are_confined() {
        let p = pool(5, "84", "www", "/d/accounts/5/tmp", &["/w/a.com".into(), "/w/b.com/".into()]);
        assert!(p.contains("user = rsp5\n") && p.contains("open_basedir] = /w/a.com/:/w/b.com/:/d/accounts/5/tmp\n"));
        assert!(p.contains("listen = /run/rspanel-php-84/5.sock\n"));
    }
}
