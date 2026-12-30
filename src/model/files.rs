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

/// Full path of an existing folder that the file manager shows.
pub fn folder(state: &State, rel: &str) -> Res<String> {
    let p = resolve(&Fs::for_request(state)?, rel)?.1;
    if !p.is_dir() {
        return Err(AppError::bad("this folder does not exist"));
    }
    p.into_os_string().into_string().map_err(|_| AppError::bad("the name of this folder cannot be used here"))
}

/// Where a website's folder is in the file manager, when it can be opened there.
pub fn folder_of(fs: &Fs, name: &str, root: &str) -> Option<String> {
    if let Some(m) = &fs.mounts {
        return m.iter().any(|(n, _)| n == name).then(|| name.to_string());
    }
    let dir = Path::new(root).canonicalize().ok().filter(|d| d.is_dir())?;
    let base = fs.root.canonicalize().ok()?;
    if fs.denied(&dir) {
        return None;
    }
    dir.strip_prefix(base).ok().map(|p| p.to_string_lossy().to_string())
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
    // A link that points nowhere exists too: following it on write would create
    // a file wherever it points.
    let canon = if there(&candidate) {
        candidate.canonicalize()
    } else {
        let mut existing = candidate.clone();
        let mut suffix: Vec<std::ffi::OsString> = Vec::new();
        while !there(&existing) {
            let Some(name) = existing.file_name() else {
                break;
            };
            suffix.push(name.to_os_string());
            if !existing.pop() {
                break;
            }
        }
        let mut base = existing.canonicalize().map_err(|e| AppError::bad(format!("path: {e}")))?;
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

/// Like [`resolve`], but a link stays the link itself instead of becoming what
/// it points to: deleting or moving a link must not touch its target.
pub fn resolve_entry(fs: &Fs, rel: &str) -> Res<(PathBuf, PathBuf)> {
    let t = rel.trim_matches('/');
    let (parent, name) = t.rsplit_once('/').unwrap_or(("", t));
    if name.is_empty() || name == "." || name == ".." || (parent.is_empty() && fs.mounts.is_some()) {
        return resolve(fs, rel);
    }
    let (root, dir) = resolve(fs, parent)?;
    let path = dir.join(name);
    if path.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
        return Ok((root, path));
    }
    resolve(fs, rel)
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
    if create_only && there(&path) {
        return Err(AppError::bad("a file or folder with that name already exists"));
    }
    std::io::Write::write_all(&mut open_new(&path, create_only)?, data)?;
    Ok(())
}

pub async fn mkdir(fs: &Fs, rel: &str) -> Res<()> {
    let (_, path) = resolve(fs, rel)?;
    make_dirs(&path)?;
    Ok(())
}

pub async fn delete(fs: &Fs, rel: &str) -> Res<()> {
    let (root, path) = resolve_entry(fs, rel)?;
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
    let (root, from) = resolve_entry(fs, rel)?;
    let (_, to) = resolve(fs, to_rel)?;
    if from == root || to == root {
        return Err(AppError::bad("cannot rename the root directory"));
    }
    fs.whole(&from)?;
    if there(&to) {
        return Err(AppError::bad("destination already exists"));
    }
    if let Some(parent) = to.parent() {
        make_dirs(parent)?;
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
    if there(&to) {
        return Err(AppError::bad("destination already exists"));
    }
    if from.is_dir() && to.starts_with(&from) {
        return Err(AppError::bad("a folder cannot be copied into itself"));
    }
    if from.is_dir() {
        copy_dir(&from, &to).await?;
        adopt(&to);
        settle(&to, folder_owner(&to))?;
    } else {
        use std::os::unix::fs::PermissionsExt;
        if let Some(parent) = to.parent() {
            make_dirs(parent)?;
        }
        tokio::fs::copy(&from, &to).await?;
        adopt(&to);
        let mode = std::fs::metadata(&to)?.permissions().mode();
        if mode & 0o6000 != 0 {
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(mode & 0o1777))?;
        }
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
    async fn links_are_not_followed_when_changing_things() {
        use std::os::unix::fs::symlink;
        let (fs, dir) = temp_fs("links");
        let root = dir.join("root");
        // A link to a file that does not exist yet must not create it.
        symlink(dir.join("outside.txt"), root.join("dangling")).unwrap();
        assert!(write_file(&fs, "dangling", b"x", false).await.is_err());
        assert!(mkdir(&fs, "dangling/a").await.is_err());
        assert!(!dir.join("outside.txt").exists());
        // Deleting or renaming a link leaves its target alone.
        std::fs::create_dir(root.join("data")).unwrap();
        std::fs::write(root.join("data/keep"), "1").unwrap();
        symlink(root.join("data"), root.join("link")).unwrap();
        rename(&fs, "link", "link2").await.unwrap();
        delete(&fs, "link2").await.unwrap();
        delete(&fs, "dangling").await.unwrap();
        assert!(root.join("data/keep").exists() && !there(&root.join("link2")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn archives_cannot_run_commands_or_leave_the_folder() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (fs, dir) = temp_fs("archives");
        let root = dir.join("root");
        // tar would run this name as an option.
        let evil = "--checkpoint-action=exec=touch owned";
        for n in ["--checkpoint=1", evil, "a.txt"] {
            std::fs::write(root.join(n), "hello").unwrap();
        }
        std::fs::set_permissions(root.join("a.txt"), std::fs::Permissions::from_mode(0o4755)).unwrap();
        archive(&fs, &["--checkpoint=1".into(), evil.into(), "a.txt".into()], "host:x.tar.gz").await.unwrap();
        assert!(!root.join("owned").exists() && root.join("host:x.tar.gz").exists());
        // A link waiting in the destination is replaced, not followed.
        std::fs::create_dir(root.join("out")).unwrap();
        std::fs::write(dir.join("target"), "safe").unwrap();
        symlink(dir.join("target"), root.join("out/a.txt")).unwrap();
        extract(&fs, "host:x.tar.gz", "out").await.unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("target")).unwrap(), "safe");
        assert_eq!(std::fs::read_to_string(root.join("out/a.txt")).unwrap(), "hello");
        assert_eq!(std::fs::metadata(root.join("out/a.txt")).unwrap().permissions().mode() & 0o6000, 0);
        assert_eq!(std::fs::read_dir(root.join("out")).unwrap().count(), 3);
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

/// True for anything with this name, including a link that points nowhere.
pub fn there(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// Who owns the folder, when that is not root and we are allowed to give files
/// away. What an administrator puts into a website then belongs to the website.
fn folder_owner(dir: &Path) -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    if unsafe { libc::geteuid() } != 0 {
        return None;
    }
    dir.metadata().ok().filter(|m| m.uid() != 0).map(|m| (m.uid(), m.gid()))
}

/// Give something new to the owner of the folder it is in.
pub fn adopt(path: &Path) {
    if let Some((u, g)) = path.parent().and_then(folder_owner) {
        let _ = std::os::unix::fs::lchown(path, Some(u), Some(g));
    }
}

/// Create the missing folders of a path; new ones get their parent's owner.
fn make_dirs(path: &Path) -> std::io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    if let Some(p) = path.parent() {
        make_dirs(p)?;
    }
    match std::fs::create_dir(path) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        r => {
            r?;
            adopt(path);
            Ok(())
        }
    }
}

/// Open a file for writing without following a link that took its place after
/// the path was checked.
pub fn open_new(path: &Path, must_be_new: bool) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(p) = path.parent() {
        make_dirs(p)?;
    }
    let new = !there(path);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).custom_flags(libc::O_NOFOLLOW);
    if must_be_new { o.create_new(true) } else { o.create(true).truncate(true) };
    let f = o.open(path)?;
    if new {
        adopt(path);
    }
    Ok(f)
}

/// Owner and safe modes for a tree that was just written: no set-user-ID or
/// set-group-ID program may appear with a new owner.
fn settle(dir: &Path, owner: Option<(u32, u32)>) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let (path, ft) = (e.path(), e.file_type()?);
        if let Some((u, g)) = owner {
            std::os::unix::fs::lchown(&path, Some(u), Some(g))?;
        }
        if ft.is_dir() {
            settle(&path, owner)?;
        } else if ft.is_file() {
            let mode = e.metadata()?.permissions().mode();
            if mode & 0o6000 != 0 {
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode & 0o1777))?;
            }
        }
    }
    Ok(())
}

/// Move everything in `from` into `to`. Real folders are merged; files and
/// links with the same name are replaced.
fn merge(from: &Path, to: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let old = dst.symlink_metadata().ok().map(|m| m.file_type());
        match (e.file_type()?.is_dir(), old) {
            (true, Some(o)) if o.is_dir() => merge(&src, &dst)?,
            (true, Some(_)) => {
                std::fs::remove_file(&dst)?;
                std::fs::rename(&src, &dst)?;
            }
            (false, Some(o)) if o.is_dir() => return Err(std::io::Error::other(format!("{} is a folder here but a file in the archive", dst.display()))),
            _ => std::fs::rename(&src, &dst)?,
        }
    }
    Ok(())
}

/// Create a `.tar.gz` archive of one or more entries under the managed root.
/// `dest_rel` must be inside the root and must not already exist. Returns the
/// archive path relative to the root.
pub async fn archive(fs: &Fs, paths: &[String], dest_rel: &str) -> Res<String> {
    use std::time::Duration;
    let (root, dest) = resolve(fs, dest_rel)?;
    if there(&dest) {
        return Err(AppError::bad("destination already exists"));
    }
    if paths.is_empty() {
        return Err(AppError::bad("select at least one file or folder"));
    }
    // Names come from whoever fills the folder: "--" and "--force-local" keep
    // tar from reading one as an option or as a remote host.
    // Validate every source and collect paths relative to the root so tar
    // never sees an absolute path or `..`.
    let mut rels: Vec<String> = Vec::new();
    for p in paths {
        let (_, src) = resolve_entry(fs, p)?;
        if !there(&src) {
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
    let mut args: Vec<String> = vec!["--force-local".into(), "-czf".into(), format!("./{dest_name}"), "-C".to_string(), root.to_string_lossy().to_string(), "--".into()];
    args.extend(rels.clone());
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    // tar writes relative to dest's parent directory.
    let parent = dest.parent().unwrap_or(&root);
    let out = crate::model::cmd::run_in(parent, "tar", &refs, Duration::from_secs(300)).await?;
    if !out.success {
        let _ = tokio::fs::remove_file(&dest).await;
        return Err(AppError::bad(format!("tar failed: {}", out.error_text())));
    }
    adopt(&dest);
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
    if there(&dest) && !dest.is_dir() {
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
    let zip = lower.ends_with(".zip");
    let src_s = src.to_string_lossy().to_string();
    let listing = if zip {
        crate::model::cmd::run("unzip", &["-Z1", &src_s], Duration::from_secs(60)).await?
    } else {
        crate::model::cmd::run("tar", &["--force-local", "-tf", &src_s], Duration::from_secs(300)).await?
    };
    if !listing.success {
        return Err(AppError::bad(format!("cannot read archive: {}", listing.error_text())));
    }
    if let Some(e) = listing.stdout.lines().map(str::trim).find(|e| e.starts_with('/') || e.split('/').any(|c| c == "..")) {
        return Err(AppError::bad(format!("archive contains an unsafe path: {e}")));
    }
    let fresh = !there(&dest);
    tokio::fs::create_dir_all(&dest).await?;
    if fresh {
        adopt(&dest);
    }
    // Unpack into a closed folder first and move the result into place, so
    // links that are already in the destination are replaced, never followed.
    let stage = dest.join(format!(".rspanel-extract-{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&stage)?;
    let result = async {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stage, std::fs::Permissions::from_mode(0o700))?;
        let stage_s = stage.to_string_lossy().to_string();
        let limit = Duration::from_secs(600);
        let out = if zip {
            crate::model::cmd::run("unzip", &["-o", "-q", &src_s, "-d", &stage_s], limit).await?
        } else {
            crate::model::cmd::run("tar", &["--force-local", "--no-same-owner", "--no-same-permissions", "-xf", &src_s, "-C", &stage_s], limit).await?
        };
        if !out.success {
            return Err(AppError::bad(format!("extract failed: {}", out.error_text())));
        }
        let (stage, dest) = (stage.clone(), dest.clone());
        tokio::task::spawn_blocking(move || {
            settle(&stage, folder_owner(&dest))?;
            merge(&stage, &dest)
        })
        .await
        .map_err(|e| AppError::bad(e.to_string()))?
        .map_err(|e| AppError::bad(format!("extract failed: {e}")))
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&stage).await;
    result?;
    Ok(dest_rel.trim_matches('/').to_string())
}
