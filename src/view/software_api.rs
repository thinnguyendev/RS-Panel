//! HTTP handlers for the software manager, Node.js versions and WordPress.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::config::State as SharedState;
use crate::model::err::Res;
use crate::model::{node, software, tools, upkeep, wordpress};
use crate::view::http::AuthUser;

type J = Res<Json<Value>>;

fn ok() -> J {
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct SeriesQuery {
    #[serde(default)]
    pub series: String,
    #[serde(default)]
    pub file: String,
}

pub async fn list(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(software::list(&st).await?))
}

#[derive(Deserialize)]
pub struct SetupReq {
    pub items: Vec<tools::Item>,
}
pub async fn setup(State(st): State<SharedState>, u: AuthUser, Json(r): Json<SetupReq>) -> J {
    let job = tools::setup(&st, &u.username, &r.items).await?;
    st.db.audit(&u.username, "software_install", &r.items.iter().map(|i| format!("{} {}", i.id, i.series).trim().to_string()).collect::<Vec<_>>().join(", "))?;
    Ok(Json(json!({ "job": job })))
}

pub async fn upkeep_get(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(upkeep::status(&st)))
}
pub async fn upkeep_put(State(st): State<SharedState>, u: AuthUser, Json(c): Json<upkeep::Care>) -> J {
    upkeep::save(&st, &c).await?;
    st.db.audit(&u.username, "log_care", if c.on { "on" } else { "off" })?;
    ok()
}
pub async fn upkeep_rotate(State(st): State<SharedState>, u: AuthUser) -> J {
    let out = upkeep::rotate(&st, true).await?;
    st.db.audit(&u.username, "log_rotate", "")?;
    Ok(Json(json!({ "output": out })))
}
/// Install what the panel itself is missing.
pub async fn upkeep_core(State(st): State<SharedState>, u: AuthUser) -> J {
    let job = crate::model::jobs::start(&st, "software", "Install what the panel needs", &u.username, &upkeep::core_script(&st)).await?;
    st.db.audit(&u.username, "software_install", "core")?;
    Ok(Json(json!({ "job": job })))
}

pub async fn php(_u: AuthUser) -> J {
    let v: Vec<Value> = software::php_versions().into_iter().map(|v| json!({ "id": v.0, "label": v.1 })).collect();
    Ok(Json(json!({ "versions": v })))
}

pub async fn versions(State(st): State<SharedState>, _u: AuthUser, Path(id): Path<String>, Query(q): Query<SeriesQuery>) -> J {
    Ok(Json(software::versions(&st, &id, &q.series).await?))
}

pub async fn change(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>, Json(r): Json<software::ChangeReq>) -> J {
    let job = software::change(&st, &u.username, &id, &r).await?;
    st.db.audit(&u.username, "software_change", &format!("{}: {id} {} {}", r.action, r.series, r.version))?;
    Ok(Json(json!({ "job": job })))
}

pub async fn service(State(st): State<SharedState>, u: AuthUser, Path((id, action)): Path<(String, String)>, Query(q): Query<SeriesQuery>) -> J {
    software::service(&st, &id, &q.series, &action).await?;
    st.db.audit(&u.username, "software_service", &format!("{action} {id} {}", q.series))?;
    ok()
}

pub async fn config_get(State(st): State<SharedState>, _u: AuthUser, Path(id): Path<String>, Query(q): Query<SeriesQuery>) -> J {
    Ok(Json(software::config_get(&st, &id, &q.series, &q.file).await?))
}

#[derive(Deserialize)]
pub struct ConfigReq {
    pub content: String,
}

pub async fn config_put(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>, Query(q): Query<SeriesQuery>, Json(r): Json<ConfigReq>) -> J {
    software::config_put(&st, &id, &q.series, &q.file, &r.content).await?;
    st.db.audit(&u.username, "software_config", &q.file)?;
    ok()
}

pub async fn settings_get(State(st): State<SharedState>, _u: AuthUser, Path(id): Path<String>, Query(q): Query<SeriesQuery>) -> J {
    Ok(Json(software::settings_get(&st, &id, &q.series).await?))
}

pub async fn settings_put(State(st): State<SharedState>, u: AuthUser, Path(id): Path<String>, Query(q): Query<SeriesQuery>, Json(r): Json<HashMap<String, String>>) -> J {
    software::settings_put(&st, &id, &q.series, &r).await?;
    st.db.audit(&u.username, "software_config", &format!("{id} {} settings", q.series))?;
    ok()
}

// ---------------- Node.js ----------------

pub async fn node_list(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(node::list(&st).await?))
}

pub async fn node_change(State(st): State<SharedState>, u: AuthUser, Json(r): Json<node::NodeReq>) -> J {
    let job = node::change(&st, &u.username, &r).await?;
    st.db.audit(&u.username, "node_change", &format!("{} {} for {}", r.action, r.version, r.user))?;
    Ok(Json(json!({ "job": job })))
}

// ---------------- WordPress ----------------

pub async fn wp_list(State(st): State<SharedState>, _u: AuthUser) -> J {
    Ok(Json(wordpress::list(&st).await?))
}

pub async fn wp_create(State(st): State<SharedState>, u: AuthUser, Json(r): Json<wordpress::CreateReq>) -> J {
    let out = wordpress::create(&st, &u.username, &r).await?;
    st.db.audit(&u.username, "wordpress_install", &r.domain)?;
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct WpVersionReq {
    pub version: String,
}

pub async fn wp_version(State(st): State<SharedState>, u: AuthUser, Path(site): Path<String>, Json(r): Json<WpVersionReq>) -> J {
    let job = wordpress::set_version(&st, &u.username, &site, &r.version).await?;
    st.db.audit(&u.username, "wordpress_version", &format!("{site} {}", r.version))?;
    Ok(Json(json!({ "job": job })))
}

pub async fn wp_settings_get(State(st): State<SharedState>, _u: AuthUser, Path(site): Path<String>) -> J {
    Ok(Json(wordpress::settings_get(&st, &site).await?))
}

pub async fn wp_settings_put(State(st): State<SharedState>, u: AuthUser, Path(site): Path<String>, Json(r): Json<HashMap<String, String>>) -> J {
    wordpress::settings_put(&st, &site, &r).await?;
    st.db.audit(&u.username, "wordpress_settings", &site)?;
    ok()
}
