//! TLS certificates for hosted sites, backed by acme.sh (Let's Encrypt).

use std::time::Duration;

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::hosting::{self, Site};

const ISSUE_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcmeInfo {
    pub domain: String,
    pub key_length: String,
    pub san: String,
    pub ca: String,
    pub created: String,
    pub renew: String,
    pub profile: String,
    pub has_config: bool,
}

fn hosting(state: &State) -> Res<&crate::model::config::HostingCfg> {
    state
        .cfg
        .hosting
        .as_ref()
        .ok_or_else(|| AppError::new(StatusCode::NOT_IMPLEMENTED, "hosting integration is not configured"))
}

/// `acme.sh --list` gives a compact table with quoted fields.
pub async fn acme_list(state: &State) -> Res<Vec<AcmeInfo>> {
    let h = hosting(state)?;
    let out = crate::model::cmd::run(&h.acme_bin, &["--list", "--listraw", "--home", &h.acme_home], Duration::from_secs(20)).await?;
    if !out.success {
        return Err(AppError::bad(out.error_text()));
    }
    Ok(parse_list(&out.stdout))
}

fn parse_list(text: &str) -> Vec<AcmeInfo> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("Main_Domain") {
            continue;
        }
        // --listraw emits "|"-separated fields; empty columns stay empty.
        let parts: Vec<String> = t
            .split('|')
            .map(|s| s.trim().trim_matches('"').to_string())
            .collect();
        if parts.len() < 7 {
            continue;
        }
        rows.push(AcmeInfo {
            domain: parts[0].clone(),
            key_length: parts[1].clone(),
            san: if parts[2] == "no" { String::new() } else { parts[2].clone() },
            profile: parts[3].clone(),
            ca: parts[4].clone(),
            created: parts[5].clone(),
            renew: parts[6].clone(),
            has_config: true,
        });
    }
    rows
}

/// Which domains are covered by acme.sh entries.
pub fn san_covers(san: &str, domain: &str) -> bool {
    for d in san.split(',').map(|s| s.trim()) {
        if d.eq_ignore_ascii_case(domain) {
            return true;
        }
        if let Some(suffix) = d.strip_prefix("*.") {
            if let Some((_, rest)) = domain.split_once('.') {
                if rest.eq_ignore_ascii_case(suffix) {
                    return true;
                }
            }
        }
    }
    false
}

/// Issue a certificate with HTTP-01 validation through the site's webroot.
pub async fn issue(state: &State, site: &Site) -> Res<Value> {
    let h = hosting(state)?;
    if !site.ssl {
        return Err(AppError::bad("enable HTTPS on the site first"));
    }
    let domain = &site.name;
    // Ensure the webroot exists so HTTP-01 can be validated.
    let challenge = std::path::Path::new(&site.root).join(".well-known/acme-challenge");
    tokio::fs::create_dir_all(&challenge).await?;

    // HTTP-01 must be reachable on port 80. Make sure a temporary vhost lets
    // the challenge through even when Nginx currently has no matching site.
    let mut args: Vec<String> = vec![
        "--issue".into(),
        "--home".into(),
        h.acme_home.clone(),
        "-d".into(),
        domain.clone(),
    ];
    for a in &site.aliases {
        args.push("-d".into());
        args.push(a.clone());
    }
    args.extend([
        "-w".into(),
        site.root.clone(),
        "--keylength".into(),
        "ec-256".into(),
        "--force".into(),
        "--server".into(),
        "letsencrypt".into(),
    ]);
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let out = crate::model::cmd::run(&h.acme_bin, &arg_refs, ISSUE_TIMEOUT).await?;
    if !out.success {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("acme.sh failed: {}", out.error_text()),
        ));
    }

    let cert_dir = std::path::Path::new(&h.cert_dir).join(&site.name);
    tokio::fs::create_dir_all(&cert_dir).await?;
    let fullchain = cert_dir.join("fullchain.pem");
    let privkey = cert_dir.join("privkey.pem");
    let mut install: Vec<String> = vec![
        "--install-cert".into(),
        "--home".into(),
        h.acme_home.clone(),
        "-d".into(),
        domain.clone(),
        "--fullchain-file".into(),
        fullchain.to_string_lossy().to_string(),
        "--key-file".into(),
        privkey.to_string_lossy().to_string(),
        "--reloadcmd".into(),
        format!("{} -t -c {} && {} -s reload -c {}", h.nginx_bin, h.nginx_conf, h.nginx_bin, h.nginx_conf),
    ];
    let install_refs: Vec<&str> = install.iter().map(|s| s.as_str()).collect();
    let out = crate::model::cmd::run(&h.acme_bin, &install_refs, ISSUE_TIMEOUT).await?;
    if !out.success {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("certificate issued but install failed: {}", out.error_text()),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(&privkey, std::fs::Permissions::from_mode(0o600)).await;
    }
    // The vhost must point at the new cert, then reload Nginx.
    hosting::nginx_reload(state).await?;
    Ok(json!({ "issued": true, "cert": hosting::cert_details(&fullchain).0 }))
}

/// Run acme.sh's normal cron pass. Only certificates that are due for renewal
/// are re-issued, so this is safe to click at any time.
pub async fn renew_all(state: &State) -> Res<String> {
    let h = hosting(state)?;
    let out = crate::model::cmd::run(
        &h.acme_bin,
        &["--cron", "--home", &h.acme_home],
        Duration::from_secs(600),
    )
    .await?;
    Ok(format!("{}{}", out.stdout, out.stderr))
}

/// Create a throw-away self-signed certificate so Nginx can start with an SSL
/// block while the real certificate is being issued.
pub async fn ensure_self_signed(dir: &std::path::Path, domain: &str) -> Res<()> {
    tokio::fs::create_dir_all(dir).await?;
    let key = dir.join("privkey.pem");
    let cert = dir.join("fullchain.pem");
    if key.exists() && cert.exists() {
        return Ok(());
    }
    let out = crate::model::cmd::run(
        "openssl",
        &[
            "req",
            "-x509",
            "-nodes",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-keyout",
            &key.to_string_lossy(),
            "-out",
            &cert.to_string_lossy(),
            "-days",
            "30",
            "-subj",
            &format!("/CN={domain}"),
        ],
        Duration::from_secs(30),
    )
    .await?;
    if !out.success {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("openssl: {}", out.error_text()),
        ));
    }
    Ok(())
}

pub fn acme_management_hint(state: &State) -> Option<String> {
    // Returned to the UI: acme.sh normally renews through an existing cron job.
    let _ = state;
    None
}
