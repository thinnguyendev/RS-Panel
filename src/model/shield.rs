//! Protection against brute force and floods: Fail2Ban jails of the panel's
//! own, per-visitor limits in Nginx and kernel network settings.
//!
//! Everything lives in files of its own, so jails and settings that somebody
//! else made on this server stay as they are.

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::{cmd, hosting, net, security};

const T: Duration = Duration::from_secs(60);
const SETTINGS: &str = "shield";
const JAILS: &str = "/etc/fail2ban/jail.d/rspanel.local";
const SYSCTL: &str = "/etc/sysctl.d/90-rspanel.conf";

/// Addresses Cloudflare connects from, https://www.cloudflare.com/ips/
/// (read 2026-12-26). Blocking one would cut off many visitors at once.
pub const CLOUDFLARE: &[&str] = &[
    "173.245.48.0/20", "103.21.244.0/22", "103.22.200.0/22", "103.31.4.0/22", "141.101.64.0/18", "108.162.192.0/18", "190.93.240.0/20", "188.114.96.0/20",
    "197.234.240.0/22", "198.41.128.0/17", "162.158.0.0/15", "104.16.0.0/13", "104.24.0.0/14", "172.64.0.0/13", "131.0.72.0/22",
    "2400:cb00::/32", "2606:4700::/32", "2803:f800::/32", "2405:b500::/32", "2405:8100::/32", "2a06:98c0::/29", "2c0f:f248::/32",
];
const LOCAL: &[&str] = &["127.0.0.0/8", "::1", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "100.64.0.0/10", "fd00::/8"];

const KERNEL: &[(&str, &str)] = &[
    ("net.ipv4.tcp_syncookies", "1"),
    ("net.ipv4.tcp_max_syn_backlog", "8192"),
    ("net.ipv4.tcp_synack_retries", "3"),
    ("net.ipv4.icmp_echo_ignore_broadcasts", "1"),
    ("net.ipv4.icmp_ignore_bogus_error_responses", "1"),
    ("net.ipv4.conf.all.accept_redirects", "0"),
    ("net.ipv4.conf.default.accept_redirects", "0"),
    ("net.ipv4.conf.all.send_redirects", "0"),
    ("net.ipv4.conf.all.accept_source_route", "0"),
    ("net.ipv4.conf.default.accept_source_route", "0"),
    ("net.ipv6.conf.all.accept_redirects", "0"),
    ("net.ipv6.conf.default.accept_redirects", "0"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Shield {
    /// Jails that are on.
    pub ssh: bool,
    pub panel: bool,
    pub web: bool,
    pub wordpress: bool,
    /// Whoever keeps hitting the rules of the website protection.
    pub waf: bool,
    pub repeat: bool,
    /// Failures allowed within the window, and how long a ban lasts.
    pub max_failures: u32,
    pub window_minutes: u32,
    pub ban_minutes: u32,
    /// Each further ban of the same address lasts longer.
    pub longer: bool,
    /// Never banned and never limited.
    pub allow: Vec<String>,
    /// Limits per visitor in Nginx; 0 is off.
    pub requests_per_second: u32,
    pub burst: u32,
    pub connections: u32,
    /// Take the visitor's address from Cloudflare's header.
    pub real_ip: bool,
    pub kernel: bool,
}
impl Default for Shield {
    fn default() -> Self {
        Shield { ssh: false, panel: false, web: false, wordpress: false, waf: false, repeat: false, max_failures: 5, window_minutes: 10, ban_minutes: 60, longer: true, allow: vec![], requests_per_second: 0, burst: 60, connections: 0, real_ip: false, kernel: false }
    }
}
impl Shield {
    fn jails(&self) -> bool {
        self.ssh || self.panel || self.web || self.wordpress || self.waf || self.repeat
    }
    fn nginx(&self) -> bool {
        self.requests_per_second > 0 || self.connections > 0 || self.real_ip
    }
    fn check(&mut self) -> Res<()> {
        self.allow = self.allow.iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
        if let Some(bad) = self.allow.iter().find(|a| !net::is_range(a)) {
            return Err(AppError::bad(format!("{bad} is not an address or network")));
        }
        let ok = (1..=100).contains(&self.max_failures) && (1..=10_080).contains(&self.window_minutes) && (1..=525_600).contains(&self.ban_minutes)
            && self.requests_per_second <= 10_000 && (1..=100_000).contains(&self.burst) && self.connections <= 10_000 && self.allow.len() <= 200;
        if ok { Ok(()) } else { Err(AppError::bad("one of the numbers is out of range")) }
    }
}

pub fn load(state: &State) -> Shield {
    state.db.get_setting(SETTINGS).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn limits_file(state: &State) -> Option<std::path::PathBuf> {
    state.cfg.hosting.as_ref().filter(|h| Path::new(&h.nginx_bin).exists()).map(|h| Path::new(&h.vhost_dir).join("0-rspanel-limits.conf"))
}

/// Access logs of websites, as a pattern Fail2Ban understands.
fn web_logs(state: &State) -> Option<String> {
    let h = state.cfg.hosting.as_ref()?;
    let any = std::fs::read_dir(&h.logs_dir).ok()?.flatten().any(|e| e.file_name().to_string_lossy().ends_with(".log"));
    any.then(|| format!("{}/*.log", h.logs_dir.trim_end_matches('/')))
}

/// Somebody else on this server already guards SSH.
fn own_ssh_jail() -> bool {
    std::fs::read_to_string(JAILS).is_ok_and(|t| t.contains("[sshd]"))
}

pub async fn view(state: &State) -> Res<Value> {
    let f = security::fail2ban().await?;
    let names: Vec<&str> = f["jails"].as_array().into_iter().flatten().filter_map(|j| j["name"].as_str()).collect();
    let has = |p: &str| ["/usr/bin", "/usr/sbin", "/usr/local/bin"].iter().any(|d| Path::new(d).join(p).exists());
    Ok(json!({
        "settings": load(state),
        "fail2ban": { "installed": has("fail2ban-client"), "running": f["available"] == true, "error": f["error"] },
        "ssh_elsewhere": names.contains(&"sshd") && !own_ssh_jail(),
        "jails": f["jails"],
        "websites": web_logs(state).is_some(),
        "nginx": limits_file(state).is_some(),
    }))
}

// ---------------- Fail2Ban ----------------

const FILTER_PANEL: &str = "# Written by RS Panel.\n[Definition]\nfailregex = ^\\s*rspanel: failed sign-in from <HOST>\\s*$\ndatepattern = ^%%Y-%%m-%%dT%%H:%%M:%%S%%z\n";
// Only requests the website refused: whoever asks for these and gets nothing
// is looking for a way in.
const FILTER_WEB: &str = "# Written by RS Panel.\n[Definition]\nfailregex = ^<HOST> \\S+ \\S+ \\[[^\\]]*\\] \"(?:GET|POST|HEAD|PUT|CONNECT|PROPFIND) [^\"]*(?:/\\.env|/\\.git/|/\\.aws/|/\\.ssh/|/wp-config\\.php\\.|/phpunit/|eval-stdin\\.php|/etc/passwd|/boaform/|/HNAP1|/cgi-bin/\\.|/actuator/|/_ignition/|\\.\\./)[^\"]*\" 4\\d\\d \n";
// A successful WordPress sign-in answers 302, a failed one 200.
const FILTER_WORDPRESS: &str = "# Written by RS Panel.\n[Definition]\nfailregex = ^<HOST> \\S+ \\S+ \\[[^\\]]*\\] \"POST [^\"]*/wp-login\\.php[^\"]*\" (?:200|401|403|429) \n            ^<HOST> \\S+ \\S+ \\[[^\\]]*\\] \"POST [^\"]*/xmlrpc\\.php[^\"]*\" (?:401|403|405|429) \n";

// Crawlers are only turned away; banning is for attacks.
const FILTER_WAF: &str = "# Written by RS Panel.\n[Definition]\nfailregex = ^\\s*(?:custom|scanner|probe|inject)\\tblock\\t<HOST>\\t\ndatepattern = ^%%Y-%%m-%%dT%%H:%%M:%%S%%z\n";

fn jail_file(state: &State, s: &Shield, ssh_port: &str, auth_log: bool) -> String {
    let ignore: Vec<&str> = LOCAL.iter().chain(CLOUDFLARE).copied().chain(s.allow.iter().map(String::as_str)).collect();
    let mut out = String::from("# Written by RS Panel (Firewall, Attack protection). Changes here are overwritten.\n");
    let mut jail = |name: &str, body: &str, factor: u32| {
        out += &format!(
            "\n[{name}]\nenabled = true\n{body}maxretry = {}\nfindtime = {}m\nbantime = {}m\nbantime.increment = {}\nbantime.maxtime = 5w\nbanaction = %(banaction_allports)s\nignoreip = {}\n",
            s.max_failures * factor, s.window_minutes, s.ban_minutes, s.longer, ignore.join(" ")
        );
    };
    if s.ssh {
        jail("sshd", &format!("port = {ssh_port}\n{}", if auth_log { "" } else { "backend = systemd\n" }), 1);
    }
    if s.panel {
        jail("rspanel-panel", &format!("filter = rspanel-panel\nbackend = auto\nlogpath = {}\n", state.cfg.data_path("signin.log").display()), 1);
    }
    if s.waf {
        jail("rspanel-waf", &format!("filter = rspanel-waf\nbackend = auto\nlogpath = {}\n", state.cfg.data_path("waf.log").display()), 1);
    }
    if let Some(logs) = web_logs(state) {
        if s.web {
            jail("rspanel-web", &format!("filter = rspanel-web\nbackend = auto\nlogpath = {logs}\n"), 1);
        }
        if s.wordpress {
            jail("rspanel-wordpress", &format!("filter = rspanel-wordpress\nbackend = auto\nlogpath = {logs}\n"), 2);
        }
    }
    if s.repeat {
        out += &format!("\n[rspanel-repeat]\nenabled = true\nfilter = recidive[_jailname=rspanel-repeat]\nbackend = auto\nlogpath = /var/log/fail2ban.log\nmaxretry = 3\nfindtime = 1d\nbantime = 1w\nbanaction = %(banaction_allports)s\nignoreip = {}\n", ignore.join(" "));
    }
    out
}

async fn apply_jails(state: &State, s: &Shield) -> Res<()> {
    let old = std::fs::read_to_string(JAILS).ok();
    if !s.jails() && old.is_none() {
        return Ok(());
    }
    if s.jails() {
        // Fail2Ban refuses a jail whose log does not exist yet.
        for log in ["signin.log", "waf.log"].map(|l| state.cfg.data_path(l)) {
            if !log.exists() {
                use std::os::unix::fs::OpenOptionsExt;
                std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(&log)?;
            }
        }
        for (n, text) in [("panel", FILTER_PANEL), ("web", FILTER_WEB), ("wordpress", FILTER_WORDPRESS), ("waf", FILTER_WAF)] {
            let path = format!("/etc/fail2ban/filter.d/rspanel-{n}.conf");
            if std::fs::read_to_string(&path).ok().as_deref() != Some(text) {
                cmd::write_system_file(&path, Some(text)).await?;
            }
        }
        let port = security::ssh_ports().await.join(",");
        cmd::write_system_file(JAILS, Some(&jail_file(state, s, &port, Path::new("/var/log/auth.log").exists()))).await?;
    } else {
        cmd::write_system_file(JAILS, None).await?;
    }
    let result = async {
        // Reads every file the way the service would.
        let t = cmd::run("fail2ban-client", &["-t"], T).await?;
        if !t.success {
            return Err(AppError::bad(format!("Fail2Ban does not accept these settings: {}", t.error_text())));
        }
        if security::fail2ban().await?["available"] == true {
            cmd::run_ok("fail2ban-client", &["reload"], T).await?;
        } else {
            cmd::run_ok("systemctl", &["enable", "fail2ban"], T).await?;
            cmd::run_ok("systemctl", &["restart", "fail2ban"], T).await?;
        }
        // The service may still give up a moment later, for example on a missing log.
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let f = security::fail2ban().await?;
            let up = |n: &str| f["jails"].as_array().is_some_and(|j| j.iter().any(|j| j["name"] == n));
            if f["available"] == true && (!s.panel || up("rspanel-panel")) && (!s.ssh || up("sshd")) {
                return Ok(());
            }
        }
        Err(AppError::bad("Fail2Ban did not start with these settings; look at its log under Logs"))
    }
    .await;
    if result.is_err() {
        let _ = cmd::write_system_file(JAILS, old.as_deref()).await;
        let _ = cmd::run("fail2ban-client", &["reload"], T).await;
    }
    result
}

// ---------------- Nginx ----------------

fn limits(s: &Shield) -> String {
    let mut known: Vec<&str> = LOCAL.iter().copied().chain(s.allow.iter().map(String::as_str)).collect();
    // With the real address there is no reason to spare Cloudflare as a whole.
    if !s.real_ip {
        known.extend(CLOUDFLARE);
    }
    let mut out = String::from("# Written by RS Panel (Firewall, Attack protection). Changes here are overwritten.\n");
    if s.real_ip {
        for n in CLOUDFLARE {
            out += &format!("set_real_ip_from {n};\n");
        }
        out += "real_ip_header CF-Connecting-IP;\n";
    }
    if s.requests_per_second > 0 || s.connections > 0 {
        out += "# Visitors in this list are not limited.\ngeo $rspanel_known {\n    default 0;\n";
        known.sort();
        known.dedup();
        for n in known {
            out += &format!("    {n} 1;\n");
        }
        out += "}\nmap $rspanel_known $rspanel_visitor {\n    0 $binary_remote_addr;\n    1 \"\";\n}\n";
    }
    if s.requests_per_second > 0 {
        out += &format!("limit_req_zone $rspanel_visitor zone=rspanel_req:10m rate={}r/s;\nlimit_req zone=rspanel_req burst={} nodelay;\nlimit_req_status 429;\n", s.requests_per_second, s.burst);
    }
    if s.connections > 0 {
        out += &format!("limit_conn_zone $rspanel_visitor zone=rspanel_conn:10m;\nlimit_conn rspanel_conn {};\nlimit_conn_status 429;\n", s.connections);
    }
    out
}

async fn apply_nginx(state: &State, s: &Shield) -> Res<()> {
    let Some(file) = limits_file(state) else {
        return if s.nginx() { Err(AppError::bad("Nginx is not set up on this server")) } else { Ok(()) };
    };
    if s.nginx() {
        hosting::write_content_checked(state, &file, &limits(s)).await?;
    } else if file.exists() {
        tokio::fs::remove_file(&file).await?;
    } else {
        return Ok(());
    }
    hosting::nginx_reload(state).await
}

// ---------------- kernel ----------------

async fn apply_kernel(state: &State, on: bool) -> Res<()> {
    const BEFORE: &str = "shield.sysctl";
    let sysctl = |path: &str| std::fs::read_to_string(format!("/proc/sys/{}", path.replace('.', "/"))).ok().map(|v| v.trim().to_string());
    let set = async |text: String| cmd::outside(&["/bin/sh", "-c", "sysctl -q -e -p -"], Some(&text), T).await;
    if on {
        // Keep what was there, to be able to go back without a restart.
        let old: Vec<(String, String)> = KERNEL.iter().filter_map(|(k, _)| Some((k.to_string(), sysctl(k)?))).collect();
        state.db.set_setting(BEFORE, &serde_json::to_string(&old)?)?;
        let text: String = std::iter::once("# Written by RS Panel (Firewall, Attack protection).\n".to_string()).chain(KERNEL.iter().filter(|(k, _)| sysctl(k).is_some()).map(|(k, v)| format!("{k} = {v}\n"))).collect();
        cmd::write_system_file(SYSCTL, Some(&text)).await?;
        let r = set(text).await?;
        return if r.success { Ok(()) } else { Err(AppError::bad(format!("the kernel refused a setting: {}", r.error_text()))) };
    }
    cmd::write_system_file(SYSCTL, None).await?;
    let old: Vec<(String, String)> = state.db.get_setting(BEFORE)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    set(old.iter().map(|(k, v)| format!("{k} = {v}\n")).collect()).await?;
    Ok(())
}

/// Each part is applied and remembered on its own, so a refusal by one does
/// not lose the others.
pub async fn save(state: &State, mut new: Shield) -> Res<()> {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _g = ONE.lock().await;
    new.check()?;
    let old = load(state);
    let store = |s: &Shield| state.db.set_setting(SETTINGS, &serde_json::to_string(s)?);
    let mut now = old.clone();
    let jails_changed = (new.ssh, new.panel, new.web, new.wordpress, new.waf, new.repeat, new.max_failures, new.window_minutes, new.ban_minutes, new.longer, &new.allow)
        != (old.ssh, old.panel, old.web, old.wordpress, old.waf, old.repeat, old.max_failures, old.window_minutes, old.ban_minutes, old.longer, &old.allow);
    if jails_changed {
        if new.ssh && !old.ssh && security::fail2ban().await?["jails"].as_array().is_some_and(|j| j.iter().any(|j| j["name"] == "sshd")) {
            // Taking over the distribution's own jail is fine, a hand-made one is not ours.
            let custom = std::fs::read_dir("/etc/fail2ban/jail.d").into_iter().flatten().flatten().map(|e| e.path())
                .chain(["/etc/fail2ban/jail.local".into()])
                .filter(|p| p != Path::new(JAILS) && p.file_name().is_some_and(|n| n != "defaults-debian.conf" && n != "rspanel-systemd.local"))
                .any(|p| std::fs::read_to_string(p).is_ok_and(|t| t.lines().any(|l| l.trim() == "[sshd]")));
            if custom {
                return Err(AppError::bad("SSH is already guarded by a jail that was set up by hand; change that one under Software, Fail2Ban"));
            }
        }
        apply_jails(state, &new).await?;
        now = Shield { requests_per_second: old.requests_per_second, burst: old.burst, connections: old.connections, real_ip: old.real_ip, kernel: old.kernel, ..new.clone() };
        store(&now)?;
    }
    if (new.requests_per_second, new.burst, new.connections, new.real_ip) != (old.requests_per_second, old.burst, old.connections, old.real_ip) || (new.nginx() && new.allow != old.allow) {
        apply_nginx(state, &new).await?;
        now = Shield { kernel: old.kernel, ..new.clone() };
        store(&now)?;
    }
    if new.allow != old.allow {
        crate::model::waf::refresh(state).await?;
    }
    if new.kernel != now.kernel {
        apply_kernel(state, new.kernel).await?;
        store(&new)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_cannot_leave_its_line() {
        let with = |a: &str| Shield { allow: vec![a.into()], ..Default::default() }.check();
        assert!(with("203.0.113.7").is_ok() && with(" 203.0.113.0/24 ").is_ok() && with("2001:db8::/32").is_ok());
        for bad in ["1.2.3.4\n[x]", "0 1; } server {", "example.com", "1.2.3.4/40"] {
            assert!(with(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn nginx_limits() {
        let s = Shield { requests_per_second: 20, connections: 50, allow: vec!["10.0.0.0/8".into(), "203.0.113.7".into()], ..Default::default() };
        let t = limits(&s);
        assert!(t.contains("rate=20r/s;") && t.contains("limit_conn rspanel_conn 50;") && t.contains("    104.16.0.0/13 1;") && t.contains("    203.0.113.7 1;"));
        // Nginx refuses a network that is listed twice.
        assert_eq!(t.matches("    10.0.0.0/8 1;").count(), 1);
        let t = limits(&Shield { real_ip: true, ..s });
        assert!(t.contains("real_ip_header CF-Connecting-IP;") && !t.contains("    104.16.0.0/13 1;"));
    }
}
