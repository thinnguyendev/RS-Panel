use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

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

/// What one request may reach.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Fs {
    pub root: PathBuf,
    /// For a sub account: its own sites, shown as folders of the top level.
    /// Nothing outside of them can be opened.
    pub mounts: Option<Vec<(String, PathBuf)>>,
    /// Folders that must stay closed (private accounts).
    pub deny: Vec<PathBuf>,
}

impl Fs {
    pub fn for_request(state: &State) -> Res<Fs> {
        let root = PathBuf::from(root(state));
        let mut fs = Fs { root, mounts: None, deny: crate::model::access::private_roots(state)? };
        if let Some(a) = crate::model::access::sub() {
            fs.mounts = Some(crate::model::isolate::roots(state, a.id)?);
        }
        Ok(fs)
    }

    fn denied(&self, path: &Path) -> bool {
        self.deny.iter().any(|d| path.starts_with(d))
    }

    /// For actions on a whole tree: nothing closed may be inside it.
    fn whole(&self, path: &Path) -> Res<()> {
        if self.deny.iter().any(|d| d.starts_with(path)) {
            return Err(AppError::bad("this folder contains files of a private account"));
        }
        Ok(())
    }
}

/// The managed root as the browser should display it.
pub fn root(state: &State) -> String {
    if crate::model::rootmode::load(state).files {
        return "/".into();
    }
    state.cfg.files_root.clone()
}

/// Join a user-supplied relative path to the configured root and guarantee the
/// result stays inside it (defeats `..`, absolute paths and symlink escapes).
/// Returns the folder that contains it all and the resolved path.
pub fn resolve(fs: &Fs, rel: &str) -> Res<(PathBuf, PathBuf)> {
    let mut trimmed = rel.trim_start_matches('/');
    if trimmed.split('/').any(|c| c == "..") {
        return Err(AppError::bad("path traversal is not allowed"));
    }
    let root = match &fs.mounts {
        None => fs.root.clone(),
        Some(mounts) => {
            let (first, rest) = trimmed.split_once('/').unwrap_or((trimmed, ""));
            trimmed = rest.trim_start_matches('/');
            mounts
                .iter()
                .find(|(n, _)| n == first)
                .map(|(_, p)| p.clone())
                .ok_or_else(|| AppError::bad("open one of your websites first"))?
        }
    };
    if !root.exists() {
        return Err(AppError::bad(format!("the folder {} does not exist", root.display())));
    }
    let root_canon = root.canonicalize().map_err(|e| AppError::bad(format!("files root: {e}")))?;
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
    if fs.denied(&canon) {
        return Err(AppError::new(axum::http::StatusCode::FORBIDDEN, "this folder belongs to a private account"));
    }
    Ok((root_canon, canon))
}

/// Every file operation of the API. Sub accounts run it in a separate process
/// under their own Linux user, so the kernel enforces the limits as well.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Op {
    List { path: String },
    Tree { path: String },
    Read { path: String },
    Write { path: String, content: String, create_only: bool },
    Mkdir { path: String },
    Delete { path: String },
    Rename { from: String, to: String },
    Chmod { path: String, mode: u32 },
    Copy { from: String, to: String },
    Archive { paths: Vec<String>, dest: String },
    Extract { path: String, dest: String },
    /// Size of a file about to be sent.
    Stat { path: String },
}

pub async fn exec(state: &State, op: Op) -> Res<Value> {
    let fs = Fs::for_request(state)?;
    match crate::model::access::sub() {
        Some(a) => crate::model::isolate::file_op(state, &a, &fs, &op).await,
        None => run(&fs, op).await,
    }
}

pub async fn run(fs: &Fs, op: Op) -> Res<Value> {
    let ok = json!({ "ok": true });
    Ok(match op {
        Op::List { path } => json!({ "path": path, "root": if fs.mounts.is_some() { String::new() } else { fs.root.to_string_lossy().trim_end_matches('/').to_string() }, "entries": list(fs, &path).await? }),
        Op::Tree { path } => json!({ "path": path, "entries": tree(fs, &path, 3).await? }),
        Op::Read { path } => {
            let data = read_file(fs, &path, 2 * 1024 * 1024).await?;
            json!({ "path": path, "content": String::from_utf8_lossy(&data), "binary": std::str::from_utf8(&data).is_err() })
        }
        Op::Write { path, content, create_only } => write_file(fs, &path, content.as_bytes(), create_only).await.map(|_| ok)?,
        Op::Mkdir { path } => mkdir(fs, &path).await.map(|_| ok)?,
        Op::Delete { path } => delete(fs, &path).await.map(|_| ok)?,
        Op::Rename { from, to } => rename(fs, &from, &to).await.map(|_| ok)?,
        Op::Chmod { path, mode } => chmod(fs, &path, mode).await.map(|_| ok)?,
        Op::Copy { from, to } => copy_path(fs, &from, &to).await.map(|_| ok)?,
        Op::Archive { paths, dest } => json!({ "ok": true, "path": archive(fs, &paths, &dest).await? }),
        Op::Extract { path, dest } => json!({ "ok": true, "path": extract(fs, &path, &dest).await? }),
        Op::Stat { path } => {
            let (_, p) = resolve(fs, &path)?;
            let m = tokio::fs::metadata(&p).await.map_err(|_| AppError::new(axum::http::StatusCode::NOT_FOUND, "file not found"))?;
            if !m.is_file() {
                return Err(AppError::bad("not a file"));
            }
            json!({ "size": m.len() })
        }
    })
}

pub async fn list(fs: &Fs, rel: &str) -> Res<Vec<FileEntry>> {
    if let (Some(mounts), true) = (&fs.mounts, rel.trim_matches('/').is_empty()) {
        return Ok(mounts
            .iter()
            .map(|(n, p)| {
                let at = std::fs::metadata(p).and_then(|m| m.modified()).ok();
                let modified = at.and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
                FileEntry { name: n.clone(), path: n.clone(), is_dir: true, size: 0, modified, mode: 0o755, symlink: false }
            })
            .collect());
    }
    let (_, dir) = resolve(fs, rel)?;
    if !dir.is_dir() {
        return Err(AppError::bad("not a directory"));
    }
    let mut rd = tokio::fs::read_dir(&dir).await?;
    let mut out = Vec::new();
    while let Some(ent) = rd.next_entry().await? {
        if fs.denied(&ent.path()) {
            continue;
        }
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

pub async fn read_file(fs: &Fs, rel: &str, max_bytes: u64) -> Res<Vec<u8>> {
    let (_, path) = resolve(fs, rel)?;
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

pub async fn write_file(fs: &Fs, rel: &str, data: &[u8], create_only: bool) -> Res<()> {
    let (_, path) = resolve(fs, rel)?;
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

pub async fn mkdir(fs: &Fs, rel: &str) -> Res<()> {
    let (_, path) = resolve(fs, rel)?;
    tokio::fs::create_dir_all(&path).await?;
    Ok(())
}

pub async fn delete(fs: &Fs, rel: &str) -> Res<()> {
    let (root, path) = resolve(fs, rel)?;
    if path == root {
        return Err(AppError::bad("refusing to delete the root directory"));
    }
    fs.whole(&path)?;
    let meta = tokio::fs::symlink_metadata(&path).await?;
    if meta.is_dir() {
        tokio::fs::remove_dir_all(&path).await?;
    } else {
        tokio::fs::remove_file(&path).await?;
    }
    Ok(())
}

pub async fn rename(fs: &Fs, rel: &str, to_rel: &str) -> Res<()> {
    let (root, from) = resolve(fs, rel)?;
    let (_, to) = resolve(fs, to_rel)?;
    if from == root || to == root {
        return Err(AppError::bad("cannot rename the root directory"));
    }
    fs.whole(&from)?;
    if to.exists() {
        return Err(AppError::bad("destination already exists"));
    }
    if let Some(parent) = to.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::rename(&from, &to).await?;
    Ok(())
}

pub async fn chmod(fs: &Fs, rel: &str, mode: u32) -> Res<()> {
    if mode > 0o7777 {
        return Err(AppError::bad("invalid mode"));
    }
    let (_, path) = resolve(fs, rel)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).await?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

pub async fn copy_path(fs: &Fs, from_rel: &str, to_rel: &str) -> Res<()> {
    let (_, from) = resolve(fs, from_rel)?;
    let (_, to) = resolve(fs, to_rel)?;
    fs.whole(&from)?;
    if to.exists() {
        return Err(AppError::bad("destination already exists"));
    }
    if from.is_dir() && to.starts_with(&from) {
        return Err(AppError::bad("a folder cannot be copied into itself"));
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

pub async fn tree(fs: &Fs, rel: &str, max_depth: usize) -> Res<Vec<FileEntry>> {
    let (_, dir) = resolve(fs, rel)?;
    let mut out = Vec::new();
    collect(fs, &dir, rel, 0, max_depth, &mut out).await?;
    Ok(out)
}

fn collect<'a>(
    fs: &'a Fs,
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
            if fs.denied(&ent.path()) {
                continue;
            }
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
                collect(fs, &ent.path(), &path, depth + 1, max_depth, out).await?;
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_fs(name: &str) -> (Fs, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rspanel-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("root")).unwrap();
        (Fs { root: dir.join("root"), ..Default::default() }, dir)
    }

    #[tokio::test]
    async fn mounts_and_closed_folders() {
        let (mut fs, dir) = temp_fs("mounts");
        for d in ["root/a", "root/b/x"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let b = dir.join("root/b").canonicalize().unwrap();
        // An administrator does not see or touch a private site.
        fs.deny = vec![b.clone()];
        assert_eq!(list(&fs, "").await.unwrap().len(), 1);
        assert!(resolve(&fs, "b/x").is_err());
        assert!(fs.whole(&dir.join("root").canonicalize().unwrap()).is_err());
        std::os::unix::fs::symlink(&b, dir.join("root/a/link")).unwrap();
        assert!(resolve(&fs, "a/link/x").is_err());
        // A sub account sees its own sites only.
        let own = Fs { root: "/".into(), mounts: Some(vec![("b.com".into(), b.clone())]), deny: vec![] };
        assert_eq!(list(&own, "").await.unwrap()[0].name, "b.com");
        assert_eq!(resolve(&own, "b.com/x").unwrap().1, b.join("x"));
        assert!(resolve(&own, "a").is_err() && resolve(&own, "").is_err() && resolve(&own, "b.com/../a").is_err());
        std::os::unix::fs::symlink(dir.join("root/a"), b.join("out")).unwrap();
        assert!(resolve(&own, "b.com/out").is_err());
        assert!(delete(&own, "b.com").await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_blocks_traversal() {
        let (fs, dir) = temp_fs("traversal");
        assert!(resolve(&fs, "../etc/passwd").is_err());
        assert!(resolve(&fs, "a/../../etc").is_err());
        // A normal nested path resolves inside the root.
        let (root, p) = resolve(&fs, "a/b.txt").unwrap();
        assert_eq!(root, dir.join("root").canonicalize().unwrap());
        assert!(p.starts_with(&root));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn create_only_refuses_existing_file() {
        let (fs, dir) = temp_fs("create-only");
        write_file(&fs, "a.txt", b"one", false).await.unwrap();
        assert!(write_file(&fs, "a.txt", b"two", true).await.is_err());
        // Editing an existing file is still allowed without create_only.
        write_file(&fs, "a.txt", b"two", false).await.unwrap();
        assert_eq!(tokio::fs::read(dir.join("root/a.txt")).await.unwrap(), b"two");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Create a `.tar.gz` archive of one or more entries under the managed root.
/// `dest_rel` must be inside the root and must not already exist. Returns the
/// archive path relative to the root.
pub async fn archive(fs: &Fs, paths: &[String], dest_rel: &str) -> Res<String> {
    use std::time::Duration;
    let (root, dest) = resolve(fs, dest_rel)?;
    if dest.exists() {
        return Err(AppError::bad("destination already exists"));
    }
    if paths.is_empty() {
        return Err(AppError::bad("select at least one file or folder"));
    }
    // Validate every source and collect paths relative to the root so tar
    // never sees an absolute path or `..`.
    let mut rels: Vec<String> = Vec::new();
    for p in paths {
        let (_, src) = resolve(fs, p)?;
        if !src.exists() {
            return Err(AppError::bad(format!("not found: {p}")));
        }
        fs.whole(&src)?;
        if src == dest {
            return Err(AppError::bad("cannot archive the destination into itself"));
        }
        let rel = src
            .strip_prefix(&root)
            .map_err(|_| AppError::bad("path outside the managed root"))?
            .to_string_lossy()
            .to_string();
        if rel.is_empty() {
            return Err(AppError::bad("cannot archive the managed root itself"));
        }
        rels.push(rel);
    }
    let dest_name = dest
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "archive.tar.gz".into());
    let mut args: Vec<String> = vec!["-czf".into(), dest_name, "-C".to_string(), root.to_string_lossy().to_string()];
    args.extend(rels.clone());
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    // tar writes relative to dest's parent directory.
    let parent = dest.parent().unwrap_or(&root);
    let out = crate::model::cmd::run_in(parent, "tar", &refs, Duration::from_secs(300)).await?;
    if !out.success {
        let _ = tokio::fs::remove_file(&dest).await;
        return Err(AppError::bad(format!("tar failed: {}", out.error_text())));
    }
    Ok(dest_rel.trim_matches('/').to_string())
}

/// Extract an archive (`.tar.gz`, `.tgz`, `.tar`, `.zip`) into a folder under
/// the managed root. Refuses archives with entries that would escape the target.
pub async fn extract(fs: &Fs, archive_rel: &str, dest_rel: &str) -> Res<String> {
    use std::time::Duration;
    let (_, src) = resolve(fs, archive_rel)?;
    if !src.exists() || src.is_dir() {
        return Err(AppError::bad("archive not found"));
    }
    let (_, dest) = resolve(fs, dest_rel)?;
    if dest.exists() && !dest.is_dir() {
        return Err(AppError::bad("destination exists and is not a folder"));
    }
    let name = src
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let lower = name.to_lowercase();
    if !(lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar")
        || lower.ends_with(".zip"))
    {
        return Err(AppError::bad("unsupported archive type (use .tar.gz, .tgz, .tar or .zip)"));
    }
    // Refuse archives containing absolute or parent entries before touching disk.
    let src_s0 = src.to_string_lossy().to_string();
    let listing = if lower.ends_with(".zip") {
        crate::model::cmd::run("unzip", &["-Z1", &src_s0], Duration::from_secs(60)).await?
    } else if lower.ends_with(".tar") {
        crate::model::cmd::run("tar", &["-tf", &src_s0], Duration::from_secs(60)).await?
    } else {
        crate::model::cmd::run("tar", &["-tzf", &src_s0], Duration::from_secs(60)).await?
    };
    if !listing.success {
        return Err(AppError::bad(format!("cannot read archive: {}", listing.error_text())));
    }
    for entry in listing.stdout.lines() {
        let e = entry.trim();
        if e.is_empty() {
            continue;
        }
        if e.starts_with('/') || e.split('/').any(|c| c == "..") {
            return Err(AppError::bad(format!("archive contains an unsafe path: {e}")));
        }
    }
    tokio::fs::create_dir_all(&dest).await?;
    let dest_s = dest.to_string_lossy().to_string();
    let src_s = src.to_string_lossy().to_string();
    let out = if lower.ends_with(".zip") {
        crate::model::cmd::run("unzip", &["-o", "-q", &src_s, "-d", &dest_s], Duration::from_secs(300)).await?
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        crate::model::cmd::run("tar", &["-xzf", &src_s, "-C", &dest_s], Duration::from_secs(300)).await?
    } else {
        crate::model::cmd::run("tar", &["-xf", &src_s, "-C", &dest_s], Duration::from_secs(300)).await?
    };
    if !out.success {
        return Err(AppError::bad(format!("extract failed: {}", out.error_text())));
    }
    Ok(dest_rel.trim_matches('/').to_string())
}
