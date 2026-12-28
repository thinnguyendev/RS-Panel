//! What the panel itself needs on a server, and care of logs: they are
//! rotated, compressed and deleted before they fill the disk.

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::cmd;
use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::{software, tools};

const KEY: &str = "log_care";
const ROTATE: &str = "/etc/logrotate.d/rspanel";
const JOURNAL: &str = "/etc/systemd/journald.conf.d/rspanel.conf";

// ---------------- core programs ----------------

pub struct Core {
    pub name: &'static str,
    pub why: &'static str,
    pub ok: bool,
    package: &'static str,
}

fn found(bin: &str) -> bool {
    ["/usr/bin", "/usr/sbin", "/bin", "/sbin", "/usr/local/bin"].iter().any(|d| Path::new(d).join(bin).exists())
}

pub fn core(state: &State) -> Vec<Core> {
    let p = |name, why, bin: &str, package| Core { name, why, ok: found(bin), package };
    let mut v = vec![
        p("cron", "Scheduled tasks and certificate renewal", "crontab", "cron"),
        p("logrotate", "Keeps logs from filling the disk", "logrotate", "logrotate"),
        p("OpenSSL", "Certificates", "openssl", "openssl"),
        p("curl", "Downloads", "curl", "curl"),
        p("GnuPG", "Checks the packages of other vendors", "gpg", "gnupg"),
        p("tar", "Backups and archives", "tar", "tar"),
        p("gzip", "Backups and archives", "gzip", "gzip"),
        p("zip", "Archives in the file manager", "zip", "zip"),
        p("unzip", "Archives in the file manager", "unzip", "unzip"),
        p("Git", "Deploying from a repository", "git", "git"),
        p("iproute2", "Network and ports", "ss", "iproute2"),
        p("dig", "DNS lookups", "dig", "dnsutils"),
    ];
    v.push(Core { name: "CA certificates", why: "Secure connections to other servers", ok: Path::new("/etc/ssl/certs/ca-certificates.crt").exists(), package: "ca-certificates" });
    // Certificates of websites need a web server first.
    if state.cfg.hosting.is_some() {
        v.push(Core { name: "acme.sh", why: "Let's Encrypt certificates", ok: Path::new(tools::acme_bin(state)).exists(), package: "" });
    }
    v
}

/// Installs what is missing, and nothing else.
pub fn core_script(state: &State) -> String {
    let missing = core(state).into_iter().filter(|c| !c.ok).collect::<Vec<_>>();
    let packages: Vec<&str> = missing.iter().map(|c| c.package).filter(|p| !p.is_empty()).collect();
    let mut s = String::new();
    if !packages.is_empty() {
        s += &format!("apt_get update\napt_get install -y {}\n", packages.join(" "));
    }
    s += "systemctl enable --now cron >/dev/null 2>&1 || true\nsystemctl enable --now logrotate.timer >/dev/null 2>&1 || true\n";
    if missing.iter().any(|c| c.package.is_empty()) {
        s += software::install_acme(state);
    }
    if state.cfg.hosting.is_some() {
        let b = crate::model::jobs::sq(tools::acme_bin(state));
        // Without cron at the time of its installation acme.sh has no renewal task.
        s += &format!("if [ -x {b} ] && ! crontab -l 2>/dev/null | grep -q acme.sh; then {b} --install-cronjob --home \"$(dirname {b})\" || true; fi\n");
    }
    software::wrap(&s)
}

// ---------------- logs ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Care {
    pub on: bool,
    /// Rotated files of websites to keep.
    pub keep: u32,
    /// Rotate earlier when a log is larger.
    pub max_mb: u32,
    pub journal_mb: u32,
    /// Empty the package cache and drop old rotated system logs once a week.
    pub weekly: bool,
}
impl Default for Care {
    fn default() -> Self {
        Care { on: false, keep: 14, max_mb: 200, journal_mb: 500, weekly: true }
    }
}
pub fn load(state: &State) -> Care {
    state.db.get_setting(KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
/// On a new server care of logs is on from the start.
pub fn first_run(state: &State) -> Res<bool> {
    if state.db.get_setting(KEY)?.is_some() {
        return Ok(false);
    }
    state.db.set_setting(KEY, &serde_json::to_string(&Care { on: true, ..Default::default() })?)?;
    Ok(true)
}

/// Another file that already rotates logs in this folder. Two of them for one
/// log make logrotate skip it.
fn other_rule(dir: &str) -> Option<String> {
    std::fs::read_dir("/etc/logrotate.d").into_iter().flatten().flatten().find(|e| {
        e.path() != Path::new(ROTATE) && std::fs::read_to_string(e.path()).is_ok_and(|t| t.lines().any(|l| { let l = l.trim(); !l.starts_with('#') && l.split_whitespace().any(|w| w.trim_matches('"').strip_prefix(dir).is_some_and(|r| r.starts_with('/'))) }))
    }).map(|e| e.path().display().to_string())
}

fn rotate_rule(dir: &str, c: &Care, nginx: &str, conf: &str) -> String {
    format!(
        "# Written by RS Panel (Logs, Care). Changes here are overwritten.\n{dir}/*.log {{\n    daily\n    maxsize {}M\n    rotate {}\n    missingok\n    notifempty\n    compress\n    delaycompress\n    create\n    sharedscripts\n    postrotate\n        {nginx} -s reopen -c {conf} >/dev/null 2>&1 || true\n    endscript\n}}\n",
        c.max_mb, c.keep
    )
}

fn logs_dir(state: &State) -> Option<&str> {
    state.cfg.hosting.as_ref().filter(|h| Path::new(&h.nginx_bin).exists()).map(|h| h.logs_dir.trim_end_matches('/'))
}

pub async fn apply(state: &State) -> Res<()> {
    let c = load(state);
    let web = logs_dir(state).filter(|d| c.on && other_rule(d).is_none() && Path::new(d).is_dir());
    let h = state.cfg.hosting.as_ref();
    let rule = web.and_then(|d| h.map(|h| rotate_rule(d, &c, &h.nginx_bin, &h.nginx_conf)));
    if let Some(r) = &rule {
        let test = state.cfg.data_path("logrotate-test.conf");
        std::fs::write(&test, r)?;
        let out = cmd::run("logrotate", &["-d", &test.to_string_lossy()], cmd::T).await;
        let _ = std::fs::remove_file(&test);
        let out = out?;
        if !out.success {
            return Err(AppError::bad(format!("logrotate does not accept this: {}", out.error_text())));
        }
    }
    put(ROTATE, rule.as_deref()).await?;
    let journal = c.on.then(|| format!("# Written by RS Panel (Logs, Care). Changes here are overwritten.\n[Journal]\nSystemMaxUse={}M\n", c.journal_mb));
    if put(JOURNAL, journal.as_deref()).await? {
        cmd::outside(&["systemctl", "restart", "systemd-journald"], None, cmd::T).await?;
    }
    Ok(())
}
async fn put(path: &str, text: Option<&str>) -> Res<bool> {
    if std::fs::read_to_string(path).ok().as_deref() == text {
        return Ok(false);
    }
    cmd::write_system_file(path, text).await.map(|_| true)
}

pub async fn save(state: &State, c: &Care) -> Res<()> {
    if !(1..=365).contains(&c.keep) || !(1..=10_000).contains(&c.max_mb) || !(50..=20_000).contains(&c.journal_mb) {
        return Err(AppError::bad("keep 1 to 365 files, up to 10,000 MB each, and 50 to 20,000 MB of journal"));
    }
    let old = state.db.get_setting(KEY)?;
    state.db.set_setting(KEY, &serde_json::to_string(c)?)?;
    let r = apply(state).await;
    if r.is_err() {
        state.db.set_setting(KEY, &old.unwrap_or_default())?;
    }
    r
}

fn sizes(dir: &Path) -> (u64, u64) {
    let (mut all, mut old) = (0, 0);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else { continue };
        if m.is_file() {
            all += m.len();
            if !e.file_name().to_string_lossy().ends_with("log") { old += m.len(); }
        }
    }
    (all, old)
}

pub fn status(state: &State) -> Value {
    let web = logs_dir(state);
    let (all, old) = web.map_or((0, 0), |d| sizes(Path::new(d)));
    json!({
        "care": load(state),
        "websites": web.map(|d| json!({ "dir": d, "size": all, "rotated": old, "other": other_rule(d) })),
        "last_clean": state.db.get_setting("log_clean_last").ok().flatten().and_then(|s| s.parse::<i64>().ok()),
        "core": core(state).iter().map(|c| json!({ "name": c.name, "why": c.why, "ok": c.ok })).collect::<Vec<_>>(),
    })
}

/// Rotate now what is due.
pub async fn rotate(state: &State, force: bool) -> Res<String> {
    if !load(state).on || !Path::new(ROTATE).exists() {
        return Err(AppError::bad("care of website logs is not on"));
    }
    let args: &[&str] = if force { &["-v", "-f", ROTATE] } else { &["-v", ROTATE] };
    let out = cmd::run("logrotate", args, Duration::from_secs(600)).await?;
    if out.success { Ok(format!("{}{}", out.stdout, out.stderr)) } else { Err(AppError::bad(out.error_text())) }
}

pub async fn run(state: State) {
    // A web server that was installed since then has logs of its own.
    if load(&state).on {
        if let Err(e) = apply(&state).await {
            eprintln!("logs: {}", e.msg);
        }
    }
    loop {
        tokio::time::sleep(Duration::from_secs(1800)).await;
        let c = load(&state);
        if !c.on {
            continue;
        }
        // logrotate itself looks once a day; a busy website can fill a disk sooner.
        let big = logs_dir(&state).is_some_and(|d| std::fs::read_dir(d).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x == "log") && e.metadata().is_ok_and(|m| m.len() > c.max_mb as u64 * 1_048_576)));
        if big && Path::new(ROTATE).exists() {
            if let Err(e) = rotate(&state, false).await {
                eprintln!("logs: {}", e.msg);
            }
        }
        let now = chrono::Utc::now().timestamp();
        let last = state.db.get_setting("log_clean_last").ok().flatten().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
        if c.weekly && now - last > 7 * 86_400 {
            let _ = state.db.set_setting("log_clean_last", &now.to_string());
            let _ = cmd::run("apt-get", &["clean"], Duration::from_secs(120)).await;
            // Only files that a rotation left behind, and only old ones.
            let _ = cmd::run("find", &["/var/log", "-xdev", "-type", "f", "(", "-name", "*.gz", "-o", "-name", "*.xz", "-o", "-name", "*.[0-9]", ")", "-not", "-path", "/var/log/journal/*", "-mtime", "+60", "-delete"], Duration::from_secs(120)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_is_one_logrotate_accepts() {
        let r = rotate_rule("/var/log/nginx", &Care { keep: 7, max_mb: 50, ..Default::default() }, "/usr/sbin/nginx", "/etc/nginx/nginx.conf");
        assert!(r.contains("/var/log/nginx/*.log {") && r.contains("maxsize 50M") && r.contains("rotate 7\n") && r.contains("reopen -c /etc/nginx/nginx.conf"));
    }
}
