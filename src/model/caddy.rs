use crate::model::config::State;
use crate::model::err::{AppError, Res};

static CADDY_LOCK: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

#[derive(Debug, Clone, serde::Serialize)]
pub struct CaddyStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub running: bool,
    pub config_path: String,
    pub admin: String,
}

pub fn caddy_version(bin: &str) -> Option<String> {
    // `caddy version` spawns a process; cache the result (keyed by binary
    // path) because the UI polls the panel status in the background.
    static CACHE: std::sync::OnceLock<(String, Option<String>)> = std::sync::OnceLock::new();
    if let Some((cached_bin, version)) = CACHE.get() {
        if cached_bin == bin {
            return version.clone();
        }
    }
    let out = std::process::Command::new(bin).arg("version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    // `caddy version` prints "v2.10.0 h1:..."; keep just the version.
    let version = Some(
        s.lines()
            .next()
            .unwrap_or("")
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string(),
    );
    let _ = CACHE.set((bin.to_string(), version.clone()));
    version
}

pub async fn status(state: &State) -> CaddyStatus {
    let bin = state.cfg.caddy_bin.clone();
    let version = tokio::task::spawn_blocking(move || caddy_version(&bin))
        .await
        .ok()
        .flatten();
    let admin = state.cfg.caddy_admin.trim_start_matches("http://").trim_end_matches('/');
    let running = state
        .http
        .get(format!("http://{admin}/config/"))
        .timeout(std::time::Duration::from_secs(2))
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false);
    CaddyStatus {
        installed: version.is_some(),
        version,
        running,
        config_path: state.cfg.caddyfile.clone(),
        admin: admin.to_string(),
    }
}

/// Generate a Caddyfile for all enabled domains. Domains with tls=true get
/// automatic HTTPS via ACME; without TLS they are served over HTTP only.
pub fn render_caddyfile(state: &State) -> Res<String> {
    let domains = state.db.list_domains()?;
    let mut out = String::new();
    out.push_str("# Managed by RSPanel — do not edit manually.\n");
    out.push_str("# Domains are synced from RSPanel; manual changes will be overwritten.\n\n");
    out.push_str("{\n");
    if let Some(email) = &state.cfg.acme_email {
        out.push_str(&format!("\temail {email}\n"));
    }
    if let Some(p) = state.cfg.caddy_http_port {
        out.push_str(&format!("\thttp_port {p}\n"));
    }
    if let Some(p) = state.cfg.caddy_https_port {
        out.push_str(&format!("\thttps_port {p}\n"));
    }
    out.push_str(&format!("\tadmin {}\n", state.cfg.caddy_admin.trim_start_matches("http://").trim_end_matches('/')));
    out.push_str("}\n\n");
    for d in domains {
        if !d.enabled {
            continue;
        }
        // Validate before writing to avoid config injection.
        if !valid_host(&d.host) || !valid_upstream(&d.upstream) {
            continue;
        }
        if d.tls {
            out.push_str(&format!("{} {{\n", d.host));
            out.push_str(&format!("\treverse_proxy {}\n", d.upstream));
            out.push_str("\theader {\n\t\t-Server\n\t}\n");
            out.push_str("}\n\n");
        } else {
            out.push_str(&format!("http://{} {{\n", d.host));
            out.push_str(&format!("\treverse_proxy {}\n", d.upstream));
            out.push_str("}\n\n");
        }
    }
    Ok(out)
}

pub fn valid_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    // Wildcard suffix is fine for Caddy; otherwise plain hostname chars.
    let h = host.strip_prefix("*.").unwrap_or(host);
    if h.is_empty() {
        return false;
    }
    h.split('.').all(|l| {
        !l.is_empty()
            && l.len() <= 63
            && l.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && !l.starts_with('-')
            && !l.ends_with('-')
    })
}

fn valid_ipv6_literal(h: &str) -> bool {
    h.strip_prefix('[')
        .and_then(|x| x.strip_suffix(']'))
        .map(|x| x.parse::<std::net::Ipv6Addr>().is_ok())
        .unwrap_or(false)
}

pub fn valid_upstream(upstream: &str) -> bool {
    if upstream.is_empty() || upstream.len() > 200 {
        return false;
    }
    if upstream.chars().any(|c| c.is_whitespace() || c.is_control() || "{}#;$\"'\\".contains(c)) {
        return false;
    }
    // allow scheme://host:port or host:port
    let s = upstream
        .strip_prefix("http://")
        .or_else(|| upstream.strip_prefix("https://"))
        .unwrap_or(upstream);
    let host = s.split('/').next().unwrap_or(s);
    if host.is_empty() {
        return false;
    }
    if let Some((h, p)) = host.rsplit_once(':') {
        if p.is_empty() || p.parse::<u16>().is_err() {
            return false;
        }
        return valid_host(h) || h.parse::<std::net::IpAddr>().is_ok() || valid_ipv6_literal(h);
    }
    valid_host(host) || valid_ipv6_literal(host)
}

/// Write the generated Caddyfile and reload Caddy via its admin API.
pub async fn sync(state: &State) -> Res<bool> {
    if !state.cfg.caddy_manage {
        return Ok(false);
    }
    let _guard = CADDY_LOCK.lock().await;
    let content = render_caddyfile(state)?;
    let path = std::path::PathBuf::from(&state.cfg.caddyfile);
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    // Write atomically.
    let tmp = path.with_extension("tmp");
    tokio::fs::write(&tmp, &content).await?;
    tokio::fs::rename(&tmp, &path).await?;

    // If Caddy is not running, try starting/reloading it.
    let admin = state
        .cfg
        .caddy_admin
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    let bin = state.cfg.caddy_bin.clone();
    let cfg_file = state.cfg.caddyfile.clone();

    let mut reload = tokio::process::Command::new(&bin)
        .args(["reload", "--config", &cfg_file, "--adapter", "caddyfile", "--address", &admin])
        .output()
        .await;
    // If Caddy is not running yet, try to start it via systemd and retry once.
    if !matches!(&reload, Ok(o) if o.status.success()) {
        if tokio::fs::metadata("/run/systemd/system").await.is_ok() {
            let _ = tokio::process::Command::new("systemctl")
                .args(["start", "caddy"])
                .output()
                .await;
            reload = tokio::process::Command::new(&bin)
                .args(["reload", "--config", &cfg_file, "--adapter", "caddyfile", "--address", &admin])
                .output()
                .await;
        }
    }
    match reload {
        Ok(out) if out.status.success() => Ok(true),
        Ok(out) => {
            // Maybe Caddy is not running; try validate to surface config errors.
            let err = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            if !state.cfg.caddy_manage {
                return Ok(false);
            }
            let v = tokio::process::Command::new(&bin)
                .args(["validate", "--config", &cfg_file, "--adapter", "caddyfile"])
                .output()
                .await;
            let verr = v
                .map(|o| String::from_utf8_lossy(&o.stderr).to_string())
                .unwrap_or_default();
            Err(AppError::bad(format!(
                "Caddy reload failed: {} {}",
                first_nonempty(&err),
                first_nonempty(&verr)
            )))
        }
        Err(e) => Err(AppError::bad(format!("cannot run caddy: {e}"))),
    }
}

fn first_nonempty(s: &str) -> String {
    s.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .to_string()
}



#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        assert!(valid_host("example.com"));
        assert!(valid_host("sub.example.com"));
        assert!(valid_host("*.example.com"));
        assert!(!valid_host(""));
        assert!(!valid_host("-bad.com"));
        assert!(!valid_host("bad..com"));
        assert!(!valid_host("bad com"));
        assert!(!valid_host("example.com {"));
    }

    #[test]
    fn upstreams() {
        assert!(valid_upstream("127.0.0.1:3000"));
        assert!(valid_upstream("http://127.0.0.1:3000"));
        assert!(valid_upstream("app:8080"));
        assert!(valid_upstream("[::1]:8080"));
        assert!(!valid_upstream(""));
        assert!(!valid_upstream("127.0.0.1:99999"));
        assert!(!valid_upstream("bad host:80"));
        assert!(!valid_upstream("host:80 {"));
        assert!(!valid_upstream("host:80#x"));
    }
}
