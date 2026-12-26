//! Central log viewer: the systemd journal plus an enumerated set of log
//! files. A client picks a source id from [`sources`]; it can never name an
//! arbitrary path.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

use crate::model::cmd;
use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(30);
const READ_CAP: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub id: String,
    pub label: String,
    pub group: String,
    pub size: Option<u64>,
}

/// Read at most the last `max` bytes of a file, starting at a line boundary.
pub async fn tail_text(path: &Path, max: u64) -> std::io::Result<String> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut f = tokio::fs::File::open(path).await?;
    let len = f.metadata().await?.len();
    let start = len.saturating_sub(max);
    f.seek(std::io::SeekFrom::Start(start)).await?;
    let mut buf = Vec::new();
    f.take(max).read_to_end(&mut buf).await?;
    if start > 0 {
        if let Some(nl) = buf.iter().position(|b| *b == b'\n') {
            buf.drain(..=nl);
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn is_log_name(name: &str) -> bool {
    matches!(name, "syslog" | "auth.log" | "dmesg" | "messages" | "secure")
        || (name.ends_with(".log") && !name.starts_with('.'))
}

fn file_sources(state: &State) -> Vec<(Source, PathBuf)> {
    let mut dirs: Vec<(String, &str)> = vec![
        ("/var/log".into(), "System files"),
        ("/var/log/nginx".into(), "Web server"),
        ("/var/log/apt".into(), "System files"),
        ("/var/log/mysql".into(), "Databases"),
        ("/var/log/postgresql".into(), "Databases"),
    ];
    if let Some(h) = &state.cfg.hosting {
        dirs.push((h.logs_dir.clone(), "Websites"));
    }
    let mut out = Vec::new();
    let Ok(see) = crate::model::access::scope(state, "site") else { return out };
    for (dir, group) in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().to_string();
            // file_type() does not follow links, so a planted symlink is skipped.
            if !is_log_name(&name) || !e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let site = name.strip_suffix(".error.log").or(name.strip_suffix(".log")).unwrap_or(&name);
            if group == "Websites" && !see(site) {
                continue;
            }
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            if size == 0 {
                continue;
            }
            let path = e.path();
            out.push((
                Source {
                    id: format!("file:{}", path.display()),
                    label: name,
                    group: group.to_string(),
                    size: Some(size),
                },
                path,
            ));
        }
    }
    out.sort_by(|a, b| (&a.0.group, &a.0.label).cmp(&(&b.0.group, &b.0.label)));
    out
}

pub async fn sources(state: &State) -> Vec<Source> {
    let mut out = vec![
        Source { id: "journal".into(), label: "All system messages".into(), group: "Journal".into(), size: None },
        Source { id: "kernel".into(), label: "Kernel".into(), group: "Journal".into(), size: None },
    ];
    let mut units = crate::model::services::unit_files().await;
    units.sort();
    units.dedup();
    out.extend(units.into_iter().map(|u| Source {
        label: u.trim_end_matches(".service").to_string(),
        id: format!("unit:{u}"),
        group: "Services".into(),
        size: None,
    }));
    out.extend(file_sources(state).into_iter().map(|(s, _)| s));
    out
}

fn valid_unit(u: &str) -> bool {
    !u.is_empty()
        && u.len() <= 128
        && !u.starts_with('-')
        && u.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '@' | '\\' | ':'))
}

/// Read a source, newest line last. `query` is a plain case-insensitive
/// substring; `priority` (0-7) applies to journal sources only.
pub async fn read(state: &State, source: &str, query: &str, lines: usize, priority: Option<u8>) -> Res<Value> {
    let lines = lines.clamp(10, 5000);
    let needle = query.trim().to_lowercase();
    let text = if let Some(path) = source.strip_prefix("file:") {
        let Some((_, path)) = file_sources(state).into_iter().find(|(_, p)| p.to_string_lossy() == path) else {
            return Err(AppError::new(axum::http::StatusCode::NOT_FOUND, "unknown log source"));
        };
        tail_text(&path, READ_CAP).await?
    } else {
        // Without a filter ask for exactly what is shown; with one, scan more.
        let n = if needle.is_empty() { lines } else { 20_000 }.to_string();
        let mut args = vec!["--no-pager", "--output=short-iso", "-n", &n];
        let prio = priority.map(|p| p.min(7).to_string());
        if let Some(p) = &prio {
            args.extend(["-p", p.as_str()]);
        }
        match source {
            "journal" => {}
            "kernel" => args.push("-k"),
            s => {
                let u = s.strip_prefix("unit:").filter(|u| valid_unit(u)).ok_or_else(|| AppError::bad("unknown log source"))?;
                args.extend(["-u", u]);
            }
        }
        let out = cmd::run("journalctl", &args, T).await?;
        if !out.success {
            return Err(AppError::new(axum::http::StatusCode::BAD_GATEWAY, out.error_text()));
        }
        out.stdout
    };
    let mut rows: Vec<&str> = text
        .lines()
        .rev()
        .filter(|l| needle.is_empty() || l.to_lowercase().contains(&needle))
        .take(lines)
        .collect();
    rows.reverse();
    Ok(json!({ "source": source, "lines": rows }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_units() {
        assert!(is_log_name("auth.log") && is_log_name("syslog"));
        assert!(!is_log_name("auth.log.2.gz") && !is_log_name(".hidden.log") && !is_log_name("btmp"));
        assert!(valid_unit("postgresql@16-main.service"));
        assert!(!valid_unit("--file=/etc/shadow") && !valid_unit("a b"));
    }
}
