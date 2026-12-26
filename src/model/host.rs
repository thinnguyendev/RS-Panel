//! Host administration: package updates, power, identity, swap, processes and
//! disk clean-up.

use std::time::Duration;

use axum::http::StatusCode;
use serde::Serialize;
use serde_json::{json, Value};

use crate::model::cmd;
use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::jobs::{self, sq, Job};
use crate::model::mail::run_privileged;

const T: Duration = Duration::from_secs(30);
const SWAPFILE: &str = "/swapfile.rspanel";
const AUTO_UPGRADES: &str = "/etc/apt/apt.conf.d/20auto-upgrades";

// ---------------- packages ----------------

#[derive(Debug, Serialize, PartialEq)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub current: String,
    pub security: bool,
}

fn parse_upgradable(text: &str) -> Vec<Package> {
    // "name/suite,suite version arch [upgradable from: old]"
    text.lines()
        .filter_map(|l| {
            let (name, rest) = l.split_once('/')?;
            let mut it = rest.split_whitespace();
            let suites = it.next()?;
            let version = it.next()?;
            let current = l.split_once("upgradable from: ")?.1.trim_end_matches(']');
            Some(Package {
                name: name.into(),
                version: version.into(),
                current: current.into(),
                security: suites.contains("-security"),
            })
        })
        .collect()
}

fn valid_package(p: &str) -> bool {
    p.len() >= 2
        && p.len() <= 128
        && p.starts_with(|c: char| c.is_ascii_alphanumeric())
        && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | ':'))
}

fn mtime(path: &str) -> Option<u64> {
    let t = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
}

pub async fn updates() -> Res<Value> {
    if !std::path::Path::new("/usr/bin/apt-get").exists() {
        return Ok(json!({ "supported": false, "packages": [] }));
    }
    let out = cmd::run("apt", &["list", "--upgradable"], Duration::from_secs(60)).await?;
    let auto = std::fs::read_to_string(AUTO_UPGRADES)
        .map(|s| s.lines().any(|l| l.contains("Unattended-Upgrade") && l.contains("\"1\"")))
        .unwrap_or(false);
    Ok(json!({
        "supported": true,
        "packages": parse_upgradable(&out.stdout),
        "checked": mtime("/var/lib/apt/periodic/update-success-stamp").max(mtime("/var/lib/apt/lists")),
        "reboot_required": std::path::Path::new("/var/run/reboot-required").exists(),
        "auto_security": auto,
        "auto_available": std::path::Path::new("/usr/bin/unattended-upgrade").exists(),
    }))
}

pub const APT: &str = "export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l\napt_get() { apt-get -o DPkg::Lock::Timeout=300 -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold \"$@\"; }\n";

pub async fn refresh_updates(state: &State, user: &str) -> Res<Job> {
    jobs::start(state, "apt", "Check for updates", user, &format!("{APT}apt_get update")).await
}

/// Upgrade everything, or only the named packages. Existing config files are
/// always kept; services are listed but not restarted.
pub async fn upgrade(state: &State, user: &str, packages: &[String]) -> Res<Job> {
    if packages.iter().any(|p| !valid_package(p)) {
        return Err(AppError::bad("invalid package name"));
    }
    let (title, action) = if packages.is_empty() {
        ("Upgrade all packages".to_string(), "apt_get -y upgrade".to_string())
    } else {
        let list: Vec<String> = packages.iter().map(|p| sq(p)).collect();
        (
            format!("Upgrade {} package{}", packages.len(), if packages.len() == 1 { "" } else { "s" }),
            format!("apt_get -y install --only-upgrade -- {}", list.join(" ")),
        )
    };
    jobs::start(state, "apt", &title, user, &format!("{APT}apt_get update && {action}")).await
}

pub async fn set_auto_upgrades(enabled: bool) -> Res<()> {
    let v = if enabled { "1" } else { "0" };
    let content = format!("APT::Periodic::Update-Package-Lists \"1\";\nAPT::Periodic::Unattended-Upgrade \"{v}\";\n");
    run_privileged(&["/bin/sh", "-c", "printf %s \"$1\" > \"$2\"", "sh", &content, AUTO_UPGRADES]).await?;
    Ok(())
}

// ---------------- identity, swap, power ----------------

fn swaps(text: &str) -> Vec<Value> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let kib = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).map(|v| v * 1024);
            Some(json!({ "path": f.first()?, "kind": f.get(1)?, "size": kib(2)?, "used": kib(3)?, "managed": f.first() == Some(&SWAPFILE) }))
        })
        .collect()
}

pub async fn info() -> Res<Value> {
    let ntp = cmd::run("timedatectl", &["show", "-p", "NTPSynchronized", "--value"], T)
        .await
        .map(|o| o.stdout.trim() == "yes")
        .unwrap_or(false);
    Ok(json!({
        "hostname": sysinfo::System::host_name().unwrap_or_default(),
        "timezone": crate::model::prefs::server_timezone(),
        "ntp_synced": ntp,
        "now": chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        "swaps": swaps(&std::fs::read_to_string("/proc/swaps").unwrap_or_default()),
        "swappiness": std::fs::read_to_string("/proc/sys/vm/swappiness").ok().and_then(|s| s.trim().parse::<u32>().ok()),
        "reboot_required": std::path::Path::new("/var/run/reboot-required").exists(),
    }))
}

fn valid_hostname(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

pub async fn set_hostname(name: &str) -> Res<()> {
    if !valid_hostname(name) {
        return Err(AppError::bad("invalid hostname"));
    }
    cmd::run_ok("hostnamectl", &["set-hostname", name], T).await?;
    Ok(())
}

pub async fn set_timezone(tz: &str) -> Res<()> {
    if !crate::model::prefs::valid_timezone(tz) {
        return Err(AppError::bad("unknown time zone"));
    }
    cmd::run_ok("timedatectl", &["set-timezone", tz], T).await?;
    Ok(())
}

/// Create, resize (`size_mb` > 0) or remove (0) the panel's own swap file.
/// Swap set up by other tools is never touched.
pub async fn set_swap(state: &State, user: &str, size_mb: u64) -> Res<Job> {
    if size_mb != 0 && !(256..=65536).contains(&size_mb) {
        return Err(AppError::bad("swap size must be between 256 MB and 64 GB"));
    }
    if size_mb > 0 {
        let free = {
            let mut s = state.sampler.lock().unwrap();
            s.sample().disks.iter().find(|d| d.mount == "/").map(|d| d.available)
        };
        if free.is_some_and(|f| f < (size_mb + 1024) * 1024 * 1024) {
            return Err(AppError::bad("not enough free disk space for a swap file of that size"));
        }
    }
    let remove = format!(
        "set -e\nif grep -q '^{SWAPFILE} ' /proc/swaps; then echo 'Disabling the current swap file'; swapoff {SWAPFILE}; fi\nrm -f {SWAPFILE}\nsed -i '\\#^{SWAPFILE} #d' /etc/fstab\n"
    );
    let (title, script) = if size_mb == 0 {
        ("Remove swap file".to_string(), format!("{remove}echo Done"))
    } else {
        (
            format!("Create {size_mb} MB swap file"),
            format!(
                "{remove}umask 077\necho 'Allocating {size_mb} MB'\nfallocate -l {size_mb}M {SWAPFILE} || dd if=/dev/zero of={SWAPFILE} bs=1M count={size_mb}\nmkswap {SWAPFILE}\nswapon {SWAPFILE}\necho '{SWAPFILE} none swap sw 0 0' >> /etc/fstab\nswapon --show"
            ),
        )
    };
    jobs::start(state, "swap", &title, user, &script).await
}

/// Reboot or shut down after a short delay so the response can be delivered.
pub async fn power(action: &str) -> Res<()> {
    let verb = match action {
        "reboot" => "reboot",
        "shutdown" => "poweroff",
        _ => return Err(AppError::bad("unsupported action")),
    };
    cmd::run_ok("systemd-run", &["--on-active=3", "--collect", "--quiet", "systemctl", verb], T).await?;
    Ok(())
}

// ---------------- processes ----------------

/// Signal a process. `name` is what the operator saw in the list; it must
/// still match, so a recycled PID is never hit by mistake.
pub fn signal(pid: i32, name: &str, sig: &str) -> Res<()> {
    let num = match sig {
        "TERM" => libc::SIGTERM,
        "KILL" => libc::SIGKILL,
        "HUP" => libc::SIGHUP,
        _ => return Err(AppError::bad("unsupported signal")),
    };
    if pid <= 1 || pid == std::process::id() as i32 {
        return Err(AppError::bad("this process cannot be signalled from the panel"));
    }
    let gone = || AppError::new(StatusCode::NOT_FOUND, "process no longer exists");
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).map_err(|_| gone())?;
    if comm.trim_end_matches('\n') != name {
        return Err(gone());
    }
    if std::fs::read(format!("/proc/{pid}/cmdline")).map(|c| c.is_empty()).unwrap_or(true) {
        return Err(AppError::bad("kernel threads cannot be signalled"));
    }
    // SAFETY: plain syscall with a validated positive pid.
    if unsafe { libc::kill(pid, num) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

// ---------------- disk ----------------

pub async fn disk_usage(closed: &[std::path::PathBuf], path: &str) -> Res<Value> {
    if !path.starts_with('/') {
        return Err(AppError::bad("path must be absolute"));
    }
    let real = tokio::fs::canonicalize(path)
        .await
        .map_err(|_| AppError::new(StatusCode::NOT_FOUND, "folder not found"))?;
    if !real.is_dir() {
        return Err(AppError::bad("not a folder"));
    }
    if closed.iter().any(|c| real.starts_with(c)) {
        return Err(AppError::new(StatusCode::FORBIDDEN, "this folder belongs to a private account"));
    }
    let real = real.to_string_lossy().to_string();
    // du exits 1 when a file vanishes mid-scan; the output is still useful.
    let out = cmd::run("du", &["-x", "-a", "-B1", "--max-depth=1", "--", &real], Duration::from_secs(120)).await?;
    let mut total = 0;
    let mut entries: Vec<(u64, String)> = Vec::new();
    for l in out.stdout.lines() {
        let Some((size, p)) = l.split_once('\t') else { continue };
        let size = size.parse::<u64>().unwrap_or(0);
        if p == real {
            total = size;
        } else {
            entries.push((size, p.to_string()));
        }
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0));
    let entries: Vec<Value> = entries
        .into_iter()
        .take(60)
        .map(|(size, p)| {
            let dir = std::fs::symlink_metadata(&p).map(|m| m.is_dir()).unwrap_or(false);
            json!({ "path": p, "name": p.rsplit('/').next().unwrap_or(&p), "size": size, "is_dir": dir })
        })
        .collect();
    Ok(json!({ "path": real, "total": total, "entries": entries }))
}

async fn sum_sh(script: &str) -> u64 {
    cmd::run("sh", &["-c", script], T)
        .await
        .ok()
        .and_then(|o| o.stdout.split_whitespace().next().and_then(|v| v.parse().ok()))
        .unwrap_or(0)
}

const ROTATED: &str = "find /var/log -xdev -type f \\( -name '*.gz' -o -name '*.xz' -o -name '*.[0-9]' -o -name '*.old' \\) -not -path '/var/log/journal/*'";

pub async fn cleanup_summary(state: &State) -> Res<Value> {
    let rotated = format!("{ROTATED} -printf '%s\\n' | awk '{{s+=$1}} END {{printf \"%d\", s}}'");
    let (apt, journal, logs) = tokio::join!(
        sum_sh("du -sB1 /var/cache/apt/archives 2>/dev/null"),
        sum_sh("du -scB1 /var/log/journal /run/log/journal 2>/dev/null | tail -1"),
        sum_sh(&rotated),
    );
    let docker = crate::model::docker::reclaimable(state).await;
    Ok(json!({ "items": [
        { "id": "apt", "label": "Package cache", "detail": "Downloaded .deb files that are already installed", "size": apt },
        { "id": "journal", "label": "System journal", "detail": "Keeps the most recent 200 MB", "size": journal },
        { "id": "logs", "label": "Rotated logs", "detail": "Old compressed and numbered files in /var/log", "size": logs },
        { "id": "docker", "label": "Unused Docker images", "detail": "Images that no container uses, and build cache", "size": docker },
    ]}))
}

pub async fn cleanup(state: &State, user: &str, items: &[String]) -> Res<Job> {
    let mut script = String::from("df -h / | tail -1\n");
    for i in items {
        script.push_str(&match i.as_str() {
            "apt" => "echo '== Package cache'; apt-get clean\n".to_string(),
            "journal" => "echo '== Journal'; journalctl --rotate; journalctl --vacuum-size=200M\n".to_string(),
            "logs" => format!("echo '== Rotated logs'; {ROTATED} -print -delete\n"),
            "docker" => "echo '== Docker'; docker image prune -af; docker builder prune -af\n".to_string(),
            _ => return Err(AppError::bad("unknown clean-up item")),
        });
    }
    if items.is_empty() {
        return Err(AppError::bad("select something to clean up"));
    }
    script.push_str("df -h / | tail -1");
    jobs::start(state, "cleanup", "Free disk space", user, &script).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgradable_parsing() {
        let p = parse_upgradable(
            "Listing...\nopenssl/noble-updates,noble-security 3.0.13-1 arm64 [upgradable from: 3.0.13-0]\nbyobu/noble-updates 6.11 all [upgradable from: 6.10]\n",
        );
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].name.as_str(), p[0].current.as_str(), p[0].security), ("openssl", "3.0.13-0", true));
        assert!(!p[1].security);
    }

    #[test]
    fn input_validation() {
        assert!(valid_package("libstdc++6") && valid_package("libc6:arm64"));
        assert!(!valid_package("-o=x") && !valid_package("a;b"));
        assert!(valid_hostname("web-1.example.com"));
        assert!(!valid_hostname("-x") && !valid_hostname("a..b") && !valid_hostname("a b"));
    }

    #[test]
    fn swap_table() {
        let s = swaps("Filename Type Size Used Priority\n/swapfile file 2097148 10 -2\n");
        assert_eq!(s.len(), 1);
        assert_eq!(s[0]["size"], 2097148u64 * 1024);
        assert_eq!(s[0]["managed"], false);
    }

    #[test]
    fn protected_processes() {
        assert!(signal(1, "systemd", "KILL").is_err());
        assert!(signal(std::process::id() as i32, "x", "TERM").is_err());
        assert!(signal(-1, "x", "TERM").is_err());
    }
}
