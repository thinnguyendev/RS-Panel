//! Panel preferences that are not part of the config file: currently the
//! display time zone. Stored in the `settings` table so the web UI can change
//! it without re-reading or editing the system config.
//!
//! The host itself runs in UTC; every date shown by the panel (age of a
//! backup, audit entries, alert times, certificate expiry) is rendered by the
//! browser in this zone, so one setting keeps the whole interface consistent.

use std::path::Path;

use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const KEY: &str = "prefs.timezone";
/// Default: Viet Nam (UTC+7), matching the usual deployment target.
pub const DEFAULT_TZ: &str = "Asia/Ho_Chi_Minh";
const ZONEINFO: &str = "/usr/share/zoneinfo";

/// Accept only a real IANA zone name present in the system tz database.
/// Rejects absolute paths, traversal and anything with unexpected characters.
pub fn valid_timezone(tz: &str) -> bool {
    let t = tz.trim();
    if t.is_empty() || t.len() > 64 || t.contains("..") || t.starts_with('/') || t.starts_with('.') {
        return false;
    }
    if !t
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
    {
        return false;
    }
    if t == "UTC" || t == "Etc/UTC" {
        return true;
    }
    let path = Path::new(ZONEINFO).join(t);
    match path.metadata() {
        Ok(m) => m.is_file(),
        Err(_) => false,
    }
}

/// The zone the host clock is in, from /etc/timezone with a UTC fallback.
pub fn server_timezone() -> String {
    if let Ok(raw) = std::fs::read_to_string("/etc/timezone") {
        let t = raw.trim().to_string();
        if valid_timezone(&t) {
            return t;
        }
    }
    "UTC".into()
}

pub fn effective_timezone(state: &State) -> String {
    if let Ok(Some(t)) = state.db.get_setting(KEY) {
        let t = t.trim().to_string();
        if valid_timezone(&t) {
            return t;
        }
    }
    DEFAULT_TZ.into()
}

pub fn set_timezone(state: &State, tz: &str) -> Res<String> {
    let t = tz.trim();
    if !valid_timezone(t) {
        return Err(AppError::bad("unknown time zone"));
    }
    state.db.set_setting(KEY, t)?;
    Ok(t.to_string())
}

/// Every zone in the host tz database, for the settings picker.
pub fn zones() -> Vec<String> {
    let mut out = vec!["UTC".to_string()];
    for file in ["zone1970.tab", "zone.tab"] {
        let Ok(text) = std::fs::read_to_string(Path::new(ZONEINFO).join(file)) else { continue };
        for line in text.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            if let Some(tz) = line.split('\t').nth(2) {
                let tz = tz.trim();
                if valid_timezone(tz) && !out.contains(&tz.to_string()) {
                    out.push(tz.to_string());
                }
            }
        }
    }
    out.sort();
    out
}

pub fn prefs_json(state: &State) -> Value {
    json!({
        "timezone": effective_timezone(state),
        "server_timezone": server_timezone(),
        "default_timezone": DEFAULT_TZ,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timezone_validation() {
        assert!(valid_timezone("Asia/Ho_Chi_Minh"));
        assert!(valid_timezone("UTC"));
        assert!(!valid_timezone("../../etc/passwd"));
        assert!(!valid_timezone("/etc/passwd"));
        assert!(!valid_timezone("Asia/Ho Chi Minh"));
        assert!(!valid_timezone("Not/AZone"));
        assert!(!valid_timezone(""));
    }

    #[test]
    fn zones_list_is_populated() {
        let z = zones();
        assert!(z.iter().any(|x| x == "UTC"));
        assert!(z.len() > 50, "expected the full tz database, got {}", z.len());
    }
}
