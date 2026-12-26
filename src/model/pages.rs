//! The pages visitors see instead of a website: errors, a paused or suspended
//! site, a new site without content and the answer to an unknown domain.
//!
//! The effective pages are files in `<data_dir>/pages`, served by Nginx. An
//! administrator can replace the HTML of each one.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

/// id, label, title, text
const PAGES: &[(&str, &str, &str, &str)] = &[
    ("default", "Unknown domain", "Nothing is published here", "This server is running, but no website is set up for this address."),
    ("welcome", "New website", "{{site}} is ready", "Upload your files to replace this page."),
    ("403", "403 Forbidden", "You cannot open this page", "Access to this address is not allowed."),
    ("404", "404 Not found", "This page does not exist", "Check the address, or go back to the home page."),
    ("500", "500 Server error", "The website has a problem", "Something went wrong while preparing this page. Please try again later."),
    ("502", "502 Bad gateway", "The website is not responding", "The application behind this address is not running or is restarting. Please try again in a moment."),
    ("503", "503 Unavailable", "The website is busy", "It cannot answer right now. Please try again in a moment."),
    ("504", "504 Timeout", "The website took too long to answer", "The application did not answer in time. Please try again in a moment."),
    ("maintenance", "Maintenance", "Under maintenance", "This site is temporarily unavailable while it is being updated. Please check back shortly."),
    ("suspended", "Suspended", "This website is suspended", "Its hosting account is not active. If you own this site, contact your administrator."),
];
const MAX: usize = 200_000;

pub fn dir(state: &State) -> PathBuf {
    let d = state.cfg.data_path("pages");
    d.canonicalize().unwrap_or(d)
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn builtin(id: &str) -> Option<String> {
    let (_, _, title, text) = PAGES.iter().find(|p| p.0 == id)?;
    let code = if id.len() == 3 { format!("<p class=c>{id}</p>") } else { String::new() };
    let home = if id == "404" { "<p><a href=\"/\">Home page</a></p>" } else { "" };
    // The maintenance text can be set per site.
    let text = if id == "maintenance" { "{{message}}" } else { text };
    Some(format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n<meta name=\"robots\" content=\"noindex\">\n<title>{title}</title>\n<style>\n\
         :root{{color-scheme:light dark;--bg:#f7f8fa;--ink:#17191d;--soft:#565c66;--line:#d9dde3;--link:#1b5fc1}}\n\
         @media(prefers-color-scheme:dark){{:root{{--bg:#121417;--ink:#e8eaee;--soft:#a4abb6;--line:#30353d;--link:#8ab6ff}}}}\n\
         body{{margin:0;min-height:100vh;display:grid;place-items:center;padding:32px 24px;box-sizing:border-box;background:var(--bg);color:var(--ink);font:16px/1.6 system-ui,-apple-system,'Segoe UI',Roboto,sans-serif}}\n\
         main{{width:100%;max-width:30rem;overflow-wrap:anywhere}}\n\
         .c{{margin:0 0 12px;padding-bottom:12px;border-bottom:1px solid var(--line);font:500 15px/1.4 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;color:var(--soft)}}\n\
         h1{{margin:0 0 8px;font-size:1.625rem;line-height:1.25;font-weight:600;text-wrap:balance}}\n\
         p{{margin:0 0 12px;color:var(--soft);text-wrap:pretty}}\n\
         a{{color:var(--link);text-underline-offset:3px}}\n\
         </style>\n</head>\n<body>\n<main>\n{code}<h1>{title}</h1>\n<p>{text}</p>\n{home}</main>\n</body>\n</html>\n"
    ))
}

fn key(id: &str) -> String {
    format!("page.{id}")
}

fn custom(state: &State, id: &str) -> Option<String> {
    state.db.get_setting(&key(id)).ok().flatten().filter(|s| !s.is_empty())
}

/// HTML of a page with its placeholders filled in.
pub fn html(state: &State, id: &str, site: &str, message: &str) -> String {
    let default = PAGES.iter().find(|p| p.0 == id).map_or("", |p| p.3);
    let message = if message.trim().is_empty() { default } else { message.trim() };
    custom(state, id)
        .or_else(|| builtin(id))
        .unwrap_or_default()
        .replace("{{site}}", &esc(site))
        .replace("{{message}}", &esc(message))
}

/// Bring the files up to date with this version and the administrator's edits.
pub fn write_all(state: &State) -> Res<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = state.cfg.data_path("pages");
    std::fs::create_dir_all(&dir)?;
    std::fs::create_dir_all(state.cfg.data_path("acme"))?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755))?;
    for (id, ..) in PAGES {
        let path = dir.join(format!("{id}.html"));
        let text = html(state, id, "This site", "");
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            std::fs::write(&path, text)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))?;
        }
    }
    Ok(())
}

/// Error pages for a server block. A `404.html` of the site itself wins.
pub fn nginx(state: &State) -> String {
    let mut out = String::from("    # Pages shown when the site itself cannot answer\n");
    for code in ["403", "500", "502", "503", "504"] {
        out += &format!("    error_page {code} /__rspanel/{code}.html;\n");
    }
    out += &format!(
        "    error_page 404 @rspanel_404;\n    location @rspanel_404 {{\n        try_files /404.html /__rspanel/404.html;\n    }}\n    location ^~ /__rspanel/ {{\n        internal;\n        alias {}/;\n    }}\n",
        dir(state).display()
    );
    out
}

// ---------------- the answer to an unknown domain ----------------

fn default_vhost(state: &State) -> Res<PathBuf> {
    let h = state.cfg.hosting.as_ref().ok_or_else(|| AppError::bad("hosting integration is not configured"))?;
    // "0." keeps it out of the list of websites.
    Ok(PathBuf::from(&h.vhost_dir).join("0.rspanel-default.conf"))
}

pub async fn set_default(state: &State, on: bool) -> Res<()> {
    let path = default_vhost(state)?;
    if !on {
        let _ = tokio::fs::remove_file(&path).await;
        return crate::model::hosting::nginx_reload(state).await;
    }
    write_all(state)?;
    let certs = state.cfg.data_path("default-cert");
    crate::model::ssl::ensure_self_signed(&certs, "localhost").await?;
    let certs = certs.canonicalize()?;
    let conf = format!(
        "# Managed by RSPanel: the answer to domains without a website.\nserver {{\n    listen 80 default_server;\n    listen [::]:80 default_server;\n    listen 443 ssl default_server;\n    listen [::]:443 ssl default_server;\n    server_name _;\n    ssl_certificate {c}/fullchain.pem;\n    ssl_certificate_key {c}/privkey.pem;\n    access_log off;\n    root {p};\n    location ^~ /.well-known/acme-challenge/ {{\n        root {acme};\n        default_type text/plain;\n    }}\n    location / {{\n        return 404;\n    }}\n    error_page 404 /default.html;\n    location = /default.html {{\n        internal;\n    }}\n}}\n",
        c = certs.display(),
        p = dir(state).display(),
        acme = acme_root(state).display(),
    );
    crate::model::hosting::write_content_checked(state, &path, &conf).await?;
    crate::model::hosting::nginx_reload(state).await
}

/// Where certificate checks are answered for everything the panel itself or a
/// sub account runs, so that root never writes into a site's own folder.
pub fn acme_root(state: &State) -> PathBuf {
    let d = state.cfg.data_path("acme");
    let _ = std::fs::create_dir_all(&d);
    d.canonicalize().unwrap_or(d)
}

// ---------------- administration ----------------

pub fn list(state: &State) -> Value {
    json!({
        "default_on": default_vhost(state).is_ok_and(|p| p.exists()),
        "hosting": state.cfg.hosting.is_some(),
        "pages": PAGES.iter().map(|(id, label, title, _)| json!({ "id": id, "label": label, "title": title.replace("{{site}}", "example.com"), "custom": custom(state, id).is_some() })).collect::<Vec<_>>(),
    })
}

pub fn get(state: &State, id: &str) -> Res<Value> {
    let base = builtin(id).ok_or_else(|| AppError::bad("unknown page"))?;
    Ok(json!({ "html": custom(state, id).unwrap_or(base), "preview": html(state, id, "example.com", "") }))
}

/// Empty text restores the built-in page.
pub fn set(state: &State, id: &str, text: &str) -> Res<()> {
    let base = builtin(id).ok_or_else(|| AppError::bad("unknown page"))?;
    if text.len() > MAX {
        return Err(AppError::bad("a page can be at most 200 kB"));
    }
    state.db.set_setting(&key(id), if text.trim() == base.trim() { "" } else { text })?;
    write_all(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_complete() {
        for (id, ..) in PAGES {
            let h = builtin(id).unwrap();
            assert!(h.starts_with("<!doctype html>") && h.ends_with("</html>\n") && !h.contains("{{}"), "{id}");
        }
        assert!(builtin("maintenance").unwrap().contains("{{message}}"));
        assert_eq!(esc("<a>\"&"), "&lt;a&gt;&quot;&amp;");
    }
}
