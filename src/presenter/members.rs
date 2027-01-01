//! What administrators do with sub accounts and their resources: hand over,
//! suspend, delete.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::config::State;
use crate::model::db::Account;
use crate::model::err::{AppError, Res};
use crate::model::{access, backup, databases, docker, ftp, gateway, gdrive, hosting, isolate, schedule};

/// Run without the current actor's filter, for work on a whole account.
async fn unscoped<T: Send + 'static>(f: impl std::future::Future<Output = Res<T>> + Send + 'static) -> Res<T> {
    tokio::spawn(f).await.map_err(|e| AppError::bad(format!("the task stopped: {e}")))?
}

async fn exists(state: &State, kind: &str, name: &str) -> Res<bool> {
    Ok(match kind {
        "site" => hosting::all_sites(state)?.iter().any(|s| s.name == name),
        "mysql" | "postgres" => databases::list(state).await?[kind]["databases"].as_array().is_some_and(|d| d.iter().any(|d| d["name"] == name)),
        "app" => docker::list_projects(state).await?.iter().any(|p| p.name == name),
        "container" => docker::list_containers(state).await?.iter().any(|c| c.name == name),
        "ftp" => ftp::list(state).await?.iter().any(|a| a["login"] == name),
        _ => return Err(AppError::bad("this cannot be handed over")),
    })
}

/// Hand a resource to a sub account, or to the administrators (`None`).
/// Give something of a sub account to the administrators without their asking
/// for it. The account wrote the PHP code of its websites and knows the
/// passwords of its FTP accounts, and from now on both would act as the web
/// server's user, who can read every other website. So the websites are paused
/// until an administrator starts them, and the passwords stop working.
/// Returns whether a website was paused.
pub async fn hand_back(state: &State, kind: &str, name: &str) -> Res<bool> {
    access::require(state, kind, name)?;
    let site = if kind == "site" { Some(hosting::get_site(state, name)?) } else { None };
    let pause = site.as_ref().is_some_and(|s| s.kind == "php" && s.state == "active");
    let logins: Vec<String> = match &site {
        Some(s) if !s.root.is_empty() => ftp::list(state).await.unwrap_or_default().iter()
            .filter(|a| a["home"].as_str().is_some_and(|h| std::path::Path::new(h).starts_with(&s.root)))
            .filter_map(|a| a["login"].as_str().map(String::from)).collect(),
        None if kind == "ftp" => vec![name.to_string()],
        _ => vec![],
    };
    for l in logins {
        ftp::set_password(state, &l, ftp::FtpPasswordReq { password: hex::encode(rand::random::<[u8; 24]>()) }).await?;
    }
    if pause {
        hosting::set_state(state, name, "suspended", "").await?;
        hosting::nginx_reload(state).await?;
    }
    let r = transfer(state, kind, name, None).await;
    if r.is_err() && pause {
        let _ = hosting::set_state(state, name, "active", "").await;
        let _ = hosting::nginx_reload(state).await;
    }
    r.map(|_| pause)
}

pub async fn transfer(state: &State, kind: &str, name: &str, to: Option<i64>) -> Res<()> {
    access::require(state, kind, name)?;
    if !exists(state, kind, name).await? {
        return Err(AppError::new(axum::http::StatusCode::NOT_FOUND, format!("{name} was not found")));
    }
    let from = access::owner(state, kind, name).map(|o| o.0);
    if from == to {
        return Ok(());
    }
    let target = match to {
        Some(id) => Some(state.db.account(id)?.filter(|a| a.sub).ok_or_else(|| AppError::bad("sub account not found"))?),
        None => None,
    };
    let (st, kind, name) = (state.clone(), kind.to_string(), name.to_string());
    unscoped(async move {
        match kind.as_str() {
            "site" => move_site(&st, &name, from, to).await?,
            "ftp" => {
                let home = ftp::list(&st).await?.into_iter().find(|a| a["login"] == name.as_str()).and_then(|a| a["home"].as_str().map(String::from)).unwrap_or_default();
                let ids = match to {
                    Some(id) => {
                        if !isolate::roots(&st, id)?.iter().any(|(_, r)| std::path::Path::new(&home).starts_with(r)) {
                            return Err(AppError::bad(format!("{name}: hand over the website in {home} first")));
                        }
                        Some(isolate::ensure_user(&st, id).await?)
                    }
                    None => None,
                };
                ftp::assign(&st, &name, &home, ids).await?;
                st.db.set_owner("ftp", &name, to)?;
            }
            "mysql" | "postgres" => {
                for u in databases::users_of(&st, &kind, &name).await {
                    st.db.set_owner("dbuser", &format!("{kind}:{u}"), to)?;
                }
                st.db.set_owner(&kind, &name, to)?;
            }
            _ => st.db.set_owner(&kind, &name, to)?,
        }
        // Schedules follow the new owner's rules; administrators may keep
        // theirs for an account they can see.
        let open = target.as_ref().is_none_or(|a| !a.private);
        schedule::forget(&st, |p| p.kind == kind && p.target == name && Some(p.owner).filter(|o| *o != 0) != to && !(p.owner == 0 && open)).await
    })
    .await
}

async fn move_site(state: &State, name: &str, from: Option<i64>, to: Option<i64>) -> Res<()> {
    let site = hosting::get_site(state, name)?;
    if to.is_some() {
        isolate::check_root(state, &site)?;
        if site.kind == "php" && isolate::php_code(&site).is_none() {
            return Err(AppError::bad(format!("{name} uses a PHP version the panel does not manage")));
        }
    }
    let logins: Vec<(String, String)> = ftp::list(state)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|a| Some((a["login"].as_str()?.to_string(), a["home"].as_str()?.to_string())))
        .filter(|(_, h)| !site.root.is_empty() && std::path::Path::new(h).starts_with(&site.root))
        .collect();
    let apply = |owner: Option<i64>| {
        let site = site.clone();
        async move {
            state.db.set_owner("site", &site.name, owner)?;
            isolate::hand_over(state, &site, owner).await?;
            isolate::sync_php(state).await?;
            hosting::apply_owner(state, &site).await?;
            hosting::nginx_reload(state).await
        }
    };
    if let Err(e) = apply(to).await {
        // Put everything back rather than leave a site between two owners.
        let _ = apply(from).await;
        return Err(e);
    }
    for (login, home) in logins {
        let ids = match to {
            Some(id) => Some(isolate::ensure_user(state, id).await?),
            None => None,
        };
        ftp::assign(state, &login, &home, ids).await?;
        state.db.set_owner("ftp", &login, to)?;
    }
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Paused {
    sites: Vec<String>,
    ftp: BTreeMap<String, String>,
}

/// Lock an account: no sign-in, websites show the "suspended" page and FTP
/// opens an empty folder. Undone exactly when it is resumed.
pub async fn suspend(state: &State, id: i64, on: bool) -> Res<()> {
    let st = state.clone();
    unscoped(async move {
        let key = format!("suspended.{id}");
        let saved = st.db.get_setting(&key)?.filter(|s| !s.is_empty());
        if on == saved.is_some() {
            return st.db.edit_profile(id, |p| p.suspended = on);
        }
        st.db.edit_profile(id, |p| p.suspended = on)?;
        st.sessions.revoke_user(id);
        if on {
            let mut p = Paused { sites: isolate::sites_of(&st, id)?.into_iter().filter(|s| s.state == "active").map(|s| s.name).collect(), ..Default::default() };
            let mine = st.db.owned(id)?;
            for a in ftp::list(&st).await.unwrap_or_default() {
                let (Some(l), Some(h)) = (a["login"].as_str(), a["home"].as_str()) else { continue };
                if mine.iter().any(|(k, n)| k == "ftp" && n == l) {
                    p.ftp.insert(l.into(), h.into());
                }
            }
            // Written first, so that an interrupted run can still be undone.
            st.db.set_setting(&key, &serde_json::to_string(&p)?)?;
            for s in &p.sites {
                hosting::set_state(&st, s, "suspended", "").await?;
            }
            if !p.ftp.is_empty() {
                let empty = st.cfg.data_path("empty");
                tokio::fs::create_dir_all(&empty).await?;
                let (ids, empty) = (isolate::ensure_user(&st, id).await?, empty.canonicalize()?);
                for l in p.ftp.keys() {
                    ftp::assign(&st, l, &empty.to_string_lossy(), Some(ids)).await?;
                }
            }
        } else {
            let p: Paused = serde_json::from_str(&saved.unwrap_or_default()).unwrap_or_default();
            let sites = isolate::sites_of(&st, id)?;
            for s in p.sites.iter().filter(|n| sites.iter().any(|s| s.name == **n && s.state == "suspended")) {
                hosting::set_state(&st, s, "active", "").await?;
            }
            let ids = isolate::ensure_user(&st, id).await?;
            for (l, h) in &p.ftp {
                ftp::assign(&st, l, h, Some(ids)).await?;
            }
            st.db.set_setting(&key, "")?;
        }
        Ok(())
    })
    .await
}

/// Delete a sub account. `purge` deletes its resources, otherwise they go to
/// the administrators, which a private account does not allow.
pub async fn delete(state: &State, a: &Account, purge: bool) -> Res<()> {
    if a.private && !purge {
        return Err(AppError::bad("the data of a private account cannot be taken over; it can only be deleted with the account"));
    }
    if a.profile.suspended && !purge {
        suspend(state, a.id, false).await?;
    }
    let (st, id) = (state.clone(), a.id);
    unscoped(async move {
        st.sessions.revoke_user(id);
        if purge {
            let mut left = Vec::new();
            // Order matters: logins and users before what they belong to.
            let mut all = st.db.owned(id)?;
            all.sort_by_key(|(k, _)| ["ftp", "dbuser", "mysql", "postgres", "container", "app", "site", "backup"].iter().position(|x| x == k));
            let db_users = databases::list(&st).await.map(|d| d["mysql"]["users"].clone()).unwrap_or_default();
            for (kind, name) in all {
                let r: Res<()> = match kind.as_str() {
                    "ftp" => ftp::delete(&st, &name).await.map(|_| ()),
                    "dbuser" => match name.split_once(':') {
                        Some(("mysql", u)) => {
                            for x in db_users.as_array().into_iter().flatten().filter(|x| x["user"] == u) {
                                databases::drop_user(&st, "mysql", u, x["host"].as_str().unwrap_or("localhost")).await?;
                            }
                            Ok(())
                        }
                        _ => Ok(()), // PostgreSQL roles go after their database
                    },
                    "mysql" => databases::drop_db(&st, &name).await.map(|_| ()),
                    "postgres" => databases::drop_pg(&st, &name).await.map(|_| ()),
                    "container" => docker::container_action(&st, &name, "remove").await,
                    "app" => {
                        let r = docker::compose(&st, &name, &["down", "--volumes"]).await.map(|_| ());
                        match r {
                            Ok(()) => tokio::fs::remove_dir_all(std::path::Path::new(&st.cfg.apps_dir).join(&name)).await.map_err(Into::into),
                            e => e,
                        }
                    }
                    "site" => hosting::delete_site(&st, &name, true).await.map(|_| ()),
                    "backup" => backup::remove_file(&st, &name).await,
                    _ => Ok(()),
                };
                if let Err(e) = r {
                    left.push(format!("{name}: {}", e.msg));
                } else {
                    st.db.set_owner(&kind, &name, None)?;
                    if let (true, Some(u)) = (kind == "dbuser", name.strip_prefix("postgres:")) {
                        // Retried below, once its databases are gone.
                        st.db.set_owner("dbuser", &format!("postgres:{u}"), Some(id))?;
                    }
                }
            }
            for (_, name) in st.db.owned(id)?.into_iter().filter(|(k, _)| k == "dbuser") {
                if let Some(u) = name.strip_prefix("postgres:") {
                    if let Err(e) = databases::drop_user(&st, "postgres", u, "").await {
                        left.push(format!("{u}: {}", e.msg));
                    }
                }
            }
            if !left.is_empty() {
                return Err(AppError::bad(format!("the account was kept, because this could not be deleted: {}", left.join("; "))));
            }
            let _ = hosting::nginx_reload(&st).await;
        } else {
            // Sites first: their FTP logins follow.
            let mut all = st.db.owned(id)?;
            all.sort_by_key(|(k, _)| k != "site");
            for (kind, name) in all {
                if kind == "backup" {
                    backup::take_over(&st, &name)?;
                } else if kind == "dbuser" {
                    st.db.set_owner(&kind, &name, None)?;
                } else if access::owner(&st, &kind, &name).is_some() {
                    match exists(&st, &kind, &name).await {
                        Ok(true) => {
                            Box::pin(hand_back(&st, &kind, &name)).await?;
                        }
                        _ => st.db.set_owner(&kind, &name, None)?,
                    }
                }
            }
        }
        schedule::forget(&st, |p| p.owner == id).await?;
        gdrive::forget(&st, id)?;
        st.db.set_setting(&format!("suspended.{id}"), "")?;
        if st.db.account(id)?.is_some_and(|a| !a.profile.domain.is_empty()) {
            gateway::set_domain(&st, Some(id), "").await?;
        }
        st.db.delete_user(id)?;
        isolate::remove_user(&st, id).await;
        gateway::sync(&st).await
    })
    .await
}
