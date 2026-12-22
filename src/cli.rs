//! Command-line interface for RSPanel, mirroring the everyday `bt` commands of
//! aaPanel: account/password recovery, secret entrance management and service
//! control.
//!
//! Invoked as `rspanel <command>` (no arguments still starts the server).
//! The CLI runs as root on the server and talks to the same SQLite database as
//! the panel process; every destructive action is written to the audit log.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::auth;
use crate::config::{self, Config};
use crate::db::Db;

const T: Duration = Duration::from_secs(60);

const HELP: &str = r#"RSPanel command line

Usage: rspanel <command> [arguments]

Service
  start | stop | restart     Control the rspanel systemd service
  status                     Show service state, login URL and accounts
  logs [-n LINES]            Show recent journal entries

Account
  password [USER]            Change a password (prompts twice; USER defaults to admin)
  user list                  List accounts
  user password [USER]       Same as `password`
  user create USER           Create an extra account (prompts for a password)
  user rename OLD NEW        Rename an account
  totp disable [USER]        Disable two-factor authentication (recovery)

Entrance
  entrance show              Print the current secret entrance
  entrance set PATH          Set a new entrance (updates the Nginx vhost too)
  entrance rotate            Generate a new random entrance

Other
  info | default             Configuration, service state and login URL
  version                    Print the panel version
  help                       Show this help

Password input: with a terminal you are prompted twice without echo. For
scripting, pass --password VALUE or set RSPANEL_NEW_PASSWORD. Passwords are
never printed. Changing a password or the entrance restarts the service so
existing sessions are invalidated; add --no-restart to skip that.
"#;

pub async fn run(args: &[String]) -> anyhow::Result<()> {
    let cmd = args[0].as_str();
    let rest = &args[1..];

    match cmd {
        "help" | "--help" | "-h" => {
            println!("{HELP}");
            Ok(())
        }
        "version" | "--version" | "-v" => {
            println!("rspanel {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "start" | "stop" | "restart" => {
            let verb = match cmd {
                "start" => "start",
                "stop" => "stop",
                _ => "restart",
            };
            service_action(verb).await
        }
        "status" | "info" | "default" => show_info(cmd == "info" || cmd == "default").await,
        "logs" => logs(rest).await,
        "password" => password(rest, true).await,
        "user" => user(rest).await,
        "totp" => totp(rest).await,
        "entrance" => entrance(rest).await,
        other => {
            eprintln!("unknown command: {other}\n");
            eprintln!("{HELP}");
            std::process::exit(2);
        }
    }
}

// ---------------------------------------------------------------- helpers

fn flag(args: &[String], name: &str) -> Option<String> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == name {
            return it.next().cloned();
        }
        if let Some(v) = a.strip_prefix(&format!("{name}=")) {
            return Some(v.to_string());
        }
    }
    None
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

/// Positional arguments, skipping `--flag value` pairs. Only flags known to
/// take a value consume the next argument; boolean flags stand alone.
fn positionals(args: &[String]) -> Vec<String> {
    const VALUE_FLAGS: &[&str] = &["--password"];
    let mut out = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
            continue;
        }
        if a.starts_with("--") {
            if VALUE_FLAGS.contains(&a.as_str()) {
                skip = true;
            }
            continue;
        }
        out.push(a.clone());
    }
    out
}

/// `RSPANEL_CONFIG`, then `/etc/rspanel/rspanel.toml`, then `./rspanel.toml`.
fn config_path() -> anyhow::Result<PathBuf> {
    Config::resolve_path().ok_or_else(|| {
        anyhow::anyhow!("no config file found (set RSPANEL_CONFIG=/etc/rspanel/rspanel.toml)")
    })
}

fn load_config() -> anyhow::Result<(PathBuf, Config)> {
    let path = config_path()?;
    let cfg = Config::load_file(&path)?;
    Ok((path, cfg))
}

fn open_db(cfg: &Config) -> anyhow::Result<Db> {
    let path = cfg.data_path("rspanel.sqlite");
    if !path.exists() {
        anyhow::bail!("panel database not found at {}", path.display());
    }
    Db::open(&path).map_err(Into::into)
}

/// Username argument or the single existing user, defaulting to `admin`.
fn target_user(args: &[String], db: &Db) -> anyhow::Result<String> {
    if let Some(u) = positionals(args).first() {
        return Ok(u.clone());
    }
    let users = db.list_users().map_err(|e| anyhow::anyhow!(e.to_string()))?;
    match users.as_slice() {
        [only] => Ok(only.username.clone()),
        [] => anyhow::bail!("no user accounts exist yet; start the panel and create one"),
        _ => anyhow::bail!("several accounts exist — pass the username explicitly"),
    }
}

async fn run_cmd(program: &str, args: &[&str]) -> anyhow::Result<(bool, String, String)> {
    let out = crate::cmd::run(program, args, T).await?;
    Ok((out.success, out.stdout, out.stderr))
}

async fn service_active() -> bool {
    run_cmd("systemctl", &["is-active", "--quiet", "rspanel"])
        .await
        .map(|(ok, _, _)| ok)
        .unwrap_or(false)
}

async fn service_action(verb: &str) -> anyhow::Result<()> {
    let (ok, out, err) = run_cmd("systemctl", &[verb, "rspanel"]).await?;
    if !ok {
        anyhow::bail!(
            "systemctl {verb} rspanel failed: {}",
            if err.trim().is_empty() { out.trim() } else { err.trim() }
        );
    }
    println!("rspanel {verb} succeeded");
    Ok(())
}

/// Restart the panel after a credential/config change unless the caller asked
/// not to. Best effort: if systemd is unavailable we only warn.
async fn restart_after_change(rest: &[String]) {
    if has_flag(rest, "--no-restart") {
        println!("note: --no-restart given; restart the service to apply the change");
        return;
    }
    if !service_active().await {
        println!("note: rspanel service is not running; start it to apply the change");
        return;
    }
    match service_action("restart").await {
        Ok(()) => {}
        Err(e) => eprintln!("warning: could not restart rspanel: {e}"),
    }
}

fn panel_base_url(cfg: &Config) -> String {
    if let Some(u) = cfg.panel_url.as_deref() {
        let trimmed = u.trim_end_matches('/');
        if !trimmed.is_empty() {
            return format!("{trimmed}{}", cfg.entrance_path().unwrap_or_default());
        }
    }
    let scheme = if cfg.tls.is_some() { "https" } else { "http" };
    format!("{scheme}://{}{}", cfg.bind, cfg.entrance_path().unwrap_or_default())
}

/// Read a new password: `--password`, `RSPANEL_NEW_PASSWORD`, or an interactive
/// prompt (twice, no echo). Stdin piping is supported for scripting.
fn read_new_password(args: &[String]) -> anyhow::Result<String> {
    let pw = if let Some(p) = flag(args, "--password") {
        p
    } else if let Ok(p) = std::env::var("RSPANEL_NEW_PASSWORD") {
        p
    } else if std::io::stdin().is_terminal() {
        let first = prompt_password("New password: ")?;
        let second = prompt_password("Repeat password: ")?;
        if first != second {
            anyhow::bail!("passwords do not match");
        }
        first
    } else {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        line.trim_end_matches(['\r', '\n']).to_string()
    };
    auth::validate_password(&pw).map_err(|e| anyhow::anyhow!(e))?;
    Ok(pw)
}

fn prompt_password(prompt: &str) -> anyhow::Result<String> {
    use std::io::{BufRead, BufReader};

    let stdin = std::io::stdin();
    let fd = 0;
    let mut old = std::mem::MaybeUninit::<libc::termios>::uninit();
    let have_termios = unsafe { libc::tcgetattr(fd, old.as_mut_ptr()) } == 0;
    let old = if have_termios {
        Some(unsafe { old.assume_init() })
    } else {
        None
    };
    if let Some(old) = old {
        let mut noecho = old;
        noecho.c_lflag &= !libc::ECHO;
        unsafe { libc::tcsetattr(fd, libc::TCSANOW, &noecho) };
    }
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let res = BufReader::new(stdin.lock()).read_line(&mut line);
    if let Some(old) = old {
        unsafe { libc::tcsetattr(fd, libc::TCSANOW, &old) };
        println!();
    }
    res?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

// ---------------------------------------------------------------- info

async fn show_info(detailed: bool) -> anyhow::Result<()> {
    let (path, cfg) = load_config()?;
    let (_, state, _) = run_cmd("systemctl", &["is-active", "rspanel"]).await?;
    let state = state.trim().to_string();
    let enabled = run_cmd("systemctl", &["is-enabled", "rspanel"])
        .await
        .map(|(_, o, _)| o.trim().to_string())
        .unwrap_or_default();
    let pid = run_cmd("systemctl", &["show", "-p", "MainPID", "--value", "rspanel"])
        .await
        .map(|(_, o, _)| o.trim().to_string())
        .unwrap_or_default();

    let db = open_db(&cfg).ok();
    let users = db
        .as_ref()
        .and_then(|d| d.list_users().ok())
        .unwrap_or_default();

    if detailed {
        println!("RSPanel {}", env!("CARGO_PKG_VERSION"));
        println!("config:   {}", path.display());
        println!("data:     {}", cfg.data_dir);
        println!("binary:   {}", std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default());
    }
    println!("service:  {state}{}{}", if enabled == "enabled" { ", enabled" } else { "" }, if pid.is_empty() || pid == "0" { String::new() } else { format!(" (pid {pid})") });
    println!("bind:     {}", cfg.bind);
    println!(
        "entrance: {}",
        cfg.entrance_path().unwrap_or_else(|| "(none — panel is at /)".into())
    );
    println!("url:      {}", panel_base_url(&cfg));
    for u in &users {
        println!(
            "account:  {} ({})",
            u.username,
            if u.totp_enabled { "TOTP on" } else { "TOTP off" }
        );
    }
    Ok(())
}

async fn logs(args: &[String]) -> anyhow::Result<()> {
    let lines = flag(args, "-n").unwrap_or_else(|| "100".into());
    let lines = lines.parse::<u32>().unwrap_or(100).to_string();
    let n = format!("-n{lines}");
    let (_, out, err) = run_cmd("journalctl", &["-u", "rspanel", &n, "--no-pager"]).await?;
    print!("{out}{err}");
    Ok(())
}

// ---------------------------------------------------------------- account

async fn password(rest: &[String], restart: bool) -> anyhow::Result<()> {
    let (_, cfg) = load_config()?;
    let db = open_db(&cfg)?;
    let username = target_user(rest, &db)?;
    let Some((user, _)) = db.find_user(&username).map_err(|e| anyhow::anyhow!(e.to_string()))? else {
        anyhow::bail!("user '{username}' not found");
    };
    let pw = read_new_password(rest)?;
    let hash = auth::hash_password(&pw)?;
    db.update_password(user.id, &hash).map_err(|e| anyhow::anyhow!(e.to_string()))?;
    db.audit(&username, "password_reset_cli", "").map_err(|e| anyhow::anyhow!(e.to_string()))?;
    println!("password updated for '{username}'");
    if restart {
        restart_after_change(rest).await;
    }
    Ok(())
}

async fn user(rest: &[String]) -> anyhow::Result<()> {
    let sub = rest.first().map(String::as_str).unwrap_or("list");
    let args = if rest.is_empty() { rest } else { &rest[1..] };
    match sub {
        "list" => {
            let (_, cfg) = load_config()?;
            let db = open_db(&cfg)?;
            let users = db.list_users().map_err(|e| anyhow::anyhow!(e.to_string()))?;
            if users.is_empty() {
                println!("no accounts yet");
            }
            for u in users {
                println!("{} (id {}, {})", u.username, u.id, if u.totp_enabled { "TOTP on" } else { "TOTP off" });
            }
            Ok(())
        }
        "password" | "passwd" | "reset" => password(args, true).await,
        "rename" => {
            let pos = positionals(args);
            if pos.len() != 2 {
                anyhow::bail!("usage: rspanel user rename OLD NEW");
            }
            auth::validate_username(&pos[1]).map_err(|e| anyhow::anyhow!(e))?;
            let (_, cfg) = load_config()?;
            let db = open_db(&cfg)?;
            let Some((user, _)) = db.find_user(&pos[0]).map_err(|e| anyhow::anyhow!(e.to_string()))? else {
                anyhow::bail!("user '{}' not found", pos[0]);
            };
            db.rename_user(user.id, &pos[1]).map_err(|e| anyhow::anyhow!(e.to_string()))?;
            db.audit(&pos[1], "user_renamed_cli", &format!("from {}", pos[0])).map_err(|e| anyhow::anyhow!(e.to_string()))?;
            println!("renamed '{}' to '{}'", pos[0], pos[1]);
            Ok(())
        }
        "create" => {
            let pos = positionals(args);
            let username = pos.first().ok_or_else(|| anyhow::anyhow!("usage: rspanel user create USERNAME"))?;
            auth::validate_username(username).map_err(|e| anyhow::anyhow!(e))?;
            let (_, cfg) = load_config()?;
            let db = open_db(&cfg)?;
            if db.find_user(username).map_err(|e| anyhow::anyhow!(e.to_string()))?.is_some() {
                anyhow::bail!("user '{username}' already exists");
            }
            let pw = read_new_password(args)?;
            let hash = auth::hash_password(&pw)?;
            db.create_user(username, &hash).map_err(|e| anyhow::anyhow!(e.to_string()))?;
            db.audit(username, "user_created_cli", "").map_err(|e| anyhow::anyhow!(e.to_string()))?;
            println!("account '{username}' created");
            Ok(())
        }
        other => anyhow::bail!("unknown user command: {other}\n{HELP}"),
    }
}

async fn totp(rest: &[String]) -> anyhow::Result<()> {
    match rest.first().map(String::as_str) {
        Some("disable") => {
            let args = &rest[1..];
            let (_, cfg) = load_config()?;
            let db = open_db(&cfg)?;
            let username = target_user(args, &db)?;
            let Some((user, _)) = db.find_user(&username).map_err(|e| anyhow::anyhow!(e.to_string()))? else {
                anyhow::bail!("user '{username}' not found");
            };
            if !user.totp_enabled {
                println!("TOTP is already disabled for '{username}'");
                return Ok(());
            }
            db.set_totp(user.id, None, false).map_err(|e| anyhow::anyhow!(e.to_string()))?;
            db.audit(&username, "totp_disabled_cli", "").map_err(|e| anyhow::anyhow!(e.to_string()))?;
            println!("TOTP disabled for '{username}'");
            restart_after_change(args).await;
            Ok(())
        }
        _ => anyhow::bail!("usage: rspanel totp disable [USERNAME]"),
    }
}

// ---------------------------------------------------------------- entrance

async fn entrance(rest: &[String]) -> anyhow::Result<()> {
    let sub = rest.first().map(String::as_str).unwrap_or("show");
    let args = if rest.is_empty() { rest } else { &rest[1..] };
    match sub {
        "show" => {
            let (_, cfg) = load_config()?;
            println!("{}", cfg.entrance_path().unwrap_or_else(|| "(none — panel is at /)".into()));
            println!("{}", panel_base_url(&cfg));
            Ok(())
        }
        "set" | "rotate" | "reset" => {
            let new_entrance = if sub == "set" {
                let pos = positionals(args);
                let raw = pos
                    .first()
                    .ok_or_else(|| anyhow::anyhow!("usage: rspanel entrance set PATH"))?;
                config::normalize_entrance(raw).ok_or_else(|| {
                    anyhow::anyhow!(
                        "invalid entrance: use 1-120 URL-safe characters (letters, digits, - _ . /)"
                    )
                })?
            } else {
                config::random_entrance()
            };
            apply_entrance(&new_entrance, args).await?;
            Ok(())
        }
        other => anyhow::bail!("unknown entrance command: {other}\n{HELP}"),
    }
}

/// Write a new entrance into the config file and, when configured, into the
/// Nginx proxy vhost. Nginx is validated before reloading and both files are
/// rolled back if anything fails, so a bad value cannot lock the panel out.
async fn apply_entrance(new_entrance: &str, args: &[String]) -> anyhow::Result<()> {
    let (path, cfg) = load_config()?;
    let old_entrance = cfg.entrance_path().unwrap_or_default();
    if old_entrance == new_entrance {
        println!("entrance is already {new_entrance}");
        return Ok(());
    }
    // Guard against locking yourself out: if the panel is currently behind an
    // entrance and we do not know which Nginx vhost proxies it, changing only
    // the config file would leave the proxy pointing at the old path.
    if !old_entrance.is_empty() && cfg.panel_vhost.is_none() && !has_flag(args, "--force") {
        anyhow::bail!(
            "panel_vhost is not configured, so the Nginx proxy would keep the old entrance {} and the panel would become unreachable. Set panel_vhost in the config, or pass --force to change the config file only.",
            old_entrance
        );
    }

    let cfg_orig = std::fs::read_to_string(&path)?;
    let mut doc: toml_edit::DocumentMut = cfg_orig.parse()?;
    doc["entrance"] = toml_edit::value(new_entrance.to_string());
    let cfg_new = doc.to_string();

    // --- Nginx vhost first, so the reachable URL never disagrees with the file.
    let mut vhost_backup: Option<(PathBuf, String)> = None;
    if let Some(vhost) = cfg.panel_vhost.as_deref() {
        let vpath = PathBuf::from(vhost);
        if !vpath.exists() {
            anyhow::bail!(
                "panel_vhost is set to {} but the file does not exist; fix it first",
                vpath.display()
            );
        }
        let orig = std::fs::read_to_string(&vpath)?;
        if old_entrance.is_empty() || !orig.contains(&old_entrance) {
            anyhow::bail!(
                "{} does not reference the current entrance {}; update the proxy manually",
                vpath.display(),
                old_entrance
            );
        }
        let updated = orig.replace(&old_entrance, new_entrance);
        std::fs::write(&vpath, &updated)?;
        if let Err(e) = nginx_validate_and_reload(&cfg).await {
            std::fs::write(&vpath, &orig)?;
            let _ = nginx_validate_and_reload(&cfg).await;
            return Err(anyhow::anyhow!(
                "nginx rejected the new vhost, nothing changed: {e}"
            ));
        }
        vhost_backup = Some((vpath, orig));
    }

    // --- config file, preserving comments and permissions.
    let write_res = write_preserving_perms(&path, &cfg_new);
    if let Err(e) = write_res {
        if let Some((vpath, orig)) = &vhost_backup {
            let _ = std::fs::write(vpath, orig);
            let _ = nginx_validate_and_reload(&cfg).await;
        }
        return Err(e);
    }

    println!("entrance set to {new_entrance}");
    println!("url: {}", {
        let mut c = cfg.clone();
        c.entrance = Some(new_entrance.to_string());
        panel_base_url(&c)
    });
    restart_after_change(args).await;
    Ok(())
}

fn write_preserving_perms(path: &Path, content: &str) -> anyhow::Result<()> {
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

async fn nginx_validate_and_reload(cfg: &Config) -> anyhow::Result<()> {
    let (bin, conf) = match cfg.hosting.as_ref() {
        Some(h) => (
            h.nginx_bin.clone(),
            Some(h.nginx_conf.clone()),
        ),
        None => (
            std::env::var("RSPANEL_NGINX_BIN").unwrap_or_else(|_| "nginx".into()),
            None,
        ),
    };
    let mut test_args: Vec<String> = vec!["-t".into()];
    if let Some(conf) = &conf {
        test_args.push("-c".into());
        test_args.push(conf.clone());
    }
    let args: Vec<&str> = test_args.iter().map(String::as_str).collect();
    let (ok, out, err) = run_cmd(&bin, &args).await?;
    if !ok {
        anyhow::bail!("{}", format!("{out}{err}").trim());
    }
    let mut reload_args: Vec<String> = vec!["-s".into(), "reload".into()];
    if let Some(conf) = &conf {
        reload_args.push("-c".into());
        reload_args.push(conf.clone());
    }
    let args: Vec<&str> = reload_args.iter().map(String::as_str).collect();
    let (ok, out, err) = run_cmd(&bin, &args).await?;
    if !ok {
        anyhow::bail!("nginx reload failed: {}", format!("{out}{err}").trim());
    }
    Ok(())
}
