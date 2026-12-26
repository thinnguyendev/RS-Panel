//! Database administration: MariaDB/MySQL and PostgreSQL.

use std::time::Duration;

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const T: Duration = Duration::from_secs(60);

pub fn valid_db_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '$' || c == '.')
}

fn valid_user_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

/// A MySQL identifier (database, table) cannot be a bound parameter, so it is
/// back-quoted and checked strictly.
fn quote_ident(name: &str) -> Res<String> {
    if !valid_db_name(name) {
        return Err(AppError::bad("invalid identifier"));
    }
    Ok(format!("`{}`", name.replace('`', "``")))
}

fn mysql_env(pw: &str) -> Vec<(&'static str, &str)> {
    vec![("MYSQL_PWD", pw)]
}

async fn mysql(state: &State, sql: &str) -> Res<String> {
    let cfg = state.cfg.mysql.as_ref();
    let user = cfg.map(|c| c.user.as_str()).unwrap_or("root");
    let password = cfg.map(|c| c.password.as_str()).unwrap_or("");
    let env = mysql_env(password);
    let out = crate::model::cmd::run_env("mysql", &["-u", user, "-N", "-B", "-e", sql], &env, T).await?;
    if out.success {
        Ok(out.stdout)
    } else {
        Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("MySQL: {}", out.error_text()),
        ))
    }
}

async fn mysql_available() -> bool {
    crate::model::cmd::run("mysql", &["--version"], Duration::from_secs(10))
        .await
        .map(|o| o.success)
        .unwrap_or(false)
}

pub async fn list(state: &State) -> Res<Value> {
    let mut out = serde_json::Map::new();
    if !mysql_available().await {
        return Ok(json!({ "mysql": { "available": false, "databases": [], "error": "mysql client not found" }, "postgres": { "available": false, "databases": [] } }));
    }
    let dbs = match mysql(
        state,
        "SELECT schema_name FROM information_schema.schemata WHERE schema_name NOT IN ('information_schema','performance_schema','mysql','sys','phpmyadmin') ORDER BY schema_name;",
    )
    .await
    {
        Ok(text) => text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect::<Vec<_>>(),
        Err(e) => {
            out.insert("mysql_error".into(), json!(e.msg));
            Vec::new()
        }
    };
    let mut sizes = std::collections::HashMap::new();
    if !dbs.is_empty() {
        if let Ok(text) = mysql(
            state,
            "SELECT table_schema, SUM(data_length+index_length) FROM information_schema.tables GROUP BY table_schema;",
        )
        .await
        {
            for line in text.lines() {
                let mut it = line.split('\t');
                if let (Some(db), Some(bytes)) = (it.next(), it.next()) {
                    sizes.insert(db.to_string(), bytes.parse::<u64>().unwrap_or(0));
                }
            }
        }
    }
    let mut users = Vec::new();
    if let Ok(text) = mysql(state, "SELECT user, host FROM mysql.user WHERE user NOT IN ('mariadb.sys','root','mysql') ORDER BY user;").await
    {
        for line in text.lines() {
            let mut it = line.split('\t');
            if let (Some(u), Some(h)) = (it.next(), it.next()) {
                users.push(json!({ "user": u, "host": h }));
            }
        }
    }
    let error = out.remove("mysql_error");
    let databases: Vec<Value> = dbs
        .iter()
        .map(|d| json!({ "name": d, "size": sizes.get(d).copied().unwrap_or(0) }))
        .collect();
    Ok(json!({
        "mysql": { "available": error.is_none(), "error": error, "databases": databases, "users": users },
        "postgres": postgres_summary().await,
    }))
}

async fn postgres_summary() -> Value {
    let available = crate::model::cmd::run("runuser", &["-u", "postgres", "--", "psql", "-Atc", "select 1"], Duration::from_secs(15))
        .await
        .map(|o| o.success)
        .unwrap_or(false);
    if !available {
        return json!({ "available": false, "databases": [] });
    }
    let out = crate::model::cmd::run(
        "runuser",
        &[
            "-u",
            "postgres",
            "--",
            "psql",
            "-Atc",
            "SELECT datname, pg_database_size(datname) FROM pg_database WHERE datistemplate=false AND datname<>'postgres' ORDER BY datname",
        ],
        Duration::from_secs(20),
    )
    .await;
    let mut dbs: Vec<Value> = Vec::new();
    if let Ok(o) = out {
        for line in o.stdout.lines() {
            if let Some((name, size)) = line.trim().rsplit_once('|') {
                dbs.push(json!({ "name": name, "size": size.parse::<u64>().ok() }));
            }
        }
    }
    let users: Vec<Value> = psql("SELECT rolname FROM pg_roles WHERE rolcanlogin AND rolname<>'postgres' ORDER BY 1")
        .await
        .map(|t| t.lines().map(|u| json!({ "user": u.trim() })).collect())
        .unwrap_or_default();
    json!({ "available": true, "databases": dbs, "users": users })
}

#[derive(Deserialize)]
pub struct CreateDbReq {
    pub name: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: String,
}

pub async fn create(state: &State, req: CreateDbReq) -> Res<Value> {
    let name = req.name.trim().to_string();
    if !valid_db_name(&name) {
        return Err(AppError::bad("invalid database name"));
    }
    let ident = quote_ident(&name)?;
    mysql(state, &format!("CREATE DATABASE IF NOT EXISTS {ident} CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;")).await?;
    let user = req.user.trim().to_string();
    if !user.is_empty() {
        if !valid_user_name(&user) {
            return Err(AppError::bad("invalid database user name"));
        }
        if req.password.len() < 8 {
            return Err(AppError::bad("password must be at least 8 characters"));
        }
        let pw = req.password.replace('\\', "\\\\").replace('\'', "''");
        mysql(
            state,
            &format!(
                "CREATE USER IF NOT EXISTS '{user}'@'localhost' IDENTIFIED BY '{pw}'; GRANT ALL PRIVILEGES ON {ident}.* TO '{user}'@'localhost'; FLUSH PRIVILEGES;"
            ),
        )
        .await?;
    }
    Ok(json!({ "ok": true, "name": name }))
}

pub async fn drop_db(state: &State, name: &str) -> Res<Value> {
    let ident = quote_ident(name)?;
    mysql(state, &format!("DROP DATABASE IF EXISTS {ident};")).await?;
    Ok(json!({ "ok": true }))
}

/// Dump a database to a file under the backup folder and return its path.
pub async fn backup(state: &State, name: &str) -> Res<Value> {
    if !valid_db_name(name) {
        return Err(AppError::bad("invalid database name"));
    }
    let cfg = state.cfg.mysql.as_ref();
    let user = cfg.map(|c| c.user.as_str()).unwrap_or("root");
    let password = cfg.map(|c| c.password.as_str()).unwrap_or("");
    let env = mysql_env(password);
    let dir = state.cfg.data_path("backups");
    tokio::fs::create_dir_all(&dir).await?;
    let file_name = format!("{}-{}.sql", dump_stem(name), chrono::Utc::now().format("%Y%m%d-%H%M%S"));
    let path = dir.join(&file_name);
    let out = crate::model::cmd::run_env(
        "sh",
        &["-c", &format!("mysqldump -u '{}' --single-transaction --routines --triggers '{}' > '{}'", user, name, path.display())],
        &env,
        Duration::from_secs(3600),
    )
    .await?;
    if !out.success {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("mysqldump: {}", out.error_text())));
    }
    let size = tokio::fs::metadata(&path).await.map(|m| m.len()).unwrap_or(0);
    Ok(json!({ "ok": true, "file": file_name, "size": size }))
}

/// PostgreSQL operations use the postgres OS user so no stored password is
/// needed, matching how the server was provisioned.
async fn psql(sql: &str) -> Res<String> {
    let out = crate::model::cmd::run("runuser", &["-u", "postgres", "--", "psql", "-Atc", sql], T).await?;
    if out.success {
        Ok(out.stdout)
    } else {
        Err(AppError::new(StatusCode::BAD_GATEWAY, format!("PostgreSQL: {}", out.error_text())))
    }
}

pub async fn create_pg(state: &State, req: CreateDbReq) -> Res<Value> {
    let _ = state;
    let name = req.name.trim().to_string();
    if !valid_db_name(&name) {
        return Err(AppError::bad("invalid database name"));
    }
    let user = req.user.trim().to_string();
    let pw = req.password.replace('\'', "''");
    psql(&format!("CREATE DATABASE \"{name}\";")).await?;
    if !user.is_empty() {
        if !valid_user_name(&user) {
            return Err(AppError::bad("invalid user name"));
        }
        if req.password.len() < 8 {
            return Err(AppError::bad("password must be at least 8 characters"));
        }
        let _ = psql(&format!("CREATE ROLE \"{user}\" LOGIN PASSWORD '{pw}';")).await;
        psql(&format!("GRANT ALL PRIVILEGES ON DATABASE \"{name}\" TO \"{user}\";")).await?;
    }
    Ok(json!({ "ok": true, "name": name }))
}

pub async fn drop_pg(state: &State, name: &str) -> Res<Value> {
    let _ = state;
    if !valid_db_name(name) {
        return Err(AppError::bad("invalid database name"));
    }
    psql(&format!("DROP DATABASE IF EXISTS \"{name}\";")).await?;
    Ok(json!({ "ok": true }))
}

pub async fn backup_pg(state: &State, name: &str) -> Res<Value> {
    if !valid_db_name(name) {
        return Err(AppError::bad("invalid database name"));
    }
    let dir = state.cfg.data_path("backups");
    tokio::fs::create_dir_all(&dir).await?;
    let file_name = format!("{}-{}.sql", dump_stem(name), chrono::Utc::now().format("%Y%m%d-%H%M%S"));
    let path = dir.join(&file_name);
    let out = crate::model::cmd::run(
        "sh",
        &["-c", &format!("runuser -u postgres -- pg_dump --clean --if-exists '{}' > '{}'", name, path.display())],
        Duration::from_secs(3600),
    )
    .await?;
    if !out.success {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(AppError::new(StatusCode::BAD_GATEWAY, format!("pg_dump: {}", out.error_text())));
    }
    let size = tokio::fs::metadata(&path).await.map(|m| m.len()).unwrap_or(0);
    Ok(json!({ "ok": true, "file": file_name, "size": size }))
}

#[derive(Serialize)]
pub struct BackupFile {
    pub name: String,
    pub size: u64,
    pub modified: u64,
}

pub async fn backups(state: &State) -> Res<Vec<BackupFile>> {
    let dir = state.cfg.data_path("backups");
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(&dir).await else {
        return Ok(out);
    };
    while let Ok(Some(entry)) = rd.next_entry().await {
        if let Ok(md) = entry.metadata().await {
            if md.is_file() {
                let modified = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                out.push(BackupFile {
                    name: entry.file_name().to_string_lossy().to_string(),
                    size: md.len(),
                    modified,
                });
            }
        }
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified));
    Ok(out)
}

/// File-name stem of a dump: `$` is legal in a database name but not in a
/// backup name.
pub fn dump_stem(name: &str) -> String {
    name.replace('$', "_")
}

fn sql_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "''"))
}

fn check_password(pw: &str) -> Res<()> {
    if pw.len() < 8 || pw.len() > 128 || pw.chars().any(char::is_control) {
        return Err(AppError::bad("password must be 8-128 characters"));
    }
    Ok(())
}

/// Accounts the panel must never modify: its own admin and system users.
fn check_user(state: &State, engine: &str, user: &str) -> Res<()> {
    let admin = state.cfg.mysql.as_ref().map(|c| c.user.as_str()).unwrap_or("root");
    let reserved = match engine {
        "mysql" => matches!(user, "root" | "mysql" | "mariadb.sys") || user == admin,
        "postgres" => user == "postgres" || user.starts_with("pg_"),
        _ => return Err(AppError::bad("unknown database engine")),
    };
    if !valid_user_name(user) || reserved {
        return Err(AppError::bad("this account cannot be managed here"));
    }
    Ok(())
}

fn valid_db_host(h: &str) -> bool {
    !h.is_empty() && h.len() <= 60 && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '%' | ':' | '-' | '_' | '/'))
}

pub async fn set_user_password(state: &State, engine: &str, user: &str, host: &str, password: &str) -> Res<()> {
    check_user(state, engine, user)?;
    check_password(password)?;
    if engine == "mysql" {
        if !valid_db_host(host) {
            return Err(AppError::bad("invalid host"));
        }
        mysql(state, &format!("ALTER USER '{user}'@'{host}' IDENTIFIED BY {};", sql_str(password))).await?;
    } else {
        psql(&format!("ALTER ROLE \"{user}\" PASSWORD '{}';", password.replace('\'', "''"))).await?;
    }
    Ok(())
}

pub async fn drop_user(state: &State, engine: &str, user: &str, host: &str) -> Res<()> {
    check_user(state, engine, user)?;
    if engine == "mysql" {
        if !valid_db_host(host) {
            return Err(AppError::bad("invalid host"));
        }
        mysql(state, &format!("DROP USER '{user}'@'{host}';")).await?;
    } else {
        psql(&format!("DROP ROLE \"{user}\";")).await?;
    }
    Ok(())
}

pub async fn tables(state: &State, engine: &str, name: &str) -> Res<Vec<Value>> {
    if !valid_db_name(name) {
        return Err(AppError::bad("invalid database name"));
    }
    let (text, sep) = if engine == "mysql" {
        let sql = format!("SELECT table_name, IFNULL(table_rows,0), IFNULL(data_length+index_length,0) FROM information_schema.tables WHERE table_schema='{name}' ORDER BY 3 DESC;");
        (mysql(state, &sql).await?, '\t')
    } else {
        let sql = "SELECT schemaname||'.'||relname, n_live_tup, pg_total_relation_size(relid) FROM pg_stat_user_tables ORDER BY 3 DESC";
        let out = crate::model::cmd::run_ok("runuser", &["-u", "postgres", "--", "psql", "-At", "-d", name, "-c", sql], T).await?;
        (out.stdout, '|')
    };
    Ok(text
        .lines()
        .filter_map(|l| {
            let mut f = l.rsplitn(3, sep);
            let size = f.next()?.parse::<u64>().ok()?;
            let rows = f.next()?.parse::<i64>().ok()?;
            Some(json!({ "name": f.next()?, "rows": rows, "size": size }))
        })
        .collect())
}

/// Load a dump into an existing database. A safety dump is taken first; the
/// import runs as a background job.
pub async fn restore(state: &State, admin: &str, engine: &str, name: &str, file: &str) -> Res<crate::model::jobs::Job> {
    use crate::model::jobs::sq;
    if !valid_db_name(name) {
        return Err(AppError::bad("invalid database name"));
    }
    if !file.ends_with(".sql") {
        return Err(AppError::bad("choose an .sql dump"));
    }
    let path = tokio::fs::canonicalize(crate::model::backup::resolve(state, file)?)
        .await
        .map_err(|_| AppError::new(StatusCode::NOT_FOUND, "backup not found"))?;
    let (safety, import) = match engine {
        "mysql" => {
            let cfg = state.cfg.mysql.as_ref();
            let user = cfg.map(|c| c.user.as_str()).unwrap_or("root");
            let pw = cfg.map(|c| c.password.as_str()).unwrap_or("");
            (backup(state, name).await?, format!("export MYSQL_PWD={}\nmysql -u {} {}", sq(pw), sq(user), sq(name)))
        }
        "postgres" => (
            backup_pg(state, name).await?,
            format!("runuser -u postgres -- psql -q -v ON_ERROR_STOP=1 --single-transaction -d {}", sq(name)),
        ),
        _ => return Err(AppError::bad("unknown database engine")),
    };
    let script = format!(
        "echo {}\n{import} < {} && echo 'Restore finished'",
        sq(&format!("Safety copy of the current data: {}", safety["file"].as_str().unwrap_or(""))),
        sq(&path.to_string_lossy()),
    );
    crate::model::jobs::start(state, "restore", &format!("Restore {name} from {file}"), admin, &script).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_quoting() {
        assert_eq!(sql_str("a'b"), "'a''b'");
        assert_eq!(sql_str("a\\"), "'a\\\\'");
        assert_eq!(dump_stem("a$b"), "a_b");
        assert!(valid_db_host("%") && valid_db_host("10.0.0.0/255.0.0.0") && !valid_db_host("a'b"));
    }
}
