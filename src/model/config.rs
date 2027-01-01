use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    /// Bind address of the panel HTTP server (default 127.0.0.1:8080).
    #[serde(default = "default_bind")]
    pub bind: String,
    /// Optional TLS for the panel itself (not the managed sites).
    #[serde(default)]
    pub tls: Option<TlsCfg>,
    /// Data root (sqlite, secrets, metadata). Default: /var/lib/rspanel
    #[serde(default = "default_data_dir")]
    pub data_dir: String,
    /// Web assets root. Default: ./web
    #[serde(default = "default_web_dir")]
    pub web_dir: String,
    /// Root for app files managed by the file manager/terminal. Default: /srv
    #[serde(default = "default_files_root")]
    pub files_root: String,
    /// Directory holding user-authored Compose projects. Default: /srv/apps
    #[serde(default = "default_apps_dir")]
    pub apps_dir: String,
    /// Caddy: binary path, config path and admin address.
    #[serde(default = "default_caddy_bin")]
    pub caddy_bin: String,
    #[serde(default = "default_caddyfile")]
    pub caddyfile: String,
    #[serde(default = "default_caddy_admin")]
    pub caddy_admin: String,
    /// Email for ACME (ACME account).
    #[serde(default)]
    pub acme_email: Option<String>,
    /// Sync domains into the Caddyfile automatically.
    #[serde(default = "default_true")]
    pub caddy_manage: bool,
    /// Optional Caddy HTTP/HTTPS ports (useful when another web server owns 80/443).
    #[serde(default)]
    pub caddy_http_port: Option<u16>,
    #[serde(default)]
    pub caddy_https_port: Option<u16>,
    /// Proxy header handling: true if the panel sits behind a reverse proxy
    /// that sets X-Forwarded-For. Also allows trusting it from the proxy IPs.
    #[serde(default)]
    pub trust_proxy: bool,
    /// Interval (seconds) for the system monitor sampler.
    #[serde(default = "default_mon_interval")]
    pub monitor_interval_secs: u64,
    /// Interval (seconds) for checking domains (DNS/HTTP/TLS).
    #[serde(default = "default_domain_interval")]
    pub domain_check_interval_secs: u64,
    /// HTTP probe timeout (seconds).
    #[serde(default = "default_http_timeout")]
    pub http_timeout_secs: u64,
    /// Public IP used to compare DNS records of managed domains.
    #[serde(default)]
    pub public_ip: Option<String>,
    /// Number of metrics samples kept.
    #[serde(default = "default_retention")]
    pub monitor_retention: i64,
    /// User that the terminal runs as. Defaults to the panel process user.
    #[serde(default)]
    pub terminal_user: Option<String>,
    /// Allowed origin for WebSocket/CSRF checks (scheme://host[:port]).
    /// If empty, the Origin host must match Host header.
    #[serde(default)]
    pub allowed_origin: Option<String>,
    /// Secret URL prefix for the entire panel, e.g. "/my-secret-entrance". Requests to
    /// any other path get a plain 404. Empty means the panel is at "/".
    #[serde(default)]
    pub entrance: Option<String>,
    /// Optional Nginx/hosting integration (sites, SSL, cron, firewall, FTP...).
    #[serde(default)]
    pub hosting: Option<HostingCfg>,
    /// Optional MySQL/MariaDB admin credentials.
    #[serde(default)]
    pub mysql: Option<MysqlCfg>,
    /// Public base URL of the panel, used by the CLI to print the login URL
    /// (for example "https://panel.example.com:13248"). Optional.
    #[serde(default)]
    pub panel_url: Option<String>,
    /// Nginx vhost that reverse-proxies the panel. When set, `rspanel entrance`
    /// rewrites its entrance path together with the config file. Optional.
    #[serde(default)]
    pub panel_vhost: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HostingCfg {
    /// Directory with Nginx vhosts (one file per site).
    #[serde(default = "default_vhost_dir")]
    pub vhost_dir: String,
    /// Directory with per-site TLS certificates.
    #[serde(default = "default_cert_dir")]
    pub cert_dir: String,
    /// Root where sites are created.
    #[serde(default = "default_sites_root")]
    pub sites_root: String,
    /// Log directory (only informational; log paths come from vhosts).
    #[serde(default = "default_logs_dir")]
    pub logs_dir: String,
    #[serde(default = "default_nginx_bin")]
    pub nginx_bin: String,
    #[serde(default = "default_nginx_conf")]
    pub nginx_conf: String,
    /// PHP location snippet included into generated PHP sites.
    #[serde(default = "default_php_include")]
    pub php_include: String,
    /// acme.sh binary and its --home directory.
    #[serde(default = "default_acme_bin")]
    pub acme_bin: String,
    #[serde(default = "default_acme_home")]
    pub acme_home: String,
    /// pure-ftpd management paths (pure-pw and its password database).
    #[serde(default = "default_ftp_bin")]
    pub ftp_bin: String,
    #[serde(default = "default_ftp_passwd")]
    pub ftp_passwd: String,
    #[serde(default = "default_ftp_pdb")]
    pub ftp_pdb: String,
    /// System user that owns web roots / FTP accounts.
    #[serde(default = "default_web_user")]
    pub web_user: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MysqlCfg {
    #[serde(default = "default_mysql_user")]
    pub user: String,
    #[serde(default)]
    pub password: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TlsCfg {
    pub cert: String,
    pub key: String,
}

fn default_bind() -> String {
    "127.0.0.1:8080".into()
}
fn default_data_dir() -> String {
    "/var/lib/rspanel".into()
}
fn default_web_dir() -> String {
    "web".into()
}
fn default_files_root() -> String {
    "/srv".into()
}
fn default_apps_dir() -> String {
    "/srv/apps".into()
}
fn default_caddy_bin() -> String {
    "caddy".into()
}
fn default_caddyfile() -> String {
    "/etc/caddy/Caddyfile".into()
}
fn default_caddy_admin() -> String {
    "localhost:2019".into()
}
fn default_true() -> bool {
    true
}
fn default_mon_interval() -> u64 {
    5
}
fn default_domain_interval() -> u64 {
    60
}
fn default_http_timeout() -> u64 {
    10
}
fn default_retention() -> i64 {
    12 * 60 * 60 / 5
}
fn default_vhost_dir() -> String {
    "/www/server/panel/vhost/nginx".into()
}
fn default_cert_dir() -> String {
    "/www/server/panel/vhost/cert".into()
}
fn default_sites_root() -> String {
    "/www/wwwroot".into()
}
fn default_logs_dir() -> String {
    "/www/wwwlogs".into()
}
fn default_nginx_bin() -> String {
    "/www/server/nginx/sbin/nginx".into()
}
fn default_nginx_conf() -> String {
    "/www/server/nginx/conf/nginx.conf".into()
}
fn default_php_include() -> String {
    "enable-php-84.conf".into()
}
fn default_acme_bin() -> String {
    "/root/.acme.sh/acme.sh".into()
}
fn default_acme_home() -> String {
    "/root/.acme.sh".into()
}
fn default_ftp_bin() -> String {
    "/www/server/pure-ftpd/bin/pure-pw".into()
}
fn default_ftp_passwd() -> String {
    "/www/server/pure-ftpd/etc/pureftpd.passwd".into()
}
fn default_ftp_pdb() -> String {
    "/www/server/pure-ftpd/etc/pureftpd.pdb".into()
}
fn default_web_user() -> String {
    "www".into()
}
fn default_mysql_user() -> String {
    "root".into()
}

impl Config {
    /// Config file the CLI should operate on: `RSPANEL_CONFIG`, then
    /// `/etc/rspanel/rspanel.toml`, then `./rspanel.toml`.
    pub fn resolve_path() -> Option<std::path::PathBuf> {
        if let Ok(p) = std::env::var("RSPANEL_CONFIG") {
            return Some(std::path::PathBuf::from(p));
        }
        for candidate in ["/etc/rspanel/rspanel.toml", "rspanel.toml"] {
            let p = std::path::PathBuf::from(candidate);
            if p.exists() {
                return Some(p);
            }
        }
        None
    }

    pub fn load_file(path: &std::path::Path) -> anyhow::Result<Self> {
        let s = std::fs::read_to_string(path)?;
        let mut cfg: Config = toml::from_str(&s)?;
        cfg.apply_env();
        Ok(cfg)
    }

    pub fn load() -> anyhow::Result<Self> {
        let path = std::env::var("RSPANEL_CONFIG").unwrap_or_else(|_| "rspanel.toml".into());
        if !std::path::Path::new(&path).exists() {
            // Defaults, with env overrides, useful for a quick local run.
            let mut cfg: Config = toml::from_str("")?;
            cfg.apply_env();
            return Ok(cfg);
        }
        Self::load_file(std::path::Path::new(&path))
    }

    fn apply_env(&mut self) {
        if let Ok(v) = std::env::var("RSPANEL_BIND") {
            self.bind = v;
        }
        if let Ok(v) = std::env::var("RSPANEL_DATA_DIR") {
            self.data_dir = v;
        }
        if let Ok(v) = std::env::var("RSPANEL_WEB_DIR") {
            self.web_dir = v;
        }
        if let Ok(v) = std::env::var("RSPANEL_FILES_ROOT") {
            self.files_root = v;
        }
        if let Ok(v) = std::env::var("RSPANEL_APPS_DIR") {
            self.apps_dir = v;
        }
        if let Ok(v) = std::env::var("RSPANEL_CADDY_BIN") {
            self.caddy_bin = v;
        }
        if let Ok(v) = std::env::var("RSPANEL_CADDYFILE") {
            self.caddyfile = v;
        }
        if let Ok(v) = std::env::var("RSPANEL_CADDY_ADMIN") {
            self.caddy_admin = v;
        }
        if let Ok(v) = std::env::var("RSPANEL_ACME_EMAIL") {
            self.acme_email = Some(v);
        }
    }

    pub fn data_path(&self, rel: &str) -> PathBuf {
        PathBuf::from(&self.data_dir).join(rel)
    }

    pub fn public_ip(&self) -> Option<IpAddr> {
        self.public_ip.as_ref().and_then(|s| s.parse().ok())
    }

    /// Normalised entrance path ("/secret", never with a trailing slash).
    /// Invalid config values are ignored so the panel never ends up at a path
    /// it cannot serve.
    pub fn entrance_path(&self) -> Option<String> {
        normalize_entrance(self.entrance.as_deref()?)
    }

    pub fn cookie_path(&self) -> String {
        self.entrance_path().unwrap_or_else(|| "/".into())
    }

    pub fn hosting_enabled(&self) -> bool {
        self.hosting.is_some()
    }
}

pub struct AppState {
    pub cfg: Config,
    pub db: crate::model::db::Db,
    pub start: Instant,
    pub docker: reqwest::Client,
    pub http: reqwest::Client,
    pub sessions: crate::model::auth::SessionStore,
    pub terminal_user: Option<String>,
    pub sampler: std::sync::Mutex<crate::model::sysmon::Sampler>,
}

pub type State = Arc<AppState>;

/// Validate and normalise an entrance path: no leading/trailing slash, only
/// URL-safe characters, never empty, `.` or `..` segments. Returns `None` for
/// anything the panel would refuse to serve.
pub fn normalize_entrance(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let p = raw.trim_matches('/');
    if p.is_empty() || p.len() > 120 {
        return None;
    }
    if !p
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
        || p.split('/').any(|s| s.is_empty() || s == "." || s == "..")
    {
        return None;
    }
    Some(format!("/{p}"))
}

/// Generate a random entrance path. 16 hex characters (64 bits) mixed with a
/// readable prefix keeps URLs short while remaining unguessable.
pub fn random_entrance() -> String {
    use rand::RngCore;
    let mut raw = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut raw);
    format!("/{}", hex::encode(raw))
}

impl AppState {
    pub async fn new(cfg: Config) -> anyhow::Result<State> {
        std::fs::create_dir_all(&cfg.data_dir)?;
        let db = crate::model::db::Db::open(&cfg.data_path("rspanel.sqlite"))?;
        // Password hashes, 2FA secrets, tokens and database dumps: root only.
        // The folder itself stays open because Nginx serves pages from it.
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::create_dir_all(cfg.data_path("backups"))?;
            for (name, mode) in [("rspanel.sqlite", 0o600), ("rspanel.sqlite-wal", 0o600), ("rspanel.sqlite-shm", 0o600), ("backups", 0o700), ("sites.json", 0o600), ("vhost-backups", 0o700)] {
                let path = cfg.data_path(name);
                if path.exists() {
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))?;
                }
            }
        }
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(cfg.http_timeout_secs))
            .redirect(reqwest::redirect::Policy::limited(5))
            .no_proxy()
            .build()?;
        let docker = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(120))
            .unix_socket("/var/run/docker.sock")
            .build()?;
        let terminal_user = cfg.terminal_user.clone();
        Ok(Arc::new(AppState {
            cfg,
            db,
            start: Instant::now(),
            docker,
            http,
            sessions: crate::model::auth::SessionStore::new(),
            terminal_user,
            sampler: std::sync::Mutex::new(crate::model::sysmon::Sampler::new()),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entrance_normalisation() {
        assert_eq!(normalize_entrance("secret"), Some("/secret".into()));
        assert_eq!(normalize_entrance("/secret/"), Some("/secret".into()));
        assert_eq!(normalize_entrance("//a/b//"), Some("/a/b".into()));
        assert_eq!(normalize_entrance(""), None);
        assert_eq!(normalize_entrance("/"), None);
        assert_eq!(normalize_entrance("bad path"), None);
        assert_eq!(normalize_entrance("../escape"), None);
        assert_eq!(normalize_entrance(&"x".repeat(121)), None);
    }

    #[test]
    fn random_entrance_is_usable() {
        let a = random_entrance();
        let b = random_entrance();
        assert!(a.starts_with('/'));
        assert_eq!(normalize_entrance(&a), Some(a.clone()));
        assert_ne!(a, b);
    }
}
