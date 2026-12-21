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
    os::unix::fs::MetadataExt,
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

fn make_writable(root: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let uid = rustix::process::getuid().as_raw();
    let mut stack = vec![root.to_owned()];
    while let Some(dir) = stack.pop() {
        let meta = dir.symlink_metadata().map_err(|e| {
            format!(
                "cannot inspect {} before removal: {}",
                repository::sanitize(&dir.to_string_lossy()),
                repository::sanitize(&e.to_string())
            )
        })?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        if meta.uid() != uid {
            return Err(format!(
                "cannot remove directory not owned by current user: {}",
                repository::sanitize(&dir.to_string_lossy())
            ));
        }
        let mode = meta.mode() & 0o7777;
        if mode & 0o700 != 0o700 {
            fs::set_permissions(&dir, fs::Permissions::from_mode(mode | 0o700)).map_err(|e| {
                format!(
                    "cannot make {} writable before removal: {}",
                    repository::sanitize(&dir.to_string_lossy()),
                    repository::sanitize(&e.to_string())
                )
            })?;
        }
        for entry in fs::read_dir(&dir).map_err(|e| {
            format!(
                "cannot inspect {} before removal: {}",
                repository::sanitize(&dir.to_string_lossy()),
                repository::sanitize(&e.to_string())
            )
        })? {
            let entry = entry.map_err(|e| {
                format!(
                    "cannot inspect workspace entry in {}: {}",
                    repository::sanitize(&dir.to_string_lossy()),
                    repository::sanitize(&e.to_string())
                )
            })?;
            if entry.file_type().map_err(|_| "unknown entry")?.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    Ok(())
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
    let paths = home()?;
    pin::ensure(&paths.state())?;
    let _index =
        Lock::acquire(&paths.state().join("launch-index.lock")).map_err(|_| "launch index busy")?;
    let locks = paths.state().join("launch-locks");
    pin::ensure(&locks)?;
    let _guard = Lock::acquire(&locks.join(name)).map_err(|_| "workspace busy")?;
    let s = verify(ws)?;
    if s["directory"] != repo.is_none() || s.get("task").is_some_and(|v| v != name) {
        return Err("wrong session type or name".into());
    }
    let rows = if let Some(repo) = repo {
        repository::registered(repo, ws, name)?;
        repository::members(ws, &s)?
    } else {
        vec![json!({"worktree":ws})]
    };
    let stop = retiring.is_some_and(|(_, _, stop)| stop);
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
            make_writable(path)?;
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
                // Git already removed its worktree metadata; finish removing the directory so no half-removed worktree remains.
                if path.symlink_metadata().is_ok() {
                    make_writable(path)?;
                    fs::remove_dir_all(path).map_err(|e| {
                        let safe =
                            clients::quote(&repository::sanitize(&path.to_string_lossy()));
                        format!(
                            "Git removed worktree metadata, but deleting {safe} failed ({}): run chmod -R u+w {safe} && rm -rf {safe}",
                            repository::sanitize(&e.to_string())
                        )
                    })?;
                }
            }
        } else {
            make_writable(path)?;
            fs::remove_dir_all(path).map_err(|_| "failed to remove directory session")?;
        }
        if !path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Err("workspace removal unconfirmed".into());
        }
        pin::removed(path, dev, ino)?;
    }
    if let Some(slot) = allocation {
        slot.release()?;
    }
    Ok(json!({"workspace":ws,"removed":true,"branches_kept":true}))
}

pub(crate) fn forget(ws: &Path) -> Result<Value, String> {
    let repo = scope(ws)?.ok_or("expected worktree path")?;
    let arg = ws.to_str().ok_or("invalid worktree")?;
    if !ws
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        || git(repo, &["worktree", "list", "--porcelain", "-z"])?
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
        let result = clients::orca(&["worktree", "show", "--worktree", &selector])
            .and_then(|_| clients::orca(&["worktree", "rm", "--worktree", &selector, "--force"]));
        if ws.exists() {
            git(repo, &["worktree", "remove", arg])?;
        }
        result?;
    }
    Ok(json!({"forgotten":ws}))
}
