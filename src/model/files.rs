use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::model::config::State;
use crate::model::err::{AppError, Res};

#[derive(Debug, Serialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: i64,
    pub mode: u32,
    pub symlink: bool,
}

fn root_of(state: &State) -> PathBuf {
    PathBuf::from(&state.cfg.files_root)
}

/// The managed root as the browser should display it.
pub fn root(state: &State) -> String {
    root_of(state).to_string_lossy().to_string()
}

/// Join a user-supplied relative path to the configured root and guarantee the
/// result stays inside it (defeats `..`, absolute paths and symlink escapes).
pub fn resolve(state: &State, rel: &str) -> Res<(PathBuf, PathBuf)> {
    let root = root_of(state);
    if !root.exists() {
        return Err(AppError::bad(format!(
            "files root {} does not exist",
            root.display()
        )));
    }
    let root_canon = root
        .canonicalize()
        .map_err(|e| AppError::bad(format!("files root: {e}")))?;
    let trimmed = rel.trim_start_matches('/');
    if trimmed.split('/').any(|c| c == "..") {
        return Err(AppError::bad("path traversal is not allowed"));
    }
    let candidate = root_canon.join(trimmed);
    // For non-existent paths (create/upload), canonicalize the deepest existing parent.
    let canon = if candidate.exists() {
        candidate.canonicalize()
    } else {
        let mut existing = candidate.clone();
        let mut suffix: Vec<std::ffi::OsString> = Vec::new();
        while !existing.exists() {
            let Some(name) = existing.file_name() else {
                break;
            };
            suffix.push(name.to_os_string());
            if !existing.pop() {
                break;
            }
        }
        let mut base = existing.canonicalize().unwrap_or(existing);
        for part in suffix.into_iter().rev() {
            base.push(part);
        }
        Ok::<PathBuf, std::io::Error>(base)
    }
    .map_err(|e| AppError::bad(format!("path: {e}")))?;
    if !canon.starts_with(&root_canon) {
        return Err(AppError::bad("path is outside the managed root"));
    }
    Ok((root_canon, canon))
}

pub async fn list(state: &State, rel: &str) -> Res<Vec<FileEntry>> {
    let (_, dir) = resolve(state, rel)?;
    if !dir.is_dir() {
        return Err(AppError::bad("not a directory"));
    }
    let mut rd = tokio::fs::read_dir(&dir).await?;
    let mut out = Vec::new();
    while let Some(ent) = rd.next_entry().await? {
        let ft = ent.file_type().await?;
        let meta = match tokio::fs::symlink_metadata(ent.path()).await {
            Ok(m) => m,
            Err(_) => continue,
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            meta.permissions().mode() & 0o7777
        };
        #[cfg(not(unix))]
        let mode = 0u32;
        out.push(FileEntry {
            name: ent.file_name().to_string_lossy().to_string(),
            path: rel_join(rel, &ent.file_name().to_string_lossy()),
            is_dir: ft.is_dir(),
            size: meta.len(),
            modified,
            mode,
            symlink: ft.is_symlink(),
        });
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

fn rel_join(base: &str, name: &str) -> String {
    let b = base.trim_matches('/');
    if b.is_empty() {
        name.to_string()
    } else {
        format!("{b}/{name}")
    }
}

pub async fn read_file(state: &State, rel: &str, max_bytes: u64) -> Res<Vec<u8>> {
    let (_, path) = resolve(state, rel)?;
    let meta = tokio::fs::metadata(&path).await?;
    if meta.is_dir() {
        return Err(AppError::bad("is a directory"));
    }
    if meta.len() > max_bytes {
        return Err(AppError::bad(format!(
            "file too large to edit in the browser ({} bytes > {} bytes)",
            meta.len(),
            max_bytes
        )));
    }
    Ok(tokio::fs::read(&path).await?)
}

pub async fn write_file(state: &State, rel: &str, data: &[u8], create_only: bool) -> Res<()> {
    let (_, path) = resolve(state, rel)?;
    if path.is_dir() {
        return Err(AppError::bad("is a directory"));
    }
    if create_only && path.exists() {
        return Err(AppError::bad("a file or folder with that name already exists"));
    }
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(&path, data).await?;
    Ok(())
}

pub async fn mkdir(state: &State, rel: &str) -> Res<()> {
    let (_, path) = resolve(state, rel)?;
    tokio::fs::create_dir_all(&path).await?;
    Ok(())
}

pub async fn delete(state: &State, rel: &str) -> Res<()> {
    let (root, path) = resolve(state, rel)?;
    if path == root {
        return Err(AppError::bad("refusing to delete the root directory"));
    }
    let meta = tokio::fs::symlink_metadata(&path).await?;
    if meta.is_dir() {
        tokio::fs::remove_dir_all(&path).await?;
    } else {
        tokio::fs::remove_file(&path).await?;
    }
    Ok(())
}

pub async fn rename(state: &State, rel: &str, to_rel: &str) -> Res<()> {
    let (root, from) = resolve(state, rel)?;
    let (_, to) = resolve(state, to_rel)?;
    if from == root || to == root {
        return Err(AppError::bad("cannot rename the root directory"));
    }
    if to.exists() {
        return Err(AppError::bad("destination already exists"));
    }
    if let Some(parent) = to.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::rename(&from, &to).await?;
    Ok(())
}

pub async fn chmod(state: &State, rel: &str, mode: u32) -> Res<()> {
    if mode > 0o7777 {
        return Err(AppError::bad("invalid mode"));
    }
    let (_, path) = resolve(state, rel)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).await?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

pub async fn copy_path(state: &State, from_rel: &str, to_rel: &str) -> Res<()> {
    let (_, from) = resolve(state, from_rel)?;
    let (_, to) = resolve(state, to_rel)?;
    if to.exists() {
        return Err(AppError::bad("destination already exists"));
    }
    if from.is_dir() {
        copy_dir(&from, &to).await?;
    } else {
        if let Some(parent) = to.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::copy(&from, &to).await?;
    }
    Ok(())
}

fn copy_dir<'a>(
    from: &'a Path,
    to: &'a Path,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Res<()>> + Send + 'a>> {
    Box::pin(async move {
        tokio::fs::create_dir_all(to).await?;
        let mut stack = vec![(from.to_path_buf(), to.to_path_buf())];
        while let Some((src, dst)) = stack.pop() {
            let mut rd = tokio::fs::read_dir(&src).await?;
            while let Some(ent) = rd.next_entry().await? {
                let ft = ent.file_type().await?;
                let target = dst.join(ent.file_name());
                if ft.is_dir() {
                    tokio::fs::create_dir_all(&target).await?;
                    stack.push((ent.path(), target));
                } else if ft.is_file() {
                    tokio::fs::copy(ent.path(), &target).await?;
                }
            }
        }
        Ok(())
    })
}

pub async fn tree(state: &State, rel: &str, max_depth: usize) -> Res<Vec<FileEntry>> {
    let (_, dir) = resolve(state, rel)?;
    let mut out = Vec::new();
    collect(&dir, rel, 0, max_depth, &mut out).await?;
    Ok(out)
}

fn collect<'a>(
    dir: &'a Path,
    rel: &'a str,
    depth: usize,
    max_depth: usize,
    out: &'a mut Vec<FileEntry>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Res<()>> + Send + 'a>> {
    Box::pin(async move {
        if depth > max_depth {
            return Ok(());
        }
        let mut rd = tokio::fs::read_dir(dir).await?;
        while let Some(ent) = rd.next_entry().await? {
            let ft = ent.file_type().await?;
            let name = ent.file_name().to_string_lossy().to_string();
            let meta = ent.metadata().await?;
            let path = rel_join(rel, &name);
            out.push(FileEntry {
                name: name.clone(),
                path: path.clone(),
                is_dir: ft.is_dir(),
                size: meta.len(),
                modified: 0,
                mode: 0,
                symlink: ft.is_symlink(),
            });
            if ft.is_dir() && depth < max_depth && name != ".git" && name != "node_modules" {
                collect(&ent.path(), &path, depth + 1, max_depth, out).await?;
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Arc;

    /// A throwaway state whose files root is a fresh temp directory.
    fn temp_state(name: &str) -> (State, PathBuf) {
        // reqwest's rustls backend needs a process-wide provider, which main
        // installs at startup; tests install it themselves.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let dir = std::env::temp_dir().join(format!("rspanel-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let data_dir = dir.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let mut cfg: crate::model::config::Config =
            serde_json::from_value(serde_json::json!({})).unwrap();
        cfg.files_root = dir.join("root").to_string_lossy().to_string();
        cfg.data_dir = data_dir.to_string_lossy().to_string();
        std::fs::create_dir_all(&cfg.files_root).unwrap();
        let state = Arc::new(crate::model::config::AppState {
            db: crate::model::db::Db::open(&data_dir.join("rspanel.sqlite")).unwrap(),
            cfg,
            start: std::time::Instant::now(),
            docker: reqwest::Client::new(),
            http: reqwest::Client::new(),
            sessions: crate::model::auth::SessionStore::new(),
            terminal_user: None,
            sampler: std::sync::Mutex::new(crate::model::sysmon::Sampler::new()),
        });
        (state, dir)
    }

    #[test]
    fn resolve_blocks_traversal() {
        let (state, dir) = temp_state("traversal");
        assert!(resolve(&state, "../etc/passwd").is_err());
        assert!(resolve(&state, "a/../../etc").is_err());
        // A normal nested path resolves inside the root.
        let (root, p) = resolve(&state, "a/b.txt").unwrap();
        assert_eq!(root, dir.join("root").canonicalize().unwrap());
        assert!(p.starts_with(&root));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn root_is_reported_as_configured() {
        let (state, dir) = temp_state("root");
        assert_eq!(root(&state), dir.join("root").to_string_lossy());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn create_only_refuses_existing_file() {
        let (state, dir) = temp_state("create-only");
        write_file(&state, "a.txt", b"one", false).await.unwrap();
        assert!(write_file(&state, "a.txt", b"two", true).await.is_err());
        // Editing an existing file is still allowed without create_only.
        write_file(&state, "a.txt", b"two", false).await.unwrap();
        assert_eq!(tokio::fs::read(dir.join("root/a.txt")).await.unwrap(), b"two");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
