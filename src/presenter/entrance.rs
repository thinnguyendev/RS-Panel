//! Secret-entrance use-cases: display the effective URL, rotate/set the
//! entrance and keep the Nginx reverse proxy in sync. Shared by the CLI and
//! (potentially) the HTTP API.

use std::path::{Path, PathBuf};

use crate::model::config::{self, Config};
use crate::model::err::{AppError, Res};

/// Best URL the administrator can open: `panel_url` + entrance when configured,
/// otherwise scheme/host from the bind address.
pub fn panel_url(cfg: &Config) -> String {
    if let Some(u) = cfg.panel_url.as_deref() {
        let trimmed = u.trim_end_matches('/');
        if !trimmed.is_empty() {
            return format!("{trimmed}{}", cfg.entrance_path().unwrap_or_default());
        }
    }
    let scheme = if cfg.tls.is_some() { "https" } else { "http" };
    format!(
        "{scheme}://{}{}",
        cfg.bind,
        cfg.entrance_path().unwrap_or_default()
    )
}

pub struct Applied {
    pub entrance: String,
    pub url: String,
}

/// Write a new entrance into the config file and, when configured, into the
/// Nginx proxy vhost. Nginx is validated before reloading and both files are
/// rolled back if anything fails, so a bad value cannot lock the panel out.
pub async fn apply(
    path: &Path,
    cfg: &Config,
    new_entrance: &str,
    force: bool,
) -> Res<Applied> {
    let old_entrance = cfg.entrance_path().unwrap_or_default();
    if old_entrance == new_entrance {
        return Ok(Applied {
            entrance: new_entrance.to_string(),
            url: panel_url(cfg),
        });
    }
    // Guard against locking yourself out: if the panel is currently behind an
    // entrance and we do not know which Nginx vhost proxies it, changing only
    // the config file would leave the proxy pointing at the old path.
    if !old_entrance.is_empty() && cfg.panel_vhost.is_none() && !force {
        return Err(AppError::bad(format!(
            "panel_vhost is not configured, so the Nginx proxy would keep the old entrance {old_entrance} and the panel would become unreachable. Set panel_vhost in the config, or pass --force to change the config file only."
        )));
    }

    let cfg_orig = std::fs::read_to_string(path)?;
    let mut doc: toml_edit::DocumentMut = cfg_orig
        .parse()
        .map_err(|e| AppError::bad(format!("cannot parse config file: {e}")))?;
    doc["entrance"] = toml_edit::value(new_entrance.to_string());
    let cfg_new = doc.to_string();

    // --- Nginx vhost first, so the reachable URL never disagrees with the file.
    let mut vhost_backup: Option<(PathBuf, String)> = None;
    if let Some(vhost) = cfg.panel_vhost.as_deref() {
        let vpath = PathBuf::from(vhost);
        if !vpath.exists() {
            return Err(AppError::bad(format!(
                "panel_vhost is set to {} but the file does not exist; fix it first",
                vpath.display()
            )));
        }
        let orig = std::fs::read_to_string(&vpath)?;
        if old_entrance.is_empty() || !orig.contains(&old_entrance) {
            return Err(AppError::bad(format!(
                "{} does not reference the current entrance {}; update the proxy manually",
                vpath.display(),
                old_entrance
            )));
        }
        let updated = orig.replace(&old_entrance, new_entrance);
        std::fs::write(&vpath, &updated)?;
        if let Err(e) = nginx_validate_and_reload(cfg).await {
            let _ = std::fs::write(&vpath, &orig);
            let _ = nginx_validate_and_reload(cfg).await;
            return Err(AppError::bad(format!(
                "nginx rejected the new vhost, nothing changed: {e}"
            )));
        }
        vhost_backup = Some((vpath, orig));
    }

    // --- config file, preserving comments and permissions.
    if let Err(e) = write_preserving_perms(path, &cfg_new) {
        if let Some((vpath, orig)) = &vhost_backup {
            let _ = std::fs::write(vpath, orig);
            let _ = nginx_validate_and_reload(cfg).await;
        }
        return Err(e);
    }

    let mut updated_cfg = cfg.clone();
    updated_cfg.entrance = Some(new_entrance.to_string());
    Ok(Applied {
        entrance: new_entrance.to_string(),
        url: panel_url(&updated_cfg),
    })
}

/// Atomically replace a config file, keeping its permissions and comments.
fn write_preserving_perms(path: &Path, content: &str) -> Res<()> {
    let meta = std::fs::metadata(path)?;
    let perms = meta.permissions();
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = dir.join(format!(
        ".{}.tmp-{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("rspanel.toml"),
        std::process::id()
    ));
    std::fs::write(&tmp, content)?;
    std::fs::set_permissions(&tmp, perms)?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

/// `nginx -t` followed by a reload; used whenever a managed vhost changes.
pub async fn nginx_validate_and_reload(cfg: &Config) -> Res<()> {
    let (bin, conf) = match cfg.hosting.as_ref() {
        Some(h) => (h.nginx_bin.clone(), Some(h.nginx_conf.clone())),
        None => (
            std::env::var("RSPANEL_NGINX_BIN").unwrap_or_else(|_| "nginx".into()),
            None,
        ),
    };
    let mut args = vec!["-t".to_string()];
    if let Some(conf) = &conf {
        args.push("-c".into());
        args.push(conf.clone());
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = crate::model::cmd::run(&bin, &refs, crate::model::cmd::T).await?;
    if !out.success {
        return Err(AppError::bad(format!(
            "{}",
            format!("{}{}", out.stdout, out.stderr).trim()
        )));
    }
    let mut args = vec!["-s".to_string(), "reload".to_string()];
    if let Some(conf) = &conf {
        args.push("-c".into());
        args.push(conf.clone());
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = crate::model::cmd::run(&bin, &refs, crate::model::cmd::T).await?;
    if !out.success {
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!(
                "nginx reload failed: {}",
                format!("{}{}", out.stdout, out.stderr).trim()
            ),
        ));
    }
    Ok(())
}

/// Validate a candidate entrance string (thin wrapper over `normalize_entrance`).
pub fn normalize(raw: &str) -> Res<String> {
    config::normalize_entrance(raw).ok_or_else(|| {
        AppError::bad(
            "invalid entrance: use 1-120 URL-safe characters (letters, digits, - _ . /)",
        )
    })
}
