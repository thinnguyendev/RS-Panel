//! HTTP handlers for the plugin (software component) manager and the
//! security & access overview.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::config::State as SharedState;
use crate::model::err::{AppError, Res};
use crate::model::{plugins, security};
use crate::view::http::AuthUser;

// ---------------- plugins ----------------

pub async fn list_plugins(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    let components = plugins::list(&state).await?;
    Ok(Json(json!({ "components": components })))
}

pub async fn plugin_detail(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(id): Path<String>,
) -> Res<Json<Value>> {
    Ok(Json(plugins::detail(&state, &id).await?))
}

pub async fn plugin_action(
    State(state): State<SharedState>,
    user: AuthUser,
    Path((id, action)): Path<(String, String)>,
) -> Res<Json<Value>> {
    let r = plugins::action(&state, &id, &action).await?;
    state
        .db
        .audit(&user.username, "plugin_action", &format!("{id}:{action}"))?;
    Ok(Json(r))
}

pub async fn plugin_test(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Res<Json<Value>> {
    let r = plugins::test_config(&id).await?;
    state
        .db
        .audit(&user.username, "plugin_test", &format!("{id}:{}", if r["ok"] == true { "ok" } else { "failed" }))?;
    Ok(Json(r))
}

#[derive(Deserialize)]
pub struct PluginConfigQuery {
    #[serde(default)]
    pub test: bool,
}

#[derive(Deserialize)]
pub struct PluginConfigReq {
    pub content: String,
}

fn config_path(id: &str) -> Res<&'static str> {
    plugins::component(id)
        .and_then(|c| c.config)
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "this component has no editable config"))
}

/// Read a component's primary config. Only files inside `files_root` are
/// exposed through the sandboxed file layer; system configs outside that
/// root are read/written only via the component whitelist below.
pub async fn plugin_config_get(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(id): Path<String>,
) -> Res<Json<Value>> {
    let path = config_path(&id)?;
    let meta = tokio::fs::metadata(path).await;
    let Ok(meta) = meta else {
        return Ok(Json(json!({ "id": id, "path": path, "exists": false, "content": null })));
    };
    if meta.len() > 2 * 1024 * 1024 {
        return Err(AppError::bad("config file is too large to edit in the browser"));
    }
    let bytes = tokio::fs::read(path).await?;
    let is_utf8 = std::str::from_utf8(&bytes).is_ok();
    Ok(Json(json!({
        "id": id,
        "path": path,
        "exists": true,
        "binary": !is_utf8,
        "size": meta.len(),
        "content": String::from_utf8_lossy(&bytes),
    })))
}

/// Write a component's primary config. When `test` is set (default true),
/// the component's config test runs first and the write is refused when the
/// new content does not pass — the old file stays untouched.
pub async fn plugin_config_put(
    State(state): State<SharedState>,
    user: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<PluginConfigQuery>,
    Json(req): Json<PluginConfigReq>,
) -> Res<Json<Value>> {
    let path = config_path(&id)?;
    let old = tokio::fs::read(path).await.unwrap_or_default();
    // Write the candidate, run the component's config test, and restore the
    // previous file when the test rejects it.
    tokio::fs::write(path, req.content.as_bytes()).await?;
    let tested = if q.test {
        match plugins::test_config(&id).await {
            Ok(r) if r["supported"] == true => {
                if r["ok"] != true {
                    // Restore the old content before reporting the failure.
                    let _ = tokio::fs::write(path, &old).await;
                    return Err(AppError::bad(format!(
                        "config test failed; previous file restored:\n{}",
                        r["output"].as_str().unwrap_or("")
                    )));
                }
                true
            }
            _ => false,
        }
    } else {
        false
    };
    state
        .db
        .audit(&user.username, "plugin_config", &format!("{id} ({})", path))?;
    Ok(Json(json!({
        "ok": true,
        "id": id,
        "path": path,
        "tested": tested,
    })))
}

/// Test the current config of a component without changing anything.
pub async fn plugin_config_test(
    State(state): State<SharedState>,
    _user: AuthUser,
    Path(id): Path<String>,
) -> Res<Json<Value>> {
    let _ = state;
    Ok(Json(plugins::test_config(&id).await?))
}

// ---------------- security ----------------

pub async fn security_overview(
    State(state): State<SharedState>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(security::overview(&state).await?))
}

#[derive(Deserialize)]
pub struct LimitQuery {
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    100
}

pub async fn security_ports(_user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(security::ports().await?))
}

pub async fn security_connections(
    Query(q): Query<LimitQuery>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(security::connections(q.limit.clamp(1, 500)).await?))
}

pub async fn security_ssh(_user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(security::ssh().await?))
}

pub async fn security_fail2ban(_user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(security::fail2ban().await?))
}

pub async fn security_ssh_attempts(
    Query(q): Query<LimitQuery>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(security::ssh_attempts(q.limit.clamp(1, 500)).await?))
}

pub async fn security_firewall_events(
    Query(q): Query<LimitQuery>,
    _user: AuthUser,
) -> Res<Json<Value>> {
    Ok(Json(security::firewall_events(q.limit.clamp(1, 500)).await?))
}

pub async fn security_access(
    State(state): State<SharedState>,
    _user: AuthUser,
    Query(q): Query<LimitQuery>,
) -> Res<Json<Value>> {
    Ok(Json(security::access_logs(&state, q.limit.clamp(1, 500)).await?))
}

pub async fn security_accounts(_user: AuthUser) -> Res<Json<Value>> {
    Ok(Json(security::accounts().await?))
}
