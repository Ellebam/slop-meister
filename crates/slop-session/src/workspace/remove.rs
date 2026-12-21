use super::{home, location, occupants, verify};
use crate::{
    clients,
    launch::{input, pin},
    plots, repository, slots,
};
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, state};
use slop_spine::ship::git;
use std::{
    fs,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

fn scope(ws: &Path) -> Result<Option<&Path>, String> {
    let parent = ws.parent().ok_or("missing workspace parent")?;
    if !ws.is_absolute()
        || ws
            .file_name()
            .and_then(|n| n.to_str())
            .is_none_or(|n| !plots::name(n))
        || parent.canonicalize().ok().as_deref() != Some(parent)
        || ws.is_symlink()
    {
        return Err("unsafe workspace path".into());
    }
    let base = PathBuf::from(std::env::var_os("HOME").ok_or("missing HOME")?);
    if parent == input::sessions(&base)? {
        if ws.join(".git").symlink_metadata().is_ok() {
            return Err("unexpected Git directory".into());
        }
        return Ok(None);
    }
    let repo = parent
        .parent()
        .filter(|r| r.join(".worktrees") == parent)
        .ok_or("not a managed worktree")?;
    if Path::new(&git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?) != repo.join(".git")
    {
        return Err("not a main checkout".into());
    }
    Ok(Some(repo))
}

fn checked(
    ws: &Path,
    force: bool,
    git_tree: bool,
    caller: Option<&Value>,
) -> Result<(u64, u64), String> {
    let m = ws.symlink_metadata().map_err(|_| "missing workspace")?;
    if !m.is_dir()
        || m.uid() != rustix::process::getuid().as_raw()
        || ws.canonicalize().ok().as_deref() != Some(ws)
        || std::env::current_dir()
            .map_err(|_| "missing working directory")?
            .starts_with(ws)
    {
        return Err("foreign workspace or caller inside workspace".into());
    }
    let path = location(ws)?.join("issue.json");
    match state::load::<Value>(&path) {
        Ok(row)
            if row["workspace"] == json!(ws)
                && matches!(row["phase"].as_str(), Some("closed" | "released")) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        _ => return Err("active or uncertain issue claim".into()),
    }
    if occupants(ws)? != caller.into_iter().cloned().collect::<Vec<_>>() {
        return Err("workspace occupied".into());
    }
    if git_tree
        && !force
        && !git(
            ws,
            &["status", "--porcelain", "-z", "--untracked-files=all"],
        )?
        .is_empty()
    {
        return Err("workspace contains unsaved work".into());
    }
    Ok((m.dev(), m.ino()))
}

fn nested(ws: &Path, allowed: &[PathBuf]) -> Result<(), String> {
    let mut stack = vec![ws.to_owned()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(|_| "cannot inspect workspace")? {
            let entry = entry.map_err(|_| "cannot inspect workspace entry")?;
            if entry.file_name() == ".git" {
                if !allowed.contains(&dir) {
                    return Err(format!(
                        "nested checkout must be removed separately: {}",
                        repository::sanitize(&dir.to_string_lossy())
                    ));
                }
            } else if entry.file_type().map_err(|_| "unknown entry")?.is_dir() {
                stack.push(entry.path())
            }
        }
    }
    Ok(())
}

fn make_writable_fd(
    fd: &rustix::fd::OwnedFd,
    display: &Path,
    uid: u32,
    expected_id: Option<(u64, u64)>,
    depth: usize,
) -> Result<(), String> {
    use rustix::fs::{Dir, Mode, OFlags, fchmod, fstat, openat};
    use rustix::io::Errno;

    if depth > 128 {
        return Err(format!(
            "directory nesting too deep before removal: {}",
            repository::sanitize(&display.to_string_lossy())
        ));
    }
    let st = fstat(fd).map_err(|e| {
        format!(
            "cannot inspect {} before removal: {}",
            repository::sanitize(&display.to_string_lossy()),
            repository::sanitize(&e.to_string())
        )
    })?;
    if let Some((dev, ino)) = expected_id
        && (st.st_dev as u64, st.st_ino as u64) != (dev, ino)
    {
        return Err("workspace replaced".into());
    }
    let mode = (st.st_mode as u32) & 0o7777;
    if mode & 0o700 != 0o700 {
        if st.st_uid != uid {
            return Err(format!(
                "cannot make directory owned by another user writable before removal: {}",
                repository::sanitize(&display.to_string_lossy())
            ));
        }
        let target = Mode::from_raw_mode((mode | 0o700) as _);
        fchmod(fd, target).map_err(|e| {
            format!(
                "cannot make {} writable before removal: {}",
                repository::sanitize(&display.to_string_lossy()),
                repository::sanitize(&e.to_string())
            )
        })?;
    }
    let mut names = Vec::new();
    let mut reader = Dir::read_from(fd).map_err(|e| {
        format!(
            "cannot inspect {} before removal: {}",
            repository::sanitize(&display.to_string_lossy()),
            repository::sanitize(&e.to_string())
        )
    })?;
    for entry in &mut reader {
        let entry = entry.map_err(|e| {
            format!(
                "cannot inspect workspace entry in {}: {}",
                repository::sanitize(&display.to_string_lossy()),
                repository::sanitize(&e.to_string())
            )
        })?;
        let name = entry.file_name();
        if name.to_bytes() == b"." || name.to_bytes() == b".." {
            continue;
        }
        if entry.file_type() == rustix::fs::FileType::Directory
            || entry.file_type() == rustix::fs::FileType::Unknown
        {
            names.push(name.to_owned());
        }
    }
    drop(reader);
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    for name in names {
        let child_path = display.join(std::ffi::OsStr::from_bytes(name.as_bytes()));
        match openat(fd, name.as_c_str(), flags, Mode::empty()) {
            Ok(child_fd) => make_writable_fd(&child_fd, &child_path, uid, None, depth + 1)?,
            Err(Errno::NOTDIR | Errno::LOOP | Errno::NOENT) => continue,
            Err(e) => {
                return Err(format!(
                    "cannot inspect {} before removal: {}",
                    repository::sanitize(&child_path.to_string_lossy()),
                    repository::sanitize(&e.to_string())
                ));
            }
        }
    }
    Ok(())
}

fn make_writable(root: &Path, expected_id: Option<(u64, u64)>) -> Result<(), String> {
    use rustix::fs::{Mode, OFlags, open};

    let uid = rustix::process::getuid().as_raw();
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = open(root, flags, Mode::empty()).map_err(|e| {
        format!(
            "cannot inspect {} before removal: {}",
            repository::sanitize(&root.to_string_lossy()),
            repository::sanitize(&e.to_string())
        )
    })?;
    make_writable_fd(&fd, root, uid, expected_id, 0)
}

fn worktree_locked(root: &Path, ws: &Path) -> Result<(), String> {
    let git_dir = PathBuf::from(git(ws, &["rev-parse", "--absolute-git-dir"])?);
    if git_dir.join("locked").symlink_metadata().is_ok() {
        let safe_root = clients::quote(&repository::sanitize(&root.to_string_lossy()));
        let safe_ws = clients::quote(&repository::sanitize(&ws.to_string_lossy()));
        return Err(format!(
            "worktree is locked; unlock with: git -C {safe_root} worktree unlock {safe_ws}"
        ));
    }
    Ok(())
}

pub(crate) fn rollback_worktree(
    repo: &Path,
    ws: &Path,
    branch: &str,
    baseline: &str,
    expected_id: (u64, u64),
) -> Result<(), String> {
    make_writable(ws, Some(expected_id))?;
    git(
        repo,
        &["worktree", "remove", ws.to_str().ok_or("invalid path")?],
    )?;
    git(
        repo,
        &[
            "update-ref",
            "-d",
            &format!("refs/heads/{branch}"),
            baseline,
        ],
    )?;
    Ok(())
}

pub(crate) fn rollback_directory(ws: &Path, expected_id: (u64, u64)) -> Result<(), String> {
    make_writable(ws, Some(expected_id))?;
    let meta = ws.symlink_metadata().map_err(|_| "missing workspace")?;
    if meta.file_type().is_symlink()
        || !meta.is_dir()
        || meta.uid() != rustix::process::getuid().as_raw()
        || (meta.dev(), meta.ino()) != expected_id
    {
        return Err("workspace replaced".into());
    }
    fs::remove_dir_all(ws).map_err(|_| "failed to remove directory session")?;
    Ok(())
}

pub(crate) fn remove(
    ws: &Path,
    force: bool,
    slot: Option<(&str, Option<&str>)>,
) -> Result<Value, String> {
    execute(ws, force, slot, None)
}
pub(super) fn execute(
    ws: &Path,
    force: bool,
    slot: Option<(&str, Option<&str>)>,
    retiring: Option<(&Value, &str, bool)>,
) -> Result<Value, String> {
    let repo = scope(ws)?;
    let name = ws.file_name().unwrap().to_str().unwrap();
    let state_dir = home()?.state();
    pin::ensure(&state_dir)?;
    let locks = state_dir.join("launch-locks");
    pin::ensure(&locks)?;
    let _guard = Lock::acquire(&locks.join(name)).map_err(|_| "workspace busy")?;
    let s = verify(ws)?;
    if s["directory"] != repo.is_none() || s.get("task").is_some_and(|v| v != name) {
        return Err("wrong session type or name".into());
    }
    let stop = retiring.is_some_and(|(_, _, stop)| stop);
    let (rows, absent_companions) = if let Some(repo) = repo {
        repository::registered(repo, ws, name)?;
        if stop {
            (repository::members(ws, &s)?, vec![])
        } else {
            repository::removable_members(ws, &s)?
        }
    } else {
        (vec![json!({"worktree":ws})], vec![])
    };
    let slot = if retiring.is_some() && s["allocation"] == ".slot.env" {
        Some((s["plot"].as_str().ok_or("missing plot")?, None))
    } else {
        slot
    };
    let mut paths = Vec::new();
    let mut checked_rows = Vec::new();
    for row in rows.iter().rev().filter(|_| !stop) {
        let path = Path::new(row["worktree"].as_str().ok_or("missing worktree")?);
        let id = checked(
            path,
            force,
            repo.is_some(),
            retiring.filter(|_| path == ws).map(|r| r.0),
        )?;
        if let Some(root) = row["repository"].as_str() {
            worktree_locked(Path::new(root), path)?;
        }
        paths.push(path.to_owned());
        checked_rows.push((path, id, row["repository"].as_str()));
    }
    if !stop {
        nested(ws, &paths)?;
    }
    let allocation = if stop {
        None
    } else if let Some((plot, wanted)) = slot {
        if s["plot"] != plot || s["allocation"] != ".slot.env" {
            return Err("foreign allocation".into());
        }
        Some(slots::owned(
            repo.ok_or("slot requires repository")?,
            ws,
            plot,
            wanted,
        )?)
    } else {
        if !s["allocation"].is_null() || ws.join(".slot.env").symlink_metadata().is_ok() {
            return Err("release allocated workspace with slot down".into());
        }
        None
    };
    if !stop {
        let index = pin::lock_index(&state_dir)?;
        for &(path, (dev, ino), _) in &checked_rows {
            pin::check_removable(&index, path, dev, ino)?;
        }
    }
    for companion in &absent_companions {
        pin::retire_absent(companion)?;
    }
    if let Some((worker, handle, _)) = retiring {
        super::retire::disconnect(ws, handle, worker)?;
        let home = PathBuf::from(std::env::var_os("HOME").ok_or("missing home")?);
        clients::stop(ws, &home, name, Some(handle))?;
        if stop {
            return Ok(json!({"stopped":true}));
        }
    }
    if let Some(slot) = &allocation {
        slot.stop()?;
    }
    for (path, (dev, ino), root) in checked_rows {
        if checked(path, force, root.is_some(), None)? != (dev, ino) {
            return Err("workspace replaced".into());
        }
        if let Some(root) = root {
            let root = Path::new(root);
            repository::registered(root, path, name)?;
            worktree_locked(root, path)?;
            make_writable(path, Some((dev, ino)))?;
            if let Err(err) = git(
                root,
                &[
                    "worktree",
                    "remove",
                    "--force",
                    path.to_str().ok_or("invalid path")?,
                ],
            ) {
                let still_registered = git(root, &["worktree", "list", "--porcelain", "-z"])
                    .map(|list| {
                        list.split('\0')
                            .any(|v| v == format!("worktree {}", path.display()))
                    })
                    .unwrap_or(true);
                if still_registered {
                    return Err(format!(
                        "cannot remove worktree {}: {err}. Inspect worktree locks or permissions and retry.",
                        repository::sanitize(&path.to_string_lossy())
                    ));
                }
                // Git already removed its worktree metadata; verify the directory identity before cleanup
                // so no replacement directory is touched and no half-removed worktree remains.
                match path.symlink_metadata() {
                    Ok(meta)
                        if !meta.file_type().is_symlink()
                            && meta.is_dir()
                            && meta.uid() == rustix::process::getuid().as_raw()
                            && (meta.dev(), meta.ino()) == (dev, ino) =>
                    {
                        make_writable(path, Some((dev, ino)))?;
                        fs::remove_dir_all(path).map_err(|e| {
                            format!(
                                "Git removed worktree metadata, but deleting {} failed ({}). Inspect the directory before removing it.",
                                repository::sanitize(&path.to_string_lossy()),
                                repository::sanitize(&e.to_string())
                            )
                        })?;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    _ => return Err("workspace replaced".into()),
                }
            }
        } else {
            make_writable(path, Some((dev, ino)))?;
            fs::remove_dir_all(path).map_err(|_| "failed to remove directory session")?;
        }
        if !path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Err("workspace removal unconfirmed".into());
        }
        {
            let retire = || -> Result<(), String> {
                let index = pin::lock_index(&state_dir)?;
                pin::removed(&index, path, dev, ino)
            };
            retire().map_err(|e| {
                let q = clients::quote(&repository::sanitize(&ws.to_string_lossy()));
                let hint = if path == ws {
                    format!("slop workspace forget {q}")
                } else {
                    format!("slop workspace remove {q}")
                };
                format!(
                    "{e}; directory was removed, retire the remaining launch reference with: {hint}"
                )
            })?;
        }
    }
    if let Some(slot) = allocation {
        slot.release()?;
    }
    Ok(json!({"workspace":ws,"removed":true,"branches_kept":true}))
}

pub(crate) fn forget(ws: &Path) -> Result<Value, String> {
    let repo = scope(ws)?;
    let arg = ws.to_str().ok_or("invalid worktree")?;
    if !ws
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Err("cannot forget live or registered workspace".into());
    }
    if let Some(repo) = repo {
        if git(repo, &["worktree", "list", "--porcelain", "-z"])?
            .split('\0')
            .any(|v| v == format!("worktree {arg}"))
        {
            return Err("cannot forget live or registered workspace".into());
        }
        let list = clients::orca(&["repo", "list"])?;
        let mut ids = list["repos"]
            .as_array()
            .ok_or("missing Orca inventory")?
            .iter()
            .filter(|r| r["path"] == json!(repo));
        if let Some(row) = ids.next() {
            let id = row["id"]
                .as_str()
                .filter(|_| ids.next().is_none())
                .ok_or("ambiguous Orca repository")?;
            git(
                repo,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "--detach",
                    "--no-checkout",
                    arg,
                    "HEAD",
                ],
            )?;
            let selector = format!("id:{id}::{arg}");
            let result =
                clients::orca(&["worktree", "show", "--worktree", &selector]).and_then(|_| {
                    clients::orca(&["worktree", "rm", "--worktree", &selector, "--force"])
                });
            if ws.exists() {
                git(repo, &["worktree", "remove", arg])?;
            }
            result?;
        }
    }
    pin::retire_absent(ws)?;
    Ok(json!({"forgotten":ws}))
}
