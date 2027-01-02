//! Linked panels: the page of administrators, and the two addresses other
//! panels use. See `model::link` for how they are protected.

use std::net::SocketAddr;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::config::State as SharedState;
use crate::model::err::Res;
use crate::model::link;
use crate::view::accounts_api::confirm;
use crate::view::http::{client_ip, AuthUser};

type J = Res<Json<Value>>;

fn ip(st: &SharedState, h: &HeaderMap, a: SocketAddr) -> String {
    let ip = client_ip(h, Some(a.ip()), st.cfg.trust_proxy);
    ip.parse::<std::net::IpAddr>().map_or(ip, |i| i.to_canonical().to_string())
}

// ---------------- other panels ----------------

pub async fn pair(State(st): State<SharedState>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap, Json(r): Json<link::Pair>) -> J {
    Ok(Json(link::pair(&st, r, &ip(&st, &h, a)).await?))
}
pub async fn call(State(st): State<SharedState>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap, body: Bytes) -> J {
    Ok(Json(link::serve(&st, &h, &body, &ip(&st, &h, a)).await?))
}

#[derive(Deserialize)]
pub struct TicketReq {
    pub ticket: String,
}
/// A browser that was sent here by a linked panel.
pub async fn sign_in(State(st): State<SharedState>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap, Json(r): Json<TicketReq>) -> Res<Response> {
    let login = crate::presenter::auth::login_linked(&st, &r.ticket, &ip(&st, &h, a))?;
    Ok(crate::view::api::session_response(&st, login, None))
}

// ---------------- administrators ----------------

pub async fn list(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(link::view(&st)?))
}
pub async fn refresh(State(st): State<SharedState>, _u: AuthUser) -> J {
    link::poll_all(&st).await?;
    Ok(Json(link::view(&st)?))
}

#[derive(Deserialize)]
pub struct InviteReq {
    pub level: String,
    #[serde(default)]
    pub only_ip: String,
    pub url: String,
    pub password: String,
}
pub async fn invite(State(st): State<SharedState>, u: AuthUser, Json(r): Json<InviteReq>) -> J {
    // It can hand out this server, so the session alone is not enough.
    confirm(&st, &u, &r.password)?;
    let v = link::invite(u.id, &r.level, &r.only_ip, &r.url).await?;
    st.db.audit(&u.username, "link_invite", &r.level)?;
    Ok(Json(v))
}
pub async fn invite_cancel(State(_st): State<SharedState>, u: AuthUser) -> J {
    link::cancel_invites(u.id);
    Ok(Json(json!({ "ok": true })))
}
pub async fn manager_end(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>) -> J {
    let l = link::find(&st, &id, true)?;
    link::end(&st, &id)?;
    st.db.audit(&u.username, "link_ended", &l.name)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct AddReq {
    pub code: String,
    #[serde(default)]
    pub name: String,
}
pub async fn add(State(st): State<SharedState>, u: AuthUser, Json(r): Json<AddReq>) -> J {
    let l = link::add(&st, &r.code, &r.name).await?;
    st.db.audit(&u.username, "link_add", &format!("{} ({})", l.name, l.level))?;
    Ok(Json(json!({ "name": l.name, "level": l.level })))
}
#[derive(Deserialize)]
pub struct NameReq {
    pub name: String,
}
pub async fn rename(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>, Json(r): Json<NameReq>) -> J {
    let l = link::find(&st, &id, false)?;
    let name = link::rename(&st, &l, &r.name)?;
    st.db.audit(&u.username, "link_rename", &format!("{} -> {name}", l.name))?;
    Ok(Json(json!({ "ok": true })))
}
pub async fn remove(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>) -> J {
    let l = link::find(&st, &id, false)?;
    let told = link::remove(&st, &id).await?;
    st.db.audit(&u.username, "link_remove", &l.name)?;
    Ok(Json(json!({ "told": told })))
}
pub async fn open(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>) -> J {
    let l = link::find(&st, &id, false)?;
    let url = link::open(&st, &id).await?;
    st.db.audit(&u.username, "link_open", &l.name)?;
    Ok(Json(json!({ "url": url })))
}
#[derive(Deserialize)]
pub struct ServiceReq {
    pub name: String,
    pub action: String,
}
pub async fn service(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>, Json(r): Json<ServiceReq>) -> J {
    let l = link::find(&st, &id, false)?;
    link::service(&st, &id, &r.name, &r.action).await?;
    st.db.audit(&u.username, "link_service", &format!("{}: {} {}", l.name, r.action, r.name))?;
    Ok(Json(json!({ "ok": true })))
}
#[derive(Deserialize)]
pub struct UpdateReq {
    pub version: String,
}
pub async fn update(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>, Json(r): Json<UpdateReq>) -> J {
    let l = link::find(&st, &id, false)?;
    link::update(&st, &id, &r.version).await?;
    st.db.audit(&u.username, "link_update", &format!("{}: {}", l.name, r.version))?;
    Ok(Json(json!({ "ok": true })))
}
