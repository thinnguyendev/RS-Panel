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
        // "--all-databases" would be an option for the dump and import tools.
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '$' || c == '.')
}

fn valid_user_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && !name.starts_with('-')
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

/// In a GRANT, "_" matches any character unless it is escaped, so rights on
/// "a_b" would also cover "axb".
fn grant_pattern(name: &str) -> Res<String> {
    Ok(quote_ident(name)?.replace('_', "\\_"))
}

fn mysql_env(pw: &str) -> Vec<(&'static str, &str)> {
    vec![("MYSQL_PWD", pw)]
}

async fn mysql(state: &State, sql: &str) -> Res<String> {
    let cfg = state.cfg.mysql.as_ref();
    let user = cfg.map(|c| c.user.as_str()).unwrap_or("root");
    let password = cfg.map(|c| c.password.as_str()).unwrap_or("");
    let env = mysql_env(password);
    // Through standard input: arguments, and with them new passwords, are
    // visible to every user of the server while the command runs.
    let out = crate::model::cmd::run_env_input("mysql", &["-u", user, "-N", "-B"], &env, sql, T).await?;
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
    let see = crate::model::access::scope(state, "mysql")?;
    let see_user = crate::model::access::scope(state, "dbuser")?;
    if !mysql_available().await {
        return Ok(json!({ "mysql": { "available": false, "databases": [], "error": "mysql client not found" }, "postgres": postgres_summary(state).await }));
    }
    let dbs = match mysql(
        state,
        "SELECT schema_name FROM information_schema.schemata WHERE schema_name NOT IN ('information_schema','performance_schema','mysql','sys','phpmyadmin') ORDER BY schema_name;",
    )
    .await
    {
        Ok(text) => text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && see(l)).collect::<Vec<_>>(),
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
                if see_user(&format!("mysql:{u}")) {
                    users.push(json!({ "user": u, "host": h }));
                }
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
        "postgres": postgres_summary(state).await,
    }))
}

async fn postgres_summary(state: &State) -> Value {
    let (Ok(see), Ok(see_user)) = (crate::model::access::scope(state, "postgres"), crate::model::access::scope(state, "dbuser")) else {
        return json!({ "available": false, "databases": [] });
    };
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
            if let Some((name, size)) = line.trim().rsplit_once('|').filter(|(n, _)| see(n)) {
                dbs.push(json!({ "name": name, "size": size.parse::<u64>().ok() }));
            }
        }
    }
    let users: Vec<Value> = psql("SELECT rolname FROM pg_roles WHERE rolcanlogin AND rolname<>'postgres' ORDER BY 1")
        .await
        .map(|t| t.lines().map(str::trim).filter(|u| see_user(&format!("postgres:{u}"))).map(|u| json!({ "user": u })).collect())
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
        check_password(&req.password)?;
        let pw = req.password.replace('\\', "\\\\").replace('\'', "''");
        let pattern = grant_pattern(&name)?;
        mysql(
            state,
            &format!(
                "CREATE USER IF NOT EXISTS '{user}'@'localhost' IDENTIFIED BY '{pw}'; GRANT ALL PRIVILEGES ON {pattern}.* TO '{user}'@'localhost'; FLUSH PRIVILEGES;"
            ),
        )
        .await?;
    }
    Ok(json!({ "ok": true, "name": name }))
}

pub async fn drop_db(state: &State, name: &str) -> Res<Value> {
    let ident = quote_ident(name)?;
    crate::model::access::require(state, "mysql", name)?;
    mysql(state, &format!("DROP DATABASE IF EXISTS {ident};")).await?;
    state.db.set_owner("mysql", name, None)?;
    Ok(json!({ "ok": true }))
}

/// The two engines by their exact names. Whatever else a request says must not
/// be taken for one of them, because owners are looked up by this name.
fn check_engine(engine: &str) -> Res<()> {
    if matches!(engine, "mysql" | "postgres") { Ok(()) } else { Err(AppError::bad("unknown database engine")) }
}

/// An empty file only root can read, for a dump: its name and path. "a$b" and
/// "a_b" have the same stem, so a file that is already there may belong to
/// somebody else; the next second has a free name.
async fn reserve(state: &State, name: &str) -> Res<(String, std::path::PathBuf)> {
    let dir = state.cfg.data_path("backups");
    tokio::fs::create_dir_all(&dir).await?;
    for _ in 0..8 {
        let file = format!("{}-{}.sql", dump_stem(name), chrono::Utc::now().format("%Y%m%d-%H%M%S"));
        let path = dir.join(&file);
        match tokio::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).await {
            Ok(_) => return Ok((file, path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => tokio::time::sleep(Duration::from_millis(400)).await,
            Err(e) => return Err(e.into()),
        }
    }
    Err(AppError::bad("other backups are being made at this moment; try again"))
}

/// Dump a database to a file under the backup folder and return its path.
pub async fn backup(state: &State, name: &str) -> Res<Value> {
    if !valid_db_name(name) {
        return Err(AppError::bad("invalid database name"));
    }
    crate::model::access::require(state, "mysql", name)?;
    let cfg = state.cfg.mysql.as_ref();
    let user = cfg.map(|c| c.user.as_str()).unwrap_or("root");
    let password = cfg.map(|c| c.password.as_str()).unwrap_or("");
    let env = mysql_env(password);
    let (file_name, path) = reserve(state, name).await?;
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
    if let Some((id, _)) = crate::model::access::owner(state, "mysql", name) {
        state.db.set_owner("backup", &file_name, Some(id))?;
    }
    let size = tokio::fs::metadata(&path).await.map_or(0, |m| m.len());
    Ok(json!({ "ok": true, "file": file_name, "size": size }))
}

/// PostgreSQL operations use the postgres OS user so no stored password is
/// needed, matching how the server was provisioned.
async fn psql(sql: &str) -> Res<String> {
    let out = crate::model::cmd::run_input("runuser", &["-u", "postgres", "--", "psql", "-X", "-q", "-At", "-v", "ON_ERROR_STOP=1", "-f", "-"], sql, T).await?;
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
        check_password(&req.password)?;
        let _ = psql(&format!("CREATE ROLE \"{user}\" LOGIN PASSWORD '{pw}';")).await;
        psql(&format!("GRANT ALL PRIVILEGES ON DATABASE \"{name}\" TO \"{user}\";")).await?;
    }
    Ok(json!({ "ok": true, "name": name }))
}

pub async fn drop_pg(state: &State, name: &str) -> Res<Value> {
    if !valid_db_name(name) {
        return Err(AppError::bad("invalid database name"));
    }
    crate::model::access::require(state, "postgres", name)?;
    psql(&format!("DROP DATABASE IF EXISTS \"{name}\";")).await?;
    state.db.set_owner("postgres", name, None)?;
    Ok(json!({ "ok": true }))
}

pub async fn backup_pg(state: &State, name: &str) -> Res<Value> {
    if !valid_db_name(name) {
        return Err(AppError::bad("invalid database name"));
    }
    crate::model::access::require(state, "postgres", name)?;
    let (file_name, path) = reserve(state, name).await?;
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
    if let Some((id, _)) = crate::model::access::owner(state, "postgres", name) {
        state.db.set_owner("backup", &file_name, Some(id))?;
    }
    let size = tokio::fs::metadata(&path).await.map_or(0, |m| m.len());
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
    let see = crate::model::access::scope(state, "backup")?;
    let Ok(mut rd) = tokio::fs::read_dir(&dir).await else {
        return Ok(out);
    };
    while let Ok(Some(entry)) = rd.next_entry().await {
        if let Ok(md) = entry.metadata().await {
            if md.is_file() && see(&entry.file_name().to_string_lossy()) {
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
    crate::model::access::require(state, "dbuser", &format!("{engine}:{user}"))?;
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
        state.db.set_owner("dbuser", &format!("mysql:{user}"), None)?;
    } else {
        psql(&format!("DROP ROLE \"{user}\";")).await?;
        state.db.set_owner("dbuser", &format!("postgres:{user}"), None)?;
    }
    Ok(())
}

pub async fn tables(state: &State, engine: &str, name: &str) -> Res<Vec<Value>> {
    check_engine(engine)?;
    crate::model::access::require(state, engine, name)?;
    if !valid_db_name(name) {
        return Err(AppError::bad("invalid database name"));
    }
    let (text, sep) = if engine == "mysql" {
        let sql = format!("SELECT table_name, IFNULL(table_rows,0), IFNULL(data_length+index_length,0) FROM information_schema.tables WHERE table_schema='{name}' ORDER BY 3 DESC;");
        (mysql(state, &sql).await?, '\t')
    } else {
        // The owner of the database may have made functions and operators of its
        // own; as a superuser only the built-in ones may be found.
        let sql = "SET search_path = pg_catalog; SELECT schemaname||'.'||relname, n_live_tup, pg_total_relation_size(relid) FROM pg_stat_user_tables ORDER BY 3 DESC";
        let out = crate::model::cmd::run_ok("runuser", &["-u", "postgres", "--", "psql", "-X", "-q", "-At", "-d", name, "-c", sql], T).await?;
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
    check_engine(engine)?;
    crate::model::access::require(state, engine, name)?;
    if !valid_db_name(name) {
        return Err(AppError::bad("invalid database name"));
    }
    if !file.ends_with(".sql") {
        return Err(AppError::bad("choose an .sql dump"));
    }
    let path = tokio::fs::canonicalize(crate::model::backup::resolve(state, file)?)
        .await
        .map_err(|_| AppError::new(StatusCode::NOT_FOUND, "backup not found"))?;
    let owner = crate::model::access::owner(state, engine, name).map(|o| o.0);
    if let (Some(id), "mysql") = (owner, engine) {
        let ids = crate::model::isolate::ensure_user(state, id).await?;
        return restore_mysql(state, admin, name, file, &path, ids, false).await;
    }
    let foreign = crate::model::backup::foreign(state, file);
    if engine == "postgres" && (owner.is_some() || foreign) {
        // psql can run commands on the server, so a dump is only trusted from
        // administrators.
        return Err(AppError::bad("PostgreSQL dumps for or from a sub account can only be restored from the command line"));
    }
    let (safety, import) = match engine {
        // A dump of the administrators may name other users, as the owners of
        // views and routines; one that came from a sub account may not.
        "mysql" => return restore_mysql(state, admin, name, file, &path, NOBODY, !foreign).await,
        "postgres" => (
            backup_pg(state, name).await?,
            format!("runuser -u postgres -- psql -X -q -v ON_ERROR_STOP=1 --single-transaction -d {}", sq(name)),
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

const NOBODY: (u32, u32) = (65534, 65534);

/// A dump may contain anything, and the client itself can start programs. So
/// it runs without root, with a temporary MySQL user. That user reaches only
/// this database, unless the dump is `trusted`.
async fn restore_mysql(state: &State, admin: &str, name: &str, file: &str, path: &std::path::Path, (uid, gid): (u32, u32), trusted: bool) -> Res<crate::model::jobs::Job> {
    use crate::model::jobs::sq;
    use rand::RngCore;
    let safety = backup(state, name).await?;
    let mut raw = [0u8; 20];
    rand::thread_rng().fill_bytes(&mut raw);
    let (user, pw) = (format!("rsp_tmp_{}", hex::encode(&raw[..5])), hex::encode(&raw[5..]));
    mysql(state, &format!("CREATE USER '{user}'@'localhost' IDENTIFIED BY '{pw}'; GRANT ALL PRIVILEGES ON {} TO '{user}'@'localhost'; FLUSH PRIVILEGES;", if trusted { "*.*".into() } else { format!("{}.*", grant_pattern(name)?) })).await?;
    let cfg = state.cfg.mysql.as_ref();
    let (root, root_pw) = (cfg.map_or("root", |c| c.user.as_str()), cfg.map_or("", |c| c.password.as_str()));
    let script = format!(
        "echo {note}\ndrop_user() {{ MYSQL_PWD={rpw} mysql -u {root} -e {drop}; }}\ntrap drop_user EXIT\ntrap 'exit 1' TERM INT\nMYSQL_PWD={pw} HOME=/nonexistent setpriv --reuid={uid} --regid={gid} --clear-groups --no-new-privs mysql --local-infile=0 -u {user} {db} < {file} && echo 'Restore finished'",
        note = sq(&format!("Safety copy of the current data: {}", safety["file"].as_str().unwrap_or(""))),
        db = sq(name),
        file = sq(&path.to_string_lossy()),
        rpw = sq(root_pw),
        root = sq(root),
        drop = sq(&format!("DROP USER IF EXISTS '{user}'@'localhost'")),
    );
    let job = crate::model::jobs::start(state, "restore", &format!("Restore {name} from {file}"), admin, &script).await;
    if job.is_err() {
        let _ = mysql(state, &format!("DROP USER IF EXISTS '{user}'@'localhost';")).await;
    }
    job
}

/// A database a sub account asks for: neither it nor its user may exist yet.
pub async fn create_new(state: &State, engine: &str, req: CreateDbReq) -> Res<Value> {
    let (name, user) = (req.name.trim().to_string(), req.user.trim().to_string());
    if !valid_db_name(&name) || matches!(name.as_str(), "mysql" | "sys" | "information_schema" | "performance_schema" | "phpmyadmin" | "postgres" | "template0" | "template1") {
        return Err(AppError::bad("invalid database name"));
    }
    if !valid_user_name(&user) || user.starts_with("rsp_tmp_") {
        return Err(AppError::bad("enter a user name for the database: letters, digits, dots, dashes or underscores"));
    }
    check_password(&req.password)?;
    // Looking whether the name is free and taking it is one step: two accounts
    // that ask at the same moment must not end up with the same database.
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    let sql = |a: &str, b: &str| format!("SELECT (SELECT COUNT(*) FROM {a}) + (SELECT COUNT(*) FROM {b});");
    let count = match engine {
        "mysql" => mysql(state, &sql(&format!("information_schema.schemata WHERE schema_name='{name}'"), &format!("mysql.user WHERE user='{user}'"))).await?,
        "postgres" => psql(&sql(&format!("pg_database WHERE datname='{name}'"), &format!("pg_roles WHERE rolname='{user}'"))).await?,
        _ => return Err(AppError::bad("unknown database engine")),
    };
    if count.trim() != "0" {
        return Err(AppError::bad("this database or user name is already taken on the server"));
    }
    if engine == "mysql" { create(state, req).await? } else { create_pg(state, req).await? };
    if engine == "postgres" {
        // Otherwise the users of other accounts could connect to it.
        psql(&format!("REVOKE CONNECT ON DATABASE \"{name}\" FROM PUBLIC;")).await?;
    }
    crate::model::access::claim(state, engine, &name)?;
    crate::model::access::claim(state, "dbuser", &format!("{engine}:{user}"))?;
    Ok(json!({ "ok": true, "name": name }))
}

/// Database users that have rights on this database and on no other.
pub async fn users_of(state: &State, engine: &str, name: &str) -> Vec<String> {
    let text = match engine {
        "mysql" => mysql(state, &format!("SELECT User FROM mysql.db GROUP BY User HAVING COUNT(DISTINCT Db)=1 AND REPLACE(MIN(Db),'\\\\_','_')={};", sql_str(name))).await,
        _ => return vec![],
    };
    text.map(|t| t.lines().map(|l| l.trim().to_string()).filter(|u| check_user(state, engine, u).is_ok()).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_quoting() {
        assert_eq!(sql_str("a'b"), "'a''b'");
        assert_eq!(sql_str("a\\"), "'a\\\\'");
        assert_eq!(dump_stem("a$b"), "a_b");
        assert!(check_engine("mysql").is_ok() && check_engine("postgres").is_ok());
        assert!(check_engine("pg").is_err() && check_engine("MySQL").is_err() && check_engine("").is_err());
        assert!(valid_db_name("shop-1") && !valid_db_name("--all-databases") && !valid_user_name("-x"));
        assert_eq!(grant_pattern("a_b").unwrap(), "`a\\_b`");
        assert!(valid_db_host("%") && valid_db_host("10.0.0.0/255.0.0.0") && !valid_db_host("a'b"));
    }
}
