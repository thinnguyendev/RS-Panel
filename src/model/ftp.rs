//! Pure-FTPd account management through pure-pw.

use std::time::Duration;

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(30);

fn config(state: &State) -> Res<&crate::model::config::HostingCfg> {
    state
        .cfg
        .hosting
        .as_ref()
        .ok_or_else(|| AppError::new(StatusCode::NOT_IMPLEMENTED, "hosting integration is not configured"))
}

fn valid_login(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false)
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

fn valid_home(home: &str) -> bool {
    home.starts_with('/')
        && !home.contains("..")
        && !home.chars().any(|c| c.is_control())
        && home.len() <= 300
        && home
            .split('/')
            .skip(1)
            .all(|p| p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
}

/// Parse `pure-pw list` output: "login\t/home/dir/./\t"
fn parse_list(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let parts: Vec<&str> = t.split('\t').collect();
        let login = parts.first().map(|s| s.trim()).unwrap_or("");
        if login.is_empty() || login == "Login" {
            continue;
        }
        let home = parts
            .get(1)
            .unwrap_or(&"")
            .trim()
            .trim_end_matches("/./")
            .trim_end_matches('/')
            .to_string();
        out.push(json!({ "login": login, "home": home }));
    }
    out
}

pub async fn list(state: &State) -> Res<Vec<Value>> {
    let h = config(state)?;
    let out = crate::model::cmd::run(&h.ftp_bin, &["list", "-f", &h.ftp_passwd], T).await?;
    if !out.success {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("pure-pw: {}", out.error_text())));
    }
    Ok(parse_list(&out.stdout))
}

async fn commit(state: &State) -> Res<()> {
    let h = config(state)?;
    let out = crate::model::cmd::run(
        &h.ftp_bin,
        &["mkdb", &h.ftp_pdb, "-f", &h.ftp_passwd],
        T,
    )
    .await?;
    if !out.success {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("pure-pw mkdb: {}", out.error_text())));
    }
    Ok(())
}

async fn web_ids(state: &State) -> Res<(u32, u32)> {
    let h = config(state)?;
    let uid = crate::model::cmd::run("id", &["-u", &h.web_user], T)
        .await
        .ok()
        .and_then(|o| o.stdout.trim().parse::<u32>().ok())
        .ok_or_else(|| AppError::bad("web user not found"))?;
    let gid = crate::model::cmd::run("id", &["-g", &h.web_user], T)
        .await
        .ok()
        .and_then(|o| o.stdout.trim().parse::<u32>().ok())
        .unwrap_or(uid);
    Ok((uid, gid))
}

#[derive(Deserialize)]
pub struct FtpCreateReq {
    pub login: String,
    pub password: String,
    pub home: String,
}

pub async fn create(state: &State, req: FtpCreateReq) -> Res<Value> {
    let h = config(state)?;
    if !valid_login(&req.login) {
        return Err(AppError::bad("invalid FTP login (letters, digits, _ - .)"));
    }
    if req.password.len() < 8 || req.password.len() > 128 {
        return Err(AppError::bad("password must be at least 8 characters"));
    }
    if !valid_home(&req.home) {
        return Err(AppError::bad("invalid home directory"));
    }
    let home = req.home.trim_end_matches('/').to_string();
    let dir = std::path::Path::new(&home);
    if !dir.exists() {
        tokio::fs::create_dir_all(dir).await?;
        let _ = crate::model::cmd::run("chown", &["-R", &format!("{}:{}", h.web_user, h.web_user), &home], T).await;
    }
    let (uid, gid) = web_ids(state).await?;
    let input = format!("{}\n{}\n", req.password, req.password);
    let uid_s = uid.to_string();
    let gid_s = gid.to_string();
    let args = [
        "useradd",
        &req.login,
        "-f",
        &h.ftp_passwd,
        "-u",
        &uid_s,
        "-g",
        &gid_s,
        "-d",
        &home,
    ];
    let out = crate::model::cmd::run_input(&h.ftp_bin, &args, &input, T).await?;
    if !out.success {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("pure-pw: {}", out.error_text())));
    }
    commit(state).await?;
    Ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
pub struct FtpPasswordReq {
    pub password: String,
}

pub async fn set_password(state: &State, login: &str, req: FtpPasswordReq) -> Res<Value> {
    let h = config(state)?;
    if !valid_login(login) {
        return Err(AppError::bad("invalid FTP login"));
    }
    if req.password.len() < 8 || req.password.len() > 128 {
        return Err(AppError::bad("password must be at least 8 characters"));
    }
    let input = format!("{}\n{}\n", req.password, req.password);
    let out = crate::model::cmd::run_input(
        &h.ftp_bin,
        &["passwd", login, "-f", &h.ftp_passwd],
        &input,
        T,
    )
    .await?;
    if !out.success {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("pure-pw: {}", out.error_text())));
    }
    commit(state).await?;
    Ok(json!({ "ok": true }))
}

pub async fn delete(state: &State, login: &str) -> Res<Value> {
    let h = config(state)?;
    if !valid_login(login) {
        return Err(AppError::bad("invalid FTP login"));
    }
    let out = crate::model::cmd::run(&h.ftp_bin, &["userdel", login, "-f", &h.ftp_passwd], T).await?;
    if !out.success {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("pure-pw: {}", out.error_text())));
    }
    commit(state).await?;
    Ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logins() {
        assert!(valid_login("example"));
        assert!(valid_login("a.b-c_1"));
        assert!(!valid_login(""));
        assert!(!valid_login("1abc"));
        assert!(!valid_login("bad login"));
        assert!(!valid_login("x;rm -rf"));
    }

    #[test]
    fn homes() {
        assert!(valid_home("/www/wwwroot/example.com"));
        assert!(!valid_home("relative/path"));
        assert!(!valid_home("/etc/../root"));
        assert!(!valid_home("/tmp/a b"));
    }

    #[test]
    fn list_parsing() {
        let rows = parse_list("example\t/www/wwwroot/example.com/./\t\n");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["home"], "/www/wwwroot/example.com");
    }
}
