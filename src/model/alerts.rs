//! Alerting: periodic checks of the host and panel conditions, deduplicated
//! into the `alerts` table, with optional notification through an HTTP webhook
//! and/or email (via the local MTA). Configuration lives in the `settings`
//! table under the `alerts` key so it survives restarts without a config file
//! edit.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::Res;

const SETTINGS_KEY: &str = "alerts";
#[allow(dead_code)]
const MAX_SSH_SAMPLE: usize = 200;
const CHECK_EVERY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertSettings {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_disk")]
    pub disk_percent: f64,
    #[serde(default = "default_mem")]
    pub memory_percent: f64,
    #[serde(default = "default_load")]
    pub load_per_core: f64,
    #[serde(default = "default_cert")]
    pub cert_days: i64,
    #[serde(default = "default_failures")]
    pub ssh_failures_10m: usize,
    #[serde(default)]
    pub webhook_url: String,
    #[serde(default)]
    pub email: String,
    #[serde(default = "default_interval")]
    pub interval_secs: u64,
    #[serde(default)]
    pub notify_on_resolve: bool,
}

fn default_enabled() -> bool { true }
fn default_disk() -> f64 { 90.0 }
fn default_mem() -> f64 { 92.0 }
fn default_load() -> f64 { 4.0 }
fn default_cert() -> i64 { 7 }
fn default_failures() -> usize { 30 }
fn default_interval() -> u64 { 60 }

impl Default for AlertSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            disk_percent: default_disk(),
            memory_percent: default_mem(),
            load_per_core: default_load(),
            cert_days: default_cert(),
            ssh_failures_10m: default_failures(),
            webhook_url: String::new(),
            email: String::new(),
            interval_secs: default_interval(),
            notify_on_resolve: false,
        }
    }
}

impl AlertSettings {
    /// Clamp values so a malformed request cannot disable the safety rails or
    /// make the panel hammer a webhook.
    pub fn sanitized(mut self) -> Self {
        self.disk_percent = self.disk_percent.clamp(50.0, 99.9);
        self.memory_percent = self.memory_percent.clamp(50.0, 99.9);
        self.load_per_core = self.load_per_core.clamp(0.5, 64.0);
        self.cert_days = self.cert_days.clamp(1, 90);
        self.ssh_failures_10m = self.ssh_failures_10m.clamp(5, 10_000);
        self.interval_secs = self.interval_secs.clamp(30, 3600);
        self.webhook_url = self.webhook_url.trim().to_string();
        self.email = self.email.trim().to_string();
        self
    }
}

pub fn load_settings(state: &State) -> AlertSettings {
    state
        .db
        .get_setting(SETTINGS_KEY)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<AlertSettings>(&s).ok())
        .unwrap_or_default()
        .sanitized()
}

pub fn save_settings(state: &State, settings: &AlertSettings) -> Res<AlertSettings> {
    let clean = settings.clone().sanitized();
    let text = serde_json::to_string(&clean).unwrap_or_else(|_| "{}".into());
    state.db.set_setting(SETTINGS_KEY, &text)?;
    Ok(clean)
}

/// A single check result before it is written to the table.
struct Finding {
    key: String,
    severity: &'static str,
    title: String,
    detail: String,
}

/// Collect the current problems from live data. Every key is stable so the
/// same problem never opens a second alert and resolves when it clears.
async fn evaluate(state: &State, cfg: &AlertSettings) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();

    // --- resources ---
    let info = {
        let mut s = state.sampler.lock().unwrap();
        s.sample()
    };
    let mem_pct = if info.total_mem > 0 {
        info.used_mem as f64 / info.total_mem as f64 * 100.0
    } else {
        0.0
    };
    if mem_pct >= cfg.memory_percent {
        out.push(Finding {
            key: "mem".into(),
            severity: "critical",
            title: "Memory high".into(),
            detail: format!("{:.1}% of {} used", mem_pct, crate::model::services::human_bytes(info.total_mem)),
        });
    }
    let cores = info.cpus.max(1) as f64;
    if info.load1 / cores >= cfg.load_per_core {
        out.push(Finding {
            key: "load".into(),
            severity: "warning",
            title: "Load high".into(),
            detail: format!("load1 {:.2} across {} cores", info.load1, info.cpus),
        });
    }
    for d in &info.disks {
        if d.percent >= cfg.disk_percent {
            out.push(Finding {
                key: format!("disk:{}", d.mount),
                severity: "critical",
                title: "Disk almost full".into(),
                detail: format!("{} at {:.1}%", d.mount, d.percent),
            });
        }
    }

    // --- services ---
    if let Ok(services) = crate::model::services::list(state).await {
        for s in services {
            if !s.active {
                out.push(Finding {
                    key: format!("service:{}", s.name),
                    severity: "critical",
                    title: "Service stopped".into(),
                    detail: format!("{} ({}) is not running", s.label, s.name),
                });
            }
        }
    }

    // --- certificates ---
    if let Some(h) = state.cfg.hosting.as_ref() {
        let dir = std::path::Path::new(&h.cert_dir);
        if let Ok(mut rd) = tokio::fs::read_dir(dir).await {
            while let Ok(Some(ent)) = rd.next_entry().await {
                let site = ent.file_name().to_string_lossy().to_string();
                let cert = ent.path().join("fullchain.pem");
                if let (Some(cert_info), _) = crate::model::hosting::cert_details(&cert) {
                    let days = cert_info["days_left"].as_i64().unwrap_or(9999);
                    if days <= cfg.cert_days {
                        out.push(Finding {
                            key: format!("cert:{site}"),
                            severity: if days <= 0 { "critical" } else { "warning" },
                            title: if days <= 0 { "Certificate expired".into() } else { "Certificate expiring".into() },
                            detail: format!("{site}: {days} days left"),
                        });
                    }
                }
            }
        }
    }

    // --- SSH brute-force spike ---
    if cfg.ssh_failures_10m > 0 {
        if let Ok(attempts) = crate::model::security::ssh_attempts(200).await {
            let now = chrono::Utc::now().timestamp();
            let recent = attempts["failed"]
                .as_array()
                .map(|rows| {
                    rows.iter()
                        .filter(|r| {
                            chrono::NaiveDateTime::parse_from_str(
                                r["ts"].as_str().unwrap_or(""),
                                "%Y-%m-%d %H:%M:%S",
                            )
                            .ok()
                            .and_then(|t| t.and_utc().timestamp().checked_sub(now))
                            .map(|d| d >= -600)
                            .unwrap_or(false)
                        })
                        .count()
                })
                .unwrap_or(0);
            if recent >= cfg.ssh_failures_10m {
                out.push(Finding {
                    key: "ssh-bruteforce".into(),
                    severity: "warning",
                    title: "SSH brute-force activity".into(),
                    detail: format!("{recent} failed SSH logins in the last 10 minutes"),
                });
            }
        }
    }

    // --- scheduled backups ---
    for p in crate::model::schedule::load(state) {
        // Alerts go to administrators, who must not learn about private accounts.
        if p.owner != 0 && !state.db.account(p.owner).ok().flatten().is_some_and(|a| !a.private) {
            continue;
        }
        if p.enabled && p.last_status == "failed" {
            let what = if p.target.is_empty() { p.kind.clone() } else { p.target.clone() };
            out.push(Finding {
                key: format!("backup:{}", p.id),
                severity: "critical",
                title: format!("Backup of {what} failed"),
                detail: p.last_message.clone(),
            });
        }
    }

    // --- firewall off (security regression) ---
    if let (true, false) = crate::model::firewall::active().await {
        out.push(Finding {
            key: "firewall".into(),
            severity: "critical",
            title: "Firewall disabled".into(),
            detail: "UFW is installed but not active".into(),
        });
    }

    // --- sign-in attack on the panel ---
    if state.sessions.guard.under_attack() {
        out.push(Finding {
            key: "panel-bruteforce".into(),
            severity: "warning",
            title: "Many failed sign-ins to the panel".into(),
            detail: "At least 40 failures within 10 minutes. A captcha is asked for until it is quiet again.".into(),
        });
    }

    // --- websites with unusual traffic ---
    out.extend(crate::model::waf::traffic::alerts(state).into_iter().map(|(key, title, detail)| Finding { key, severity: "warning", title, detail }));

    // --- known vulnerabilities ---
    out.extend(crate::model::cve::alerts(state).into_iter().map(|(key, severity, title, detail)| Finding { key, severity, title, detail }));

    out
}

/// Run one evaluation pass: open new alerts, resolve cleared ones, and notify
/// about newly opened alerts (never about repeats).
pub async fn run_once(state: &State) -> Res<Value> {
    let cfg = load_settings(state);
    if !cfg.enabled {
        return Ok(json!({ "enabled": false }));
    }
    let findings = evaluate(state, &cfg).await;
    let active_keys: Vec<String> = findings.iter().map(|f| f.key.clone()).collect();

    // Resolve alerts whose condition cleared.
    for row in state.db.alerts_active(0, 500)? {
        let key = row["key"].as_str().unwrap_or("").to_string();
        if !active_keys.contains(&key) {
            state.db.resolve_alert(&key)?;
            if cfg.notify_on_resolve {
                let title = row["title"].as_str().unwrap_or("Alert").to_string();
                let _ = notify(state, &cfg, &format!("Resolved: {title}"), &format!("{key} recovered"), "info").await;
            }
        }
    }

    let mut opened = 0usize;
    let mut newly: Vec<Value> = Vec::new();
    for f in findings {
        if state.db.open_alert(&f.key, f.severity, &f.title, &f.detail)? {
            opened += 1;
            newly.push(json!({ "key": f.key, "severity": f.severity, "title": f.title, "detail": f.detail }));
        }
    }

    // Notify once for each alert that has not been notified yet.
    for row in state.db.alerts_active(0, 100)? {
        if row["notified"].as_bool().unwrap_or(false) {
            continue;
        }
        let id = row["id"].as_i64().unwrap_or(0);
        let title = row["title"].as_str().unwrap_or("Alert").to_string();
        let detail = row["detail"].as_str().unwrap_or("").to_string();
        let severity = row["severity"].as_str().unwrap_or("warning").to_string();
        let delivered = notify(state, &cfg, &title, &detail, &severity).await;
        if delivered || (cfg.webhook_url.is_empty() && cfg.email.is_empty()) {
            state.db.mark_alert_notified(id)?;
        }
    }

    state.db.prune_alerts(1000)?;
    Ok(json!({ "enabled": true, "open": opened, "active": active_keys.len(), "new": newly }))
}

async fn notify(state: &State, cfg: &AlertSettings, title: &str, detail: &str, severity: &str) -> bool {
    let mut sent = false;
    if !cfg.webhook_url.is_empty() {
        let body = json!({
            "source": "rspanel",
            "host": sysinfo::System::host_name().unwrap_or_default(),
            "severity": severity,
            "title": title,
            "detail": detail,
            "ts": chrono::Utc::now().to_rfc3339(),
        });
        if let Ok(resp) = state
            .http
            .post(&cfg.webhook_url)
            .json(&body)
            .timeout(Duration::from_secs(15))
            .send()
            .await
        {
            sent = resp.status().is_success();
        }
    }
    if !cfg.email.is_empty() {
        let ok = send_mail(
            &cfg.email,
            &format!("[RSPanel] {title}"),
            &format!("{detail}\n\nHost: {}\nTime: {}\n", sysinfo::System::host_name().unwrap_or_default(), chrono::Utc::now().to_rfc3339()),
        )
        .await
        .is_ok();
        sent = sent || ok;
    }
    sent
}

/// Deliver a plain-text message through the host's local sendmail binary.
/// Addresses are validated to a conservative character set before being
/// passed to the argument array; no shell is involved.
pub async fn send_mail(to: &str, subject: &str, body: &str) -> Res<()> {
    let to = to.trim();
    if !valid_email(to) {
        return Err(crate::model::err::AppError::bad("invalid email address"));
    }
    let subject = subject.replace(['\r', '\n'], " ");
    let message = format!(
        "To: {to}\nSubject: {subject}\nContent-Type: text/plain; charset=UTF-8\nAuto-Submitted: auto-generated\n\n{body}\n"
    );
    let out = crate::model::cmd::run_input("/usr/sbin/sendmail", &["-t", "-i", "-N", "never"], &message, Duration::from_secs(30)).await?;
    if !out.success {
        return Err(crate::model::err::AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!("sendmail: {}", out.error_text()),
        ));
    }
    Ok(())
}

pub fn valid_email(addr: &str) -> bool {
    if addr.is_empty() || addr.len() > 254 {
        return false;
    }
    // A bare local username (e.g. "root") is acceptable for local delivery
    // through the host MTA; anything else must look like a full address.
    if !addr.contains('@') {
        // A local username: must contain at least one alphanumeric and may
        // use - _ . (but cannot be "." or "..").
        return addr.len() <= 64
            && addr.chars().any(|c| c.is_ascii_alphanumeric())
            && !addr.starts_with('.')
            && !addr.ends_with('.')
            && addr.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    }
    let mut parts = addr.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    if local.is_empty() || domain.is_empty() || !domain.contains('.') {
        return false;
    }
    let ok_local = local.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '%')
    });
    let ok_domain = domain.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '-')
    });
    ok_local && ok_domain
}

/// Background loop: runs every `interval_secs` from the settings (clamped).
pub async fn run(state: State) {
    // Small initial delay so startup is not blocked by probes.
    tokio::time::sleep(Duration::from_secs(20)).await;
    loop {
        let cfg = load_settings(&state);
        if let Err(e) = run_once(&state).await {
            eprintln!("alerts: {e}");
        }
        let wait = Duration::from_secs(cfg.interval_secs.clamp(30, 3600));
        tokio::time::sleep(wait.max(CHECK_EVERY)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_validation() {
        assert!(valid_email("ops@example.com"));
        assert!(valid_email("a.b+c@sub.example.co.uk"));
        assert!(!valid_email(""));
        assert!(valid_email("root"));
        assert!(!valid_email("no at sign"));
        assert!(!valid_email("."));
        assert!(!valid_email("a@b"));
        assert!(!valid_email("a@b.com\nBcc: x@y.com"));
        assert!(!valid_email("a b@example.com"));
        assert!(!valid_email("a@b..com "));
    }

    #[test]
    fn settings_are_clamped() {
        let s = AlertSettings {
            disk_percent: 10.0,
            memory_percent: 200.0,
            load_per_core: 9999.0,
            cert_days: 0,
            ssh_failures_10m: 1,
            interval_secs: 1,
            ..AlertSettings::default()
        }
        .sanitized();
        assert_eq!(s.disk_percent, 50.0);
        assert_eq!(s.memory_percent, 99.9);
        assert_eq!(s.load_per_core, 64.0);
        assert_eq!(s.cert_days, 1);
        assert_eq!(s.ssh_failures_10m, 5);
        assert_eq!(s.interval_secs, 30);
    }

    #[test]
    fn settings_roundtrip_defaults() {
        let s: AlertSettings = serde_json::from_str("{}").unwrap();
        assert!(s.enabled);
        assert_eq!(s.disk_percent, 90.0);
        assert_eq!(s.cert_days, 7);
    }
}
