use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::config::State;
use crate::model::err::{AppError, Res};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub ports: Vec<String>,
    pub created: i64,
    pub project: String,
}

#[derive(Debug, Serialize)]
pub struct ContainerStats {
    pub cpu_percent: f64,
    pub mem_usage: u64,
    pub mem_limit: u64,
    pub mem_percent: f64,
    pub net_rx: u64,
    pub net_tx: u64,
    pub block_read: u64,
    pub block_write: u64,
}

async fn get_json(state: &State, path: &str) -> Res<Value> {
    let url = format!("http://localhost{path}");
    let resp = state
        .docker
        .get(&url)
        .send()
        .await
        .map_err(|e| AppError::bad(format!("Docker socket error: {e}")))?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!("docker: HTTP {status}: {}", truncate(&text, 300)),
        ));
    }
    Ok(serde_json::from_str(&text)?)
}

async fn post_raw(state: &State, method: reqwest::Method, path: &str) -> Res<Option<Value>> {
    let url = format!("http://localhost{path}");
    let resp = state
        .docker
        .request(method, &url)
        .send()
        .await
        .map_err(|e| AppError::bad(format!("Docker socket error: {e}")))?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() && status.as_u16() != 304 {
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!("docker: HTTP {status}: {}", truncate(&text, 300)),
        ));
    }
    Ok(serde_json::from_str(&text).ok())
}

fn truncate(s: &str, n: usize) -> &str {
    if s.len() <= n {
        s
    } else {
        // Slicing inside a multi-byte character would panic.
        let mut end = n;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        &s[..end]
    }
}

pub async fn ping(state: &State) -> bool {
    let url = "http://localhost/_ping";
    match state.docker.get(url).send().await {
        Ok(r) => r.status().is_success(),
        Err(_) => false,
    }
}

pub async fn list_containers(state: &State) -> Res<Vec<Container>> {
    let v = get_json(state, "/containers/json?all=1").await?;
    let see = crate::model::access::scope(state, "container")?;
    let see_app = crate::model::access::scope(state, "app")?;
    let member = crate::model::access::sub().is_some();
    let mut out = Vec::new();
    for c in v.as_array().cloned().unwrap_or_default() {
        let names = c["Names"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|n| n.as_str().map(|s| s.trim_start_matches('/').to_string()))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let project = c["Labels"]["com.docker.compose.project"]
            .as_str()
            .unwrap_or("")
            .to_string();
        // An administrator needs both open, a sub account owns one of the two.
        let open = if member { see(&names) || !project.is_empty() && see_app(&project) } else { see(&names) && see_app(&project) };
        if !open {
            continue;
        }
        let ports = c["Ports"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|p| {
                        let ip = p["IP"].as_str().unwrap_or("");
                        let pub_port = p["PublicPort"].as_u64().unwrap_or(0);
                        let priv_port = p["PrivatePort"].as_u64().unwrap_or(0);
                        let ty = p["Type"].as_str().unwrap_or("tcp");
                        if pub_port > 0 {
                            let bind = if ip.is_empty() { "0.0.0.0" } else { ip };
                            Some(format!("{bind}:{pub_port}->{priv_port}/{ty}"))
                        } else {
                            Some(format!("{priv_port}/{ty}"))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        out.push(Container {
            id: c["Id"].as_str().unwrap_or("").chars().take(12).collect(),
            name: names,
            image: c["Image"].as_str().unwrap_or("").to_string(),
            state: c["State"].as_str().unwrap_or("").to_string(),
            status: c["Status"].as_str().unwrap_or("").to_string(),
            ports: if ports.is_empty() {
                vec![]
            } else {
                ports.split(", ").map(|s| s.to_string()).collect()
            },
            created: c["Created"].as_i64().unwrap_or(0),
            project,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

pub async fn container_action(state: &State, id: &str, action: &str) -> Res<()> {
    validate_container_id(id)?;
    let path = match action {
        "start" => format!("/containers/{id}/start"),
        "stop" => format!("/containers/{id}/stop?t=10"),
        "restart" => format!("/containers/{id}/restart?t=10"),
        "kill" => format!("/containers/{id}/kill"),
        "pause" => format!("/containers/{id}/pause"),
        "unpause" => format!("/containers/{id}/unpause"),
        "remove" => format!("/containers/{id}?force=1"),
        _ => return Err(AppError::bad("unsupported action")),
    };
    let method = if action == "remove" {
        reqwest::Method::DELETE
    } else {
        reqwest::Method::POST
    };
    post_raw(state, method, &path).await?;
    Ok(())
}

pub async fn container_logs(state: &State, id: &str, tail: u32) -> Res<String> {
    validate_container_id(id)?;
    let url = format!(
        "http://localhost/containers/{id}/logs?stdout=1&stderr=1&tail={}&timestamps=0",
        tail.min(5000)
    );
    let resp = state
        .docker
        .get(&url)
        .send()
        .await
        .map_err(|e| AppError::bad(format!("Docker socket error: {e}")))?;
    let status = resp.status();
    let bytes = resp.bytes().await?;
    if !status.is_success() {
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!("docker: HTTP {status}"),
        ));
    }
    Ok(strip_docker_stream(&bytes))
}

/// Docker log streams are multiplexed with an 8-byte header per frame when
/// the container has no TTY. Return a best-effort text without headers.
fn strip_docker_stream(bytes: &[u8]) -> String {
    let mut out = Vec::new();
    let mut i = 0;
    let mut stripped_any = false;
    while i + 8 <= bytes.len() {
        let ty = bytes[i];
        let size = u32::from_be_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]) as usize;
        if (ty == 0 || ty == 1 || ty == 2) && i + 8 + size <= bytes.len() {
            out.extend_from_slice(&bytes[i + 8..i + 8 + size]);
            i += 8 + size;
            stripped_any = true;
        } else {
            break;
        }
    }
    if stripped_any {
        String::from_utf8_lossy(&out).to_string()
    } else {
        String::from_utf8_lossy(bytes).to_string()
    }
}

fn validate_container_id(id: &str) -> Res<()> {
    if id.is_empty()
        || id.len() > 64
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err(AppError::bad("invalid container id"));
    }
    Ok(())
}

/// One-shot stats (non-streaming).
pub async fn container_stats(state: &State, id: &str) -> Res<ContainerStats> {
    validate_container_id(id)?;
    let url = format!("http://localhost/containers/{id}/stats?stream=false");
    let resp = state
        .docker
        .get(&url)
        .send()
        .await
        .map_err(|e| AppError::bad(format!("Docker socket error: {e}")))?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            format!("docker: HTTP {status}: {}", truncate(&text, 300)),
        ));
    }
    let v: Value = serde_json::from_str(&text)?;
    // CPU: (cpu_delta / system_delta) * online_cpus * 100
    let cpu_delta = v["cpu_stats"]["cpu_usage"]["total_usage"].as_u64().unwrap_or(0) as f64
        - v["precpu_stats"]["cpu_usage"]["total_usage"].as_u64().unwrap_or(0) as f64;
    let system_delta = v["cpu_stats"]["system_cpu_usage"].as_u64().unwrap_or(0) as f64
        - v["precpu_stats"]["system_cpu_usage"].as_u64().unwrap_or(0) as f64;
    let online = v["cpu_stats"]["online_cpus"]
        .as_u64()
        .or_else(|| v["cpu_stats"]["cpu_usage"]["percpu_usage"].as_array().map(|a| a.len() as u64))
        .unwrap_or(1) as f64;
    let cpu_percent = if system_delta > 0.0 && cpu_delta > 0.0 {
        (cpu_delta / system_delta) * online * 100.0
    } else {
        0.0
    };
    let mem_usage = v["memory_stats"]["usage"].as_u64().unwrap_or(0);
    let mem_limit = v["memory_stats"]["limit"].as_u64().unwrap_or(0);
    let cache = v["memory_stats"]["stats"]["cache"].as_u64().unwrap_or(0);
    let mem_used = mem_usage.saturating_sub(cache);
    let net_rx = v["networks"]
        .as_object()
        .map(|o| o.values().filter_map(|n| n["rx_bytes"].as_u64()).sum())
        .unwrap_or(0);
    let net_tx = v["networks"]
        .as_object()
        .map(|o| o.values().filter_map(|n| n["tx_bytes"].as_u64()).sum())
        .unwrap_or(0);
    let blk_read = v["blkio_stats"]["io_service_bytes_recursive"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|x| x["op"].as_str().map(|s| s.eq_ignore_ascii_case("read")).unwrap_or(false))
                .filter_map(|x| x["value"].as_u64())
                .sum()
        })
        .unwrap_or(0);
    let blk_write = v["blkio_stats"]["io_service_bytes_recursive"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|x| x["op"].as_str().map(|s| s.eq_ignore_ascii_case("write")).unwrap_or(false))
                .filter_map(|x| x["value"].as_u64())
                .sum()
        })
        .unwrap_or(0);
    Ok(ContainerStats {
        cpu_percent,
        mem_usage: mem_used,
        mem_limit,
        mem_percent: if mem_limit > 0 {
            mem_used as f64 / mem_limit as f64 * 100.0
        } else {
            0.0
        },
        net_rx,
        net_tx,
        block_read: blk_read,
        block_write: blk_write,
    })
}

/// All compose projects detected from app directories.
pub async fn list_projects(state: &State) -> Res<Vec<Project>> {
    let apps_dir = std::path::PathBuf::from(&state.cfg.apps_dir);
    let see = crate::model::access::scope(state, "app")?;
    let mut out = Vec::new();
    if !apps_dir.exists() {
        return Ok(out);
    }
    let mut rd = tokio::fs::read_dir(&apps_dir).await?;
    while let Some(ent) = rd.next_entry().await? {
        if !ent.file_type().await?.is_dir() {
            continue;
        }
        let name = ent.file_name().to_string_lossy().to_string();
        if !valid_app_name(&name) || !see(&name) {
            continue;
        }
        let compose = ent.path().join("docker-compose.yml");
        let compose_alt = ent.path().join("compose.yml");
        let has_compose = compose.exists() || compose_alt.exists();
        out.push(Project {
            name,
            dir: ent.path().to_string_lossy().to_string(),
            has_compose,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[derive(Debug, Serialize)]
pub struct Project {
    pub name: String,
    pub dir: String,
    pub has_compose: bool,
}

pub fn valid_app_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        && !name.starts_with('.')
}

/// Run docker compose in an app directory.
pub async fn compose(state: &State, name: &str, args: &[&str]) -> Res<String> {
    if !valid_app_name(name) {
        return Err(AppError::bad("invalid app name"));
    }
    let dir = std::path::PathBuf::from(&state.cfg.apps_dir).join(name);
    if !dir.is_dir() {
        return Err(AppError::bad("app not found"));
    }
    let out = tokio::process::Command::new("docker")
        .arg("compose")
        .args(args)
        .current_dir(&dir)
        .output()
        .await?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if !out.status.success() {
        return Err(AppError::bad(format!(
            "docker compose failed: {}",
            truncate(&format!("{stdout}{stderr}"), 800)
        )));
    }
    Ok(stdout)
}

// ---------------- images, volumes, networks ----------------

fn valid_ref(r: &str) -> bool {
    !r.is_empty()
        && r.len() <= 255
        && r.starts_with(|c: char| c.is_ascii_alphanumeric())
        && r.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':' | '@'))
}

/// Images, volumes and networks with the containers that use them.
pub async fn resources(state: &State) -> Res<Value> {
    let (containers, images, volumes, networks) = tokio::try_join!(
        get_json(state, "/containers/json?all=1"),
        get_json(state, "/images/json"),
        get_json(state, "/volumes"),
        get_json(state, "/networks"),
    )?;
    let arr = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let name = |c: &Value| c["Names"][0].as_str().unwrap_or("").trim_start_matches('/').to_string();
    let users = |f: &dyn Fn(&Value) -> bool| arr(&containers).iter().filter(|c| f(c)).map(name).collect::<Vec<_>>();

    let images: Vec<Value> = arr(&images)
        .iter()
        .map(|i| {
            let id = i["Id"].as_str().unwrap_or("");
            let tags: Vec<Value> = arr(&i["RepoTags"]).into_iter().filter(|t| t != "<none>:<none>").collect();
            serde_json::json!({
                "id": id.trim_start_matches("sha256:").chars().take(12).collect::<String>(),
                "tags": tags, "size": i["Size"], "created": i["Created"],
                "used_by": users(&|c| c["ImageID"] == i["Id"]),
            })
        })
        .collect();
    let volumes: Vec<Value> = arr(&volumes["Volumes"])
        .iter()
        .map(|v| {
            serde_json::json!({
                "name": v["Name"], "driver": v["Driver"], "mountpoint": v["Mountpoint"], "created": v["CreatedAt"],
                "used_by": users(&|c| arr(&c["Mounts"]).iter().any(|m| m["Type"] == "volume" && m["Name"] == v["Name"])),
            })
        })
        .collect();
    let networks: Vec<Value> = arr(&networks)
        .iter()
        .map(|n| {
            let nm = n["Name"].as_str().unwrap_or("");
            serde_json::json!({
                "name": nm, "driver": n["Driver"], "subnet": n["IPAM"]["Config"][0]["Subnet"],
                "builtin": matches!(nm, "bridge" | "host" | "none"),
                "used_by": users(&|c| c["NetworkSettings"]["Networks"].get(nm).is_some()),
            })
        })
        .collect();
    Ok(serde_json::json!({ "images": images, "volumes": volumes, "networks": networks }))
}

/// Docker refuses to remove anything that is still in use.
pub async fn remove_resource(state: &State, kind: &str, name: &str) -> Res<()> {
    if !valid_ref(name) || name.contains('/') {
        return Err(AppError::bad("invalid name"));
    }
    let path = match kind {
        "images" | "volumes" | "networks" => format!("/{kind}/{name}"),
        _ => return Err(AppError::bad("unknown resource type")),
    };
    post_raw(state, reqwest::Method::DELETE, &path).await?;
    Ok(())
}

pub async fn prune(state: &State, kind: &str) -> Res<u64> {
    let path = match kind {
        // {"dangling":["false"]}: every unused image, not only untagged ones.
        "images" => "/images/prune?filters=%7B%22dangling%22%3A%5B%22false%22%5D%7D",
        "volumes" => "/volumes/prune",
        "networks" => "/networks/prune",
        "containers" => "/containers/prune",
        _ => return Err(AppError::bad("unknown resource type")),
    };
    let v = post_raw(state, reqwest::Method::POST, path).await?;
    Ok(v.and_then(|v| v["SpaceReclaimed"].as_u64()).unwrap_or(0))
}

pub async fn pull(state: &State, user: &str, image: &str) -> Res<crate::model::jobs::Job> {
    let image = image.trim();
    if !valid_ref(image) {
        return Err(AppError::bad("invalid image reference"));
    }
    let script = format!("docker pull {}", crate::model::jobs::sq(image));
    crate::model::jobs::start(state, "docker", &format!("Pull {image}"), user, &script).await
}

/// Bytes held by images that no container uses (shared layers counted once
/// per image, so this is an upper bound).
pub async fn reclaimable(state: &State) -> u64 {
    let Ok(r) = resources(state).await else { return 0 };
    r["images"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|i| i["used_by"].as_array().is_some_and(|u| u.is_empty()))
                .filter_map(|i| i["size"].as_u64())
                .sum()
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_respects_char_boundaries() {
        assert_eq!(truncate("abc", 5), "abc");
        assert_eq!(truncate("aệb", 2), "a");
    }

    #[test]
    fn image_references() {
        assert!(valid_ref("ghcr.io/org/app:1.2") && valid_ref("nginx@sha256:abcd"));
        assert!(!valid_ref("-v") && !valid_ref("a b") && !valid_ref(""));
    }
}
