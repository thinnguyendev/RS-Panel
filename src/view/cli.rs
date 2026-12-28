//! Command-line interface for RSPanel, mirroring the everyday `bt` commands of
//! aaPanel: account/password recovery, secret entrance management and service
//! control.
//!
//! This is a *view*: it parses arguments, prompts for input and prints results.
//! All use-cases live in `crate::presenter` so the HTTP API and the CLI share
//! exactly the same behaviour.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use crate::model::config::Config;
use crate::model::db::Db;
use crate::presenter::{accounts, entrance as entrance_uc, service};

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
  totp disable [USER]        Turn two-step sign-in off, app and email (recovery)

Server
  setup                      Install what the panel itself needs, and look after logs

Sign-in protection
  protect on|off             Fail2Ban for SSH, the panel and repeat offenders
  waf block|watch|off        Website protection for every website, also new ones
  default-page on|off        Answer domains without a website with a neutral page
  captcha show               Print the captcha in use
  captcha off                Turn the captcha off (recovery; works at once)
  restart                    Also clears addresses blocked after failed sign-ins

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
            service::panel_action(verb).await?;
            println!("rspanel {verb} succeeded");
            Ok(())
        }
        "status" | "info" | "default" => show_info(cmd == "info" || cmd == "default").await,
        "logs" => logs(rest).await,
        "password" => password(rest).await,
        "user" => user(rest).await,
        "totp" => totp(rest).await,
        "setup" => setup(rest).await,
        "protect" => protect(rest).await,
        "waf" => website_protection(rest).await,
        "default-page" => default_page(rest).await,
        "captcha" => captcha(rest),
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
fn load_config() -> anyhow::Result<(PathBuf, Config)> {
    let path = Config::resolve_path().ok_or_else(|| {
        anyhow::anyhow!("no config file found (set RSPANEL_CONFIG=/etc/rspanel/rspanel.toml)")
    })?;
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

/// Username argument or the single existing user.
fn target_user(args: &[String], db: &Db) -> anyhow::Result<String> {
    if let Some(u) = positionals(args).first() {
        return Ok(u.clone());
    }
    let users = accounts::list(db)?;
    match users.as_slice() {
        [only] => Ok(only.username.clone()),
        [] => anyhow::bail!("no user accounts exist yet; start the panel and create one"),
        _ => anyhow::bail!("several accounts exist — pass the username explicitly"),
    }
}

/// Restart the panel after a credential/config change unless the caller asked
/// not to. Best effort: if systemd is unavailable we only warn.
async fn restart_after_change(rest: &[String]) {
    if has_flag(rest, "--no-restart") {
        println!("note: --no-restart given; restart the service to apply the change");
        return;
    }
    if !service::unit_active().await {
        println!("note: rspanel service is not running; start it to apply the change");
        return;
    }
    match service::panel_action("restart").await {
        Ok(()) => println!("rspanel restarted"),
        Err(e) => eprintln!("warning: could not restart rspanel: {e}"),
    }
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
    accounts::validate_password(&pw)?;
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
    let state = crate::model::cmd::run("systemctl", &["is-active", "rspanel"], crate::model::cmd::T)
        .await
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_else(|_| "unknown".into());
    let enabled = crate::model::cmd::run("systemctl", &["is-enabled", "rspanel"], crate::model::cmd::T)
        .await
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default();
    let pid = crate::model::cmd::run(
        "systemctl",
        &["show", "-p", "MainPID", "--value", "rspanel"],
        crate::model::cmd::T,
    )
    .await
    .map(|o| o.stdout.trim().to_string())
    .unwrap_or_default();

    if detailed {
        println!("RSPanel {}", env!("CARGO_PKG_VERSION"));
        println!("config:   {}", path.display());
        println!("data:     {}", cfg.data_dir);
        println!("binary:   {}", std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default());
    }
    println!(
        "service:  {state}{}{}",
        if enabled == "enabled" { ", enabled" } else { "" },
        if pid.is_empty() || pid == "0" {
            String::new()
        } else {
            format!(" (pid {pid})")
        }
    );
    println!("bind:     {}", cfg.bind);
    println!(
        "entrance: {}",
        cfg.entrance_path().unwrap_or_else(|| "(none — panel is at /)".into())
    );
    println!("url:      {}", entrance_uc::panel_url(&cfg));
    if let Ok(db) = open_db(&cfg) {
        for u in accounts::list(&db)? {
            println!(
                "account:  {} ({})",
                u.username,
                if u.totp_enabled { "TOTP on" } else { "TOTP off" }
            );
        }
    }
    Ok(())
}

async fn logs(args: &[String]) -> anyhow::Result<()> {
    let lines = flag(args, "-n")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(100);
    print!("{}", service::panel_logs(lines).await?);
    Ok(())
}

// ---------------------------------------------------------------- account

async fn password(rest: &[String]) -> anyhow::Result<()> {
    let (_, cfg) = load_config()?;
    let db = open_db(&cfg)?;
    let username = target_user(rest, &db)?;
    let pw = read_new_password(rest)?;
    accounts::reset_password(&db, &username, &pw)?;
    db.audit(&username, "password_reset_cli", "")?;
    println!("password updated for '{username}'");
    restart_after_change(rest).await;
    Ok(())
}

async fn user(rest: &[String]) -> anyhow::Result<()> {
    let sub = rest.first().map(String::as_str).unwrap_or("list");
    let args = if rest.is_empty() { rest } else { &rest[1..] };
    match sub {
        "list" => {
            let (_, cfg) = load_config()?;
            let db = open_db(&cfg)?;
            let users = accounts::list(&db)?;
            if users.is_empty() {
                println!("no accounts yet");
            }
            for u in users {
                println!(
                    "{} (id {}, {})",
                    u.username,
                    u.id,
                    if u.totp_enabled { "TOTP on" } else { "TOTP off" }
                );
            }
            Ok(())
        }
        "password" | "passwd" | "reset" => password(args).await,
        "rename" => {
            let pos = positionals(args);
            if pos.len() != 2 {
                anyhow::bail!("usage: rspanel user rename OLD NEW");
            }
            let (_, cfg) = load_config()?;
            let db = open_db(&cfg)?;
            accounts::rename(&db, &pos[0], &pos[1])?;
            db.audit(&pos[1], "user_renamed_cli", &format!("from {}", pos[0]))?;
            println!("renamed '{}' to '{}'", pos[0], pos[1]);
            Ok(())
        }
        "create" => {
            let pos = positionals(args);
            let username = pos
                .first()
                .ok_or_else(|| anyhow::anyhow!("usage: rspanel user create USERNAME"))?;
            let (_, cfg) = load_config()?;
            let db = open_db(&cfg)?;
            let pw = read_new_password(args)?;
            accounts::create(&db, username, &pw)?;
            db.audit(username, "user_created_cli", "")?;
            println!("account '{username}' created");
            Ok(())
        }
        other => anyhow::bail!("unknown user command: {other}\n{HELP}"),
    }
}

async fn default_page(rest: &[String]) -> anyhow::Result<()> {
    let on = match rest.first().map(String::as_str) {
        Some("on") => true,
        Some("off") => false,
        _ => anyhow::bail!("usage: rspanel default-page on|off"),
    };
    let _ = rustls::crypto::ring::default_provider().install_default();
    let state = crate::model::config::AppState::new(load_config()?.1).await?;
    crate::model::pages::set_default(&state, on).await?;
    println!("default page is {}", if on { "on" } else { "off" });
    Ok(())
}

async fn website_protection(rest: &[String]) -> anyhow::Result<()> {
    use crate::model::waf::{set_all, Mode};
    let mode = match rest.first().map(String::as_str) {
        Some("block") => Mode::Block,
        Some("watch") => Mode::Watch,
        Some("off") => Mode::Off,
        _ => anyhow::bail!("usage: rspanel waf block|watch|off"),
    };
    let _ = rustls::crypto::ring::default_provider().install_default();
    let state = crate::model::config::AppState::new(load_config()?.1).await?;
    let n = set_all(&state, mode).await?;
    state.db.audit("cli", "website_protection", &rest[0])?;
    println!("website protection is set to {} for {n} websites and for new ones", rest[0]);
    Ok(())
}

/// The jails every server should have; the rest is chosen in the panel.
async fn protect(rest: &[String]) -> anyhow::Result<()> {
    use crate::model::shield;
    let on = match rest.first().map(String::as_str) {
        Some("on") => true,
        Some("off") => false,
        _ => anyhow::bail!("usage: rspanel protect on|off"),
    };
    let _ = rustls::crypto::ring::default_provider().install_default();
    let state = crate::model::config::AppState::new(load_config()?.1).await?;
    let old = shield::load(&state);
    let mut s = shield::Shield { panel: on, repeat: on, ..old.clone() };
    if !on {
        (s.ssh, s.web, s.wordpress, s.waf) = (false, false, false, false);
    } else if shield::view(&state).await?["ssh_elsewhere"] == false {
        s.ssh = true;
    }
    shield::save(&state, s).await?;
    state.db.audit("cli", "attack_protection", if on { "on" } else { "off" })?;
    println!("protection against password guessing is {}", if on { "on" } else { "off" });
    Ok(())
}

/// The running panel picks the change up within a few seconds.
fn captcha(rest: &[String]) -> anyhow::Result<()> {
    use crate::model::guard::{Policy, Provider};
    let (_, cfg) = load_config()?;
    let db = open_db(&cfg)?;
    let mut p = Policy::load(&db);
    match rest.first().map(String::as_str) {
        Some("show") => println!("captcha: {}", serde_json::to_value(p.captcha)?.as_str().unwrap_or("off")),
        Some("off") => {
            p.captcha = Provider::Off;
            p.save(&db)?;
            db.audit("cli", "captcha_off_cli", "")?;
            println!("captcha is off");
        }
        _ => anyhow::bail!("usage: rspanel captcha show|off"),
    }
    Ok(())
}

/// Everything the panel cannot work without. Safe to run again.
async fn setup(rest: &[String]) -> anyhow::Result<()> {
    let (_, cfg) = load_config()?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let state = crate::model::config::AppState::new(cfg).await?;
    let script = crate::model::upkeep::core_script(&state);
    let done = tokio::process::Command::new("/bin/sh").arg("-c").arg(&script).env("HOME", "/root").status().await?;
    // Logs of a server that somebody else set up are left as they are.
    if !rest.iter().any(|a| a == "--keep-logs") && crate::model::upkeep::first_run(&state)? {
        crate::model::upkeep::apply(&state).await?;
        println!("Logs are looked after: see Logs, Care in the panel");
    }
    let missing: Vec<&str> = crate::model::upkeep::core(&state).into_iter().filter(|c| !c.ok).map(|c| c.name).collect();
    anyhow::ensure!(missing.is_empty() && done.success(), "still missing: {}", missing.join(", "));
    println!("Everything the panel needs is installed");
    Ok(())
}

async fn totp(rest: &[String]) -> anyhow::Result<()> {
    match rest.first().map(String::as_str) {
        Some("disable") => {
            let args = &rest[1..];
            let (_, cfg) = load_config()?;
            let db = open_db(&cfg)?;
            let username = target_user(args, &db)?;
            let Some((user, _)) = db.find_user(&username)? else {
                anyhow::bail!("user '{username}' not found");
            };
            if !user.totp_enabled && !db.second(user.id)?.email_on {
                println!("Two-step sign-in is already off for '{username}'");
                return Ok(());
            }
            accounts::force_disable_second(&db, &username)?;
            db.audit(&username, "totp_disabled_cli", "")?;
            println!("Two-step sign-in (app and email) is off for '{username}'");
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
            println!(
                "{}",
                cfg.entrance_path().unwrap_or_else(|| "(none — panel is at /)".into())
            );
            println!("{}", entrance_uc::panel_url(&cfg));
            Ok(())
        }
        "set" | "rotate" | "reset" => {
            let new_entrance = if sub == "set" {
                let pos = positionals(args);
                let raw = pos
                    .first()
                    .ok_or_else(|| anyhow::anyhow!("usage: rspanel entrance set PATH"))?;
                entrance_uc::normalize(raw)?
            } else {
                crate::model::config::random_entrance()
            };
            let (path, cfg) = load_config()?;
            if cfg.entrance_path().as_deref() == Some(new_entrance.as_str()) {
                println!("entrance is already {new_entrance}");
                return Ok(());
            }
            let applied = entrance_uc::apply(&path, &cfg, &new_entrance, has_flag(args, "--force")).await?;
            println!("entrance set to {}", applied.entrance);
            println!("url: {}", applied.url);
            restart_after_change(args).await;
            Ok(())
        }
        other => anyhow::bail!("unknown entrance command: {other}\n{HELP}"),
    }
}
