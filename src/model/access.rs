//! Who may see what. Sub accounts own resources (`owners` table); everything
//! else belongs to the administrators.
//!
//! The router puts every API request into the scope of an [`Actor`], and the
//! functions that list or open resources ask [`visible`]. Outside a request
//! (background tasks, the CLI) there is no actor and nothing is hidden.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::http::{Method, StatusCode};

use crate::model::config::State;
use crate::model::db::Account;
use crate::model::err::{AppError, Res};

#[derive(Clone)]
pub enum Actor {
    /// Sees everything except what belongs to a private account.
    Admin,
    /// Sees only what belongs to this account.
    Sub(Arc<Account>),
}

tokio::task_local! {
    pub static ACTOR: Actor;
}

/// Permissions an administrator can give, with the label shown in the UI.
pub const PERMS: &[(&str, &str, &str)] = &[
    ("sites.view", "Websites", "View sites, traffic and logs"),
    ("sites.create", "Websites", "Create sites"),
    ("sites.edit", "Websites", "Change settings, domains and state"),
    ("sites.ssl", "Websites", "Manage certificates"),
    ("sites.delete", "Websites", "Delete sites"),
    ("files.view", "Files", "Browse and download"),
    ("files.edit", "Files", "Upload, edit and delete"),
    ("ftp.manage", "Files", "Manage FTP accounts"),
    ("db.view", "Databases", "View databases and tables"),
    ("db.create", "Databases", "Create databases and change their passwords"),
    ("db.restore", "Databases", "Import and restore"),
    ("db.delete", "Databases", "Delete databases"),
    ("docker.view", "Docker", "View containers, usage and logs"),
    ("docker.control", "Docker", "Start, stop and restart"),
    ("backups.view", "Backups", "List and download"),
    ("backups.create", "Backups", "Create, schedule and delete"),
    ("backups.restore", "Backups", "Restore website files"),
];
/// Kinds that can be limited in number.
pub const LIMITS: &[&str] = &["site", "database", "ftp", "backup"];
/// Kinds that can be handed from one account to another.
pub const KINDS: &[&str] = &["site", "mysql", "postgres", "app", "container", "ftp"];

pub fn actor() -> Option<Actor> {
    ACTOR.try_with(Clone::clone).ok()
}

pub fn sub() -> Option<Arc<Account>> {
    match actor() {
        Some(Actor::Sub(a)) => Some(a),
        _ => None,
    }
}

fn allowed(who: &Option<Actor>, owner: Option<(i64, bool)>) -> bool {
    match who {
        None => true,
        Some(Actor::Admin) => !owner.is_some_and(|(_, private)| private),
        Some(Actor::Sub(a)) => owner.is_some_and(|(id, _)| id == a.id),
    }
}

/// A filter for a whole list. Fails closed when the owners cannot be read.
pub fn scope(state: &State, kind: &str) -> Res<impl Fn(&str) -> bool> {
    let who = actor();
    let owners = if who.is_some() { state.db.owners(kind)? } else { Default::default() };
    Ok(move |name: &str| allowed(&who, owners.get(name).copied()))
}

pub fn visible(state: &State, kind: &str, name: &str) -> bool {
    actor().is_none() || scope(state, kind).is_ok_and(|see| see(name))
}

pub fn require(state: &State, kind: &str, name: &str) -> Res<()> {
    if visible(state, kind, name) {
        return Ok(());
    }
    Err(missing())
}

fn missing() -> AppError {
    AppError::new(StatusCode::NOT_FOUND, "not found, or it belongs to another account")
}

pub fn owner(state: &State, kind: &str, name: &str) -> Option<(i64, bool)> {
    state.db.owners(kind).ok()?.get(name).copied()
}

/// Record what a sub account just created as its own.
pub fn claim(state: &State, kind: &str, name: &str) -> Res<()> {
    match sub() {
        Some(a) => state.db.set_owner(kind, name, Some(a.id)),
        None => Ok(()),
    }
}

/// Rows written on behalf of a user, such as jobs and the activity log.
pub fn user_scope(state: &State) -> Res<impl Fn(&str) -> bool> {
    let who = actor();
    let hidden: Vec<String> = match who {
        Some(Actor::Admin) => state.db.accounts()?.into_iter().filter(|a| a.private).map(|a| a.username).collect(),
        _ => vec![],
    };
    Ok(move |user: &str| match &who {
        None => true,
        Some(Actor::Admin) => !hidden.iter().any(|h| h == user),
        Some(Actor::Sub(a)) => a.username == user,
    })
}

/// Same rule for things that carry an account id (0 = administrators).
pub fn id_visible(state: &State, id: i64) -> bool {
    let owner = if id == 0 { None } else { state.db.account(id).ok().flatten().map(|a| (id, a.private)) };
    if id != 0 && owner.is_none() {
        return matches!(actor(), None | Some(Actor::Admin));
    }
    allowed(&actor(), owner)
}

/// Document roots that administrators may not open.
pub fn private_roots(state: &State) -> Res<Vec<PathBuf>> {
    if !matches!(actor(), Some(Actor::Admin)) {
        return Ok(vec![]);
    }
    let owners = state.db.owners("site")?;
    let mut out: Vec<PathBuf> = Vec::new();
    if owners.values().any(|o| o.1) {
        for s in crate::model::hosting::all_sites(state)? {
            if owners.get(&s.name).is_some_and(|o| o.1) {
                let p = PathBuf::from(&s.root);
                out.push(p.canonicalize().unwrap_or(p));
            }
        }
    }
    for (name, (_, private)) in state.db.owners("app")? {
        if private {
            let p = Path::new(&state.cfg.apps_dir).join(name);
            out.push(p.canonicalize().unwrap_or(p));
        }
    }
    if out.is_empty() && !state.db.accounts()?.iter().any(|a| a.private) {
        return Ok(out);
    }
    // Backups and uploads of private accounts live among the panel's own data.
    let data = PathBuf::from(&state.cfg.data_dir);
    out.push(data.canonicalize().unwrap_or(data));
    Ok(out)
}

/// The resource an API path points at, below `/api` or `/api/my`.
pub fn resource<'a>(seg: &[&'a str]) -> Option<(&'static str, &'a str)> {
    Some(match seg {
        ["sites", "sync"] => return None,
        ["sites", "logs", n] => ("site", n),
        ["sites" | "wordpress", n, ..] => ("site", n),
        ["databases" | "db", "mysql", n, ..] => ("mysql", n),
        ["databases" | "db", "postgres", n, ..] => ("postgres", n),
        // Any other engine: nobody owns it, so sub accounts are refused.
        ["databases" | "db", _, n, ..] if *n != "backups" => ("unknown", n),
        ["apps", n, ..] => ("app", n),
        ["docker", "containers", id, ..] => ("container-id", id),
        ["ftp", n, ..] => ("ftp", n),
        ["backups", n, ..] => ("backup", n),
        _ => return None,
    })
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Refuse a request for a resource the current actor may not see.
pub async fn check_path(state: &State, path: &str) -> Res<()> {
    let seg: Vec<String> = path.split('/').filter(|s| !s.is_empty()).map(decode).collect();
    let refs: Vec<&str> = seg.iter().map(String::as_str).collect();
    match resource(&refs) {
        None => Ok(()),
        // Listing applies the filter; an id or a name must be in the result.
        Some(("container-id", id)) => {
            if matches!(actor(), Some(Actor::Admin)) && state.db.owners("container")?.is_empty() && state.db.owners("app")?.is_empty() {
                return Ok(());
            }
            let found = crate::model::docker::list_containers(state).await?;
            // Docker also accepts shortened ids, so compare both ways.
            if found.iter().any(|c| c.name == id || (id.len() >= 12 && (id.starts_with(&c.id) || c.id.starts_with(id)))) {
                Ok(())
            } else {
                Err(missing())
            }
        }
        Some((kind, name)) => {
            let name = if kind == "site" { name.trim().to_lowercase() } else { name.to_string() };
            require(state, kind, &name)
        }
    }
}

/// Permission needed for a route below `/api/my`. `Some("")` only needs a
/// session; `None` is refused, so a route that is not listed here is closed.
pub fn needs(method: &Method, route: &str) -> Option<&'static str> {
    let read = *method == Method::GET;
    Some(match (method.as_str(), route) {
        (_, "/health" | "/auth/me" | "/auth/password" | "/auth/totp/setup" | "/auth/totp/enable" | "/auth/totp/disable" | "/auth/second" | "/auth/second/send" | "/auth/email/setup" | "/auth/email/enable" | "/auth/email/disable" | "/auth/recovery") => "",
        (_, "/auth/passkeys" | "/auth/passkeys/start" | "/auth/passkeys/{id}") => "",
        ("GET", "/audit" | "/jobs" | "/jobs/{id}" | "/php-versions" | "/prefs" | "/timezones") => "",
        ("POST", "/release") => "",
        ("GET", "/sites" | "/sites-traffic" | "/sites/{name}" | "/sites/logs/{name}" | "/sites/{name}/traffic") => "sites.view",
        ("POST", "/sites") => "sites.create",
        ("PUT", "/sites/{name}" | "/sites/{name}/state" | "/sites/{name}/aliases") => "sites.edit",
        ("DELETE", "/sites/{name}") => "sites.delete",
        ("POST", "/sites/{name}/ssl/issue" | "/sites/{name}/ssl/test" | "/sites/{name}/ssl/cert" | "/sites/{name}/ssl/self") => "sites.ssl",
        ("POST", "/sites/{name}/backup") => "backups.create",
        ("POST", "/sites/{name}/restore") => "backups.restore",
        ("GET", "/files/list" | "/files/tree" | "/files/read" | "/files/download") => "files.view",
        (_, "/files/write" | "/files/mkdir" | "/files/delete" | "/files/rename" | "/files/chmod" | "/files/copy" | "/files/upload" | "/files/archive" | "/files/extract") if !read => "files.edit",
        ("GET" | "POST", "/files/fetch") | ("DELETE", "/files/fetch/{id}") => "files.edit",
        (_, "/ftp" | "/ftp/{login}" | "/ftp/{login}/password") => "ftp.manage",
        ("GET", "/databases" | "/db/{engine}/{name}/tables") => "db.view",
        ("POST", "/databases/{engine}") | ("PUT", "/db-users/{engine}") => "db.create",
        ("DELETE", "/databases/mysql/{name}" | "/databases/postgres/{name}") => "db.delete",
        ("POST", "/databases/mysql/{name}/backup" | "/databases/postgres/{name}/backup") => "backups.create",
        ("POST", "/db/{engine}/{name}/restore" | "/backup-upload") => "db.restore",
        ("GET", "/docker/containers" | "/docker/containers/{id}/logs" | "/docker/containers/{id}/stats" | "/apps") => "docker.view",
        ("POST", "/docker/containers/{id}/action/{action}" | "/apps/{name}/action") => "docker.control",
        ("GET", "/backups" | "/backups/{name}" | "/backup-plans" | "/drive") => "backups.view",
        ("DELETE", "/backups/{name}" | "/backup-plans/{id}" | "/drive") => "backups.create",
        ("PUT", "/backup-plans" | "/drive") | ("POST", "/backup-plans/{id}/run" | "/drive/connect" | "/drive/poll" | "/drive/test") => "backups.create",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlisted_member_routes_are_closed() {
        for (m, r) in [("GET", "/users"), ("PUT", "/apps/{name}"), ("POST", "/apps"), ("GET", "/apps/{name}/compose"), ("POST", "/sites/sync"), ("GET", "/files/write"), ("PUT", "/prefs"), ("POST", "/jobs/{id}/cancel")] {
            assert_eq!(needs(&m.parse().unwrap(), r), None, "{m} {r}");
        }
        assert_eq!(needs(&Method::POST, "/files/write"), Some("files.edit"));
        let known: Vec<&str> = PERMS.iter().map(|p| p.0).collect();
        for r in ["/sites", "/files/list", "/ftp", "/databases", "/apps", "/backups"] {
            assert!(known.contains(&needs(&Method::GET, r).unwrap()));
        }
    }

    #[test]
    fn paths_name_their_resource() {
        assert_eq!(resource(&["sites", "logs", "a.com"]), Some(("site", "a.com")));
        assert_eq!(resource(&["wordpress", "a.com", "settings"]), Some(("site", "a.com")));
        assert_eq!(resource(&["db", "mysql", "x", "restore"]), Some(("mysql", "x")));
        assert_eq!(resource(&["db", "pg", "x", "tables"]), Some(("unknown", "x")), "another spelling of the engine must not skip the owner check");
        assert_eq!(resource(&["databases", "mysql"]), None);
        assert_eq!(resource(&["sites"]), None);
        assert_eq!(decode("a%2Ecom%zz"), "a.com%zz");
    }

    #[test]
    fn actors_see_the_right_owners() {
        let me = Account { id: 7, username: "m".into(), sub: true, private: false, totp_enabled: false, created_at: String::new(), profile: Default::default() };
        let (admin, sub) = (Some(Actor::Admin), Some(Actor::Sub(Arc::new(me))));
        assert!(allowed(&admin, None) && allowed(&admin, Some((7, false))) && !allowed(&admin, Some((7, true))));
        assert!(!allowed(&sub, None) && allowed(&sub, Some((7, true))) && !allowed(&sub, Some((8, false))));
        assert!(allowed(&None, Some((7, true))));
    }
}
