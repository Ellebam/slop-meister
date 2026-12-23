use super::{
    absent, collect_occupants, home, inspect, location, occupants, occupants_rows, private, read,
    unlinked,
};
use crate::{
    clients,
    launch::{WORKSPACE_EXISTS, input, pin},
    plots, remote, repository, slots,
};
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, state, validate::is_git_sha};
use slop_spine::{
    lock::digest_of,
    receipt::{self, make_writable},
    ship::{child, git},
};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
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

fn claim(dir: &Path, ws: &Path) -> Result<(), String> {
    match state::load::<Value>(&dir.join("issue.json")) {
        Ok(row)
            if row["workspace"] == json!(ws)
                && matches!(row["phase"].as_str(), Some("closed" | "released")) =>
        {
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err("active or uncertain issue claim".into()),
    }
}

fn identity(ws: &Path) -> Result<(u64, u64), String> {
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
    Ok((m.dev(), m.ino()))
}

fn checked(
    ws: &Path,
    force: bool,
    finish: bool,
    git_tree: bool,
    caller: Option<&Value>,
) -> Result<(u64, u64), String> {
    let id = identity(ws)?;
    claim(&location(ws)?, ws)?;
    if occupants(ws)? != caller.into_iter().cloned().collect::<Vec<_>>() {
        return Err("workspace occupied".into());
    }
    if git_tree
        && !force
        && !git(
            ws,
            &["status", "--porcelain", "-z", "--untracked-files=all"],
        )?
        .split_terminator('\0')
        // The stopped removal deleted these files. Git still holds their content.
        .all(|row| finish && row.starts_with(" D "))
    {
        return Err("workspace contains unsaved work".into());
    }
    if git_tree && !force {
        let hidden = hidden(ws, finish)?;
        if let Some(first) = hidden.first() {
            let more = match hidden.len() - 1 {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            return Err(format!(
                "workspace contains unsaved work that git status hides: {}{more}",
                repository::sanitize(first)
            ));
        }
    }
    Ok(id)
}

/// The saved state, or null when a launch stopped before it.
pub(super) fn saved(ws: &Path) -> Result<Value, String> {
    match state::load(&location(ws)?.join("state.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        found => found.map_err(|_| "unreadable session state".into()),
    }
}

/// Edited files that `git status` leaves out because of an assume-unchanged or skip-worktree flag.
/// Compares them through a scratch index without flags, so the index of the worktree stays as it is.
fn hidden(ws: &Path, finish: bool) -> Result<Vec<String>, String> {
    let state = saved(ws)?;
    let mut rows = String::new();
    for row in git(ws, &["ls-files", "-v", "--stage", "-z"])?.split_terminator('\0') {
        let (tag, entry) = row.split_once(' ').ok_or("unreadable Git index")?;
        let (_, name) = entry.split_once('\t').ok_or("unreadable Git index")?;
        // Sparse checkout or a stopped removal leaves files out. The launch record covers delivered files.
        let sparse = tag.eq_ignore_ascii_case("s");
        if (sparse || tag.starts_with(|c: char| c.is_ascii_lowercase()))
            && !((sparse || finish) && absent(&ws.join(name)))
            && state["files"].get(name).is_none()
        {
            rows.push_str(entry);
            rows.push('\0');
        }
    }
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let run = |args: &[&str], input: &str| -> Result<String, String> {
        let mut cmd = child(ws, "git")?;
        cmd.args(args)
            .env("GIT_INDEX_FILE", dir.path().join("index"));
        let out = remote::input(
            &mut cmd,
            input.as_bytes(),
            Duration::from_secs(90),
            32 * 1024 * 1024,
        )
        .map_err(|_| "cannot compare hidden files")?;
        if out.code != 0 {
            return Err("cannot compare hidden files".into());
        }
        String::from_utf8(out.stdout).map_err(|_| "cannot compare hidden files".into())
    };
    run(&["update-index", "-z", "--index-info"], &rows)?;
    // Without the refresh Git lists a file whose time changed but not its content.
    let diff = [
        "-c",
        "diff.autoRefreshIndex=true",
        "diff",
        "--name-only",
        "-z",
    ];
    Ok(run(&diff, "")?
        .split_terminator('\0')
        .map(str::to_owned)
        .collect())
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

fn worktree_locked(root: &Path, ws: &Path, git_dir: &Path) -> Result<(), String> {
    if git_dir.join("locked").symlink_metadata().is_ok() {
        let safe_root = clients::quote(&repository::sanitize(&root.to_string_lossy()));
        let safe_ws = clients::quote(&repository::sanitize(&ws.to_string_lossy()));
        return Err(format!(
            "worktree is locked; unlock with: git -C {safe_root} worktree unlock {safe_ws}"
        ));
    }
    Ok(())
}

fn git_dir(ws: &Path) -> Result<PathBuf, String> {
    git(ws, &["rev-parse", "--absolute-git-dir"]).map(PathBuf::from)
}

fn listed(repo: &Path, ws: &Path) -> Result<bool, String> {
    let row = format!("worktree {}", ws.display());
    Ok(git(repo, &["worktree", "list", "--porcelain", "-z"])?
        .split('\0')
        .any(|v| v == row))
}

/// Git's folder for a worktree that lost its own link to it.
fn registration(repo: &Path, ws: &Path) -> Result<Option<PathBuf>, String> {
    if !listed(repo, ws)? {
        return Ok(None);
    }
    for entry in fs::read_dir(repo.join(".git/worktrees")).map_err(|_| "unreadable worktrees")? {
        let dir = entry.map_err(|_| "unreadable worktrees")?.path();
        let state = state::load::<Value>(&dir.join("slopmeister-config/state.json"));
        if state.is_ok_and(|s| s["worktree"] == json!(ws)) {
            private(&dir.join("slopmeister-config"))?;
            return Ok(Some(dir));
        }
    }
    Err("registered workspace has no session state".into())
}

/// Refuses when Git's record of a lost worktree is not on the expected branch. Deleting the record
/// also deletes its HEAD, which can be the only name of a commit.
fn on_branch(repo: &Path, ws: &Path, dir: &Path, name: &str) -> Result<(), String> {
    let row = format!("worktree {}", ws.display());
    let list = git(repo, &["worktree", "list", "--porcelain", "-z"])?;
    let entry = list
        .split("\0\0")
        .find(|entry| entry.split('\0').next() == Some(&row))
        .ok_or("worktree record changed")?;
    let field = |key: &str| entry.split('\0').find_map(|line| line.strip_prefix(key));
    let branch = field("branch refs/heads/");
    if branch == Some(name) {
        return Ok(());
    }
    let head = field("HEAD ").ok_or("unreadable worktree HEAD")?;
    let quote = |path: &Path| clients::quote(&repository::sanitize(&path.to_string_lossy()));
    let mut found = match branch {
        Some(branch) => format!("on branch {}", repository::sanitize(branch)),
        None => "detached".into(),
    };
    found = format!("worktree HEAD is {found} at {head}, expected branch {name}");
    if branch.is_none() {
        let mut commits = vec![head.to_owned()];
        // A paused rebase keeps the commit it started from only here.
        for file in ["rebase-merge/orig-head", "rebase-apply/orig-head"] {
            if !absent(&dir.join(file)) {
                let text = String::from_utf8(read(&dir.join(file))?);
                commits.push(text.map_err(|_| "unreadable rebase")?.trim().to_owned());
            }
        }
        for (i, commit) in commits.iter().enumerate() {
            if !is_git_sha(commit) || git(repo, &["cat-file", "-e", commit]).is_err() {
                return Err(format!(
                    "the worktree record is damaged and can hold commits that no branch has. Inspect HEAD and logs/HEAD in {}",
                    quote(dir)
                ));
            }
            found.push_str(&format!(
                ". Save commits with: git -C {} branch {name}-saved-{} {commit}",
                quote(repo),
                i + 1
            ));
        }
    }
    Err(format!(
        "{found}. Return to the branch with: git --git-dir {} symbolic-ref HEAD refs/heads/{name}",
        quote(dir)
    ))
}

/// Deletes the gate folders of a removed workspace. The workspace is gone by then, so a folder that
/// cannot go is only named.
fn gates(ws: &Path, name: &str) {
    let roots = || {
        let home = PathBuf::from(std::env::var_os("HOME").ok_or("missing HOME")?);
        let legacy = receipt::legacy_gate_root(&home, name)?;
        Ok::<_, String>([Some(receipt::gate_root(&home, name)?), legacy])
    };
    let clear = |root: &Path| {
        // The folder name holds only the task, so a workspace of another repository shares it.
        if !pin::namesakes(ws)?.is_empty() {
            return Err("a workspace with this name in another repository uses it".into());
        }
        receipt::remove_gate_root(root)
    };
    match roots() {
        Err(e) => eprintln!("left the gate folders: {e}"),
        Ok(roots) => {
            for root in roots.iter().flatten().filter(|root| !absent(root)) {
                if let Err(e) = clear(root) {
                    let root = repository::sanitize(&root.to_string_lossy());
                    eprintln!("left gate folder {root}: {e}");
                }
            }
        }
    }
}

fn vacant(ws: &Path) -> Result<(), String> {
    if collect_occupants(ws, &occupants_rows()?)?.is_empty() {
        Ok(())
    } else {
        Err("workspace occupied".into())
    }
}

/// Removes a checked worktree. Its branch stays. Without `force` Git looks for work once more.
fn delete(
    root: &Path,
    path: &Path,
    name: &str,
    (dev, ino): (u64, u64),
    force: bool,
) -> Result<(), String> {
    repository::registered(root, path, name)?;
    worktree_locked(root, path, &git_dir(path)?)?;
    make_writable(path, Some((dev, ino)))?;
    let arg = path.to_str().ok_or("invalid path")?;
    let mut args = vec!["worktree", "remove", arg];
    if force {
        args.push("--force");
    }
    let Err(err) = git(root, &args) else {
        return Ok(());
    };
    if listed(root, path).unwrap_or(true) {
        return Err(format!(
            "cannot remove worktree {}: {err}. Inspect worktree locks or permissions and retry.",
            repository::sanitize(arg)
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
                    repository::sanitize(arg),
                    repository::sanitize(&e.to_string())
                )
            })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err("workspace replaced".into()),
    }
}

fn branch(repo: &Path, name: &str) -> Result<bool, String> {
    let name = format!("refs/heads/{name}");
    Ok(!git(repo, &["for-each-ref", &name])?.is_empty())
}

/// The companions in the folder of a session, each with its repository.
fn companions(ws: &Path) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let storage = ws.join(repository::STORAGE);
    if absent(&storage) {
        return Ok(vec![]);
    }
    private(&storage)?;
    let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let mut found = vec![];
    for entry in fs::read_dir(&storage).map_err(|_| "cannot inspect companions")? {
        let path = entry.map_err(|_| "cannot inspect companions")?.path();
        let dir = PathBuf::from(git(&path, &common)?);
        found.push((dir.parent().ok_or("missing repository")?.into(), path));
    }
    Ok(found)
}

/// The first file that the launch did not write as it is now.
fn work(ws: &Path) -> Result<Option<String>, String> {
    let status = git(ws, &["status", "--porcelain", "-z", "--untracked-files=no"])?;
    // Git still holds the content of a missing file. A launch that stopped before the index exists
    // shows every file as a staged deletion.
    let empty = git(ws, &["ls-files"])?.is_empty();
    let edited = status
        .split_terminator('\0')
        .find(|row| !(row.starts_with(" D ") || empty && row.starts_with("D  ")));
    if let Some(row) = edited {
        return Ok(Some(row.get(3..).unwrap_or(row).into()));
    }
    let state = saved(ws)?;
    for (name, row) in state["files"].as_object().into_iter().flatten() {
        let path = ws.join(name);
        if row[0].is_string() && !absent(&path) && json!(super::hash(&read(&path)?)) != row[0] {
            return Ok(Some(name.clone()));
        }
    }
    let others = git(ws, &["ls-files", "--others", "-z"])?;
    let other = others.split_terminator('\0').find(|name| {
        // `nested` looks at every checkout, and a stopped write leaves a temporary file.
        !name.ends_with('/')
            && !name.starts_with(".slopmeister-tmp/.tmp")
            && state["files"].get(*name).is_none()
    });
    if let Some(name) = other {
        return Ok(Some(name.into()));
    }
    Ok(hidden(ws, true)?.into_iter().next())
}

/// A launch writes one entry into each reflog. More can name commits that nothing else names.
fn untouched(dir: &Path, reference: &str) -> Result<(), String> {
    if git(dir, &["reflog", "show", "--format=%H", reference])?
        .lines()
        .count()
        <= 1
    {
        return Ok(());
    }
    Err(format!(
        "the task branch has a history of its own. Look at it with: git -C {} reflog show {reference}",
        clients::quote(&repository::sanitize(&dir.to_string_lossy()))
    ))
}

fn holds(ws: &Path, file: &str) -> String {
    format!(
        "workspace {} exists and holds work: {}",
        repository::sanitize(&ws.to_string_lossy()),
        repository::sanitize(file)
    )
}

/// Refuses from the moment on in which a terminal can exist.
fn unstarted(ws: &Path) -> Result<(), String> {
    let dir = location(ws)?;
    if ["pending.json", "issue.json"]
        .iter()
        .any(|file| !absent(&dir.join(file)))
        || !pin::workers(ws)?.is_empty()
    {
        return Err(WORKSPACE_EXISTS.into());
    }
    identity(ws).map(drop)
}

/// Refuses when the folder or the branch of a new launch holds anything but the remains of a launch
/// whose worker never started.
pub(crate) fn unused(repo: &Path, ws: &Path, name: &str) -> Result<(), String> {
    let shown = repository::sanitize(&ws.to_string_lossy());
    if absent(ws) {
        if !branch(repo, name)? {
            return Ok(());
        }
        if listed(repo, ws)? {
            return Err(format!(
                "Git still lists the missing worktree {shown}. Remove that record, then repeat the command"
            ));
        }
        if !pin::launched(ws, None)? {
            return Err(format!("task branch exists: {name}"));
        }
    } else {
        unstarted(ws)?;
        repository::registered(repo, ws, name)?;
        worktree_locked(repo, ws, &git_dir(ws)?)?;
        slots::settled(repo, ws)?;
        vacant(ws)?;
        let mut inside = vec![ws.to_owned()];
        for (root, path) in companions(ws)? {
            unused(&root, &path, name)?;
            inside.push(path);
        }
        nested(ws, &inside)?;
        if let Some(file) = work(ws)? {
            return Err(holds(ws, &file));
        }
        untouched(ws, "HEAD")?;
    }
    let head = format!("refs/heads/{name}");
    git(repo, &["merge-base", "--is-ancestor", &head, "HEAD"])
        .map(drop)
        .map_err(|_| format!("branch {name} has commits that the checkout does not have"))?;
    untouched(repo, &head)
}

/// Removes what a launch left whose worker never started. The reference goes last, because it shows
/// a repeat that the branch belongs to the launch.
pub(crate) fn take_back(repo: &Path, ws: &Path, name: &str) -> Result<(), String> {
    // Git removes a worktree with missing files only by force. This look comes before the check, so
    // a file that appears later is forced away only when files were missing already.
    let missing = !absent(ws) && !git(ws, &["status", "--porcelain"])?.is_empty();
    unused(repo, ws, name)?;
    if !absent(ws) {
        for (root, path) in companions(ws)? {
            take_back(&root, &path, name)?;
            // That took a while, so somebody can have saved work here since the first look.
            unused(repo, ws, name)?;
        }
        delete(repo, ws, name, identity(ws)?, missing)?;
    }
    if branch(repo, name)? {
        git(repo, &["branch", "--quiet", "-d", name])?;
    }
    pin::retire(ws)
}

/// What a launch left in a folder session whose worker never started, each entry before its folder.
/// The launcher's own folder goes last, because its state tells a repeat which files are not work.
/// The empty notes file is not in the list. It shows that a launch made the folder, so both stay.
pub(crate) fn remains(ws: &Path, name: &str) -> Result<Vec<PathBuf>, String> {
    if absent(ws) {
        return Ok(vec![]);
    }
    unstarted(ws)?;
    vacant(ws)?;
    let notes = ws.join(format!("{name}-NOTES.md"));
    if absent(&notes) {
        return Err(WORKSPACE_EXISTS.into());
    }
    let state = saved(ws)?;
    // The state of another workspace says nothing about the files here.
    if !state.is_null() && state["worktree"].as_str().map(Path::new) != Some(ws) {
        return Err(holds(ws, ".slopmeister-config/state.json"));
    }
    let mut found = vec![];
    let mut stack = vec![ws.to_owned()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(|_| "cannot inspect workspace")? {
            let entry = entry.map_err(|_| "cannot inspect workspace entry")?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|_| "unknown entry")?;
            let shown = path.strip_prefix(ws).unwrap().to_string_lossy();
            let row = state["files"].get(shown.as_ref());
            let known = if kind.is_dir() {
                matches!(&*shown, ".slopmeister-config" | ".slopmeister-tmp")
                    || row.is_some_and(|row| row[0].is_null())
            } else if !kind.is_file() {
                false
            } else if let Some(row) = row {
                json!(super::hash(&read(&path)?)) == row[0]
            } else if path == notes {
                entry.metadata().is_ok_and(|m| m.len() == 0)
            } else if shown == ".slopmeister-config/spine.lock.toml" {
                let text = read(&path)?;
                let digest = super::hash(&text);
                match state["spine_digest"].as_str() {
                    Some(saved) => digest == saved,
                    // The launch stopped before the state. Its settings come out as they went in.
                    None => toml::from_slice(&text)
                        .is_ok_and(|settings| digest_of(&settings).is_ok_and(|d| d == digest)),
                }
            } else {
                // A stopped write leaves a temporary file.
                shown == ".slopmeister-config/state.json"
                    || shown.starts_with(".slopmeister-config/.tmp")
                    || shown.starts_with(".slopmeister-tmp/.tmp")
            };
            if !known {
                return Err(holds(ws, &shown));
            }
            if kind.is_dir() {
                stack.push(path.clone());
            }
            if path != notes {
                found.push(path);
            }
        }
    }
    let own = ws.join(".slopmeister-config");
    found.sort_by_key(|path| (path.starts_with(&own), std::cmp::Reverse(path.clone())));
    Ok(found)
}

/// Removes the remains of a folder session one by one, so the launch can go on in the same folder.
/// A folder inside goes only when it is empty, so a file that appears after the look stays.
pub(crate) fn clear(ws: &Path, name: &str) -> Result<(), String> {
    for path in remains(ws, name)? {
        if path.is_dir() && !path.is_symlink() {
            fs::remove_dir(&path)
        } else {
            fs::remove_file(&path)
        }
        .map_err(|e| {
            let path = repository::sanitize(&path.to_string_lossy());
            format!("cannot take back {path}: {e}. Look at it, then repeat the command")
        })?;
    }
    Ok(())
}

/// Completes a removal that stopped after Git's link, Git's record or the worktree was gone.
fn finish(
    repo: &Path,
    ws: &Path,
    slot: Option<(&str, &str)>,
    force: bool,
) -> Result<Value, String> {
    let name = ws.file_name().unwrap().to_str().unwrap();
    let id = if absent(ws) {
        None
    } else {
        Some(identity(ws)?)
    };
    let record = registration(repo, ws)?;
    vacant(ws)?;
    let held = slot.map_or(Ok(false), |(plot, n)| slots::holds(plot, n))?;
    if !held && (slot.is_none() || id.is_none() && record.is_none()) {
        slots::settled(repo, ws)?;
    }
    if !held && id.is_none() && record.is_none() {
        pin::retire(ws)?;
        gates(ws, name);
        return Ok(json!({"workspace":ws,"removed":slot.is_none(),"branches_kept":true}));
    }
    if let Some(dir) = &record {
        let config = dir.join("slopmeister-config");
        let s: Value = state::load(&config.join("state.json"))
            .map_err(|_| "missing or invalid session state")?;
        if s["version"] != 3
            || slot.is_some_and(|(plot, _)| s["plot"] != plot)
            || s["allocation"] != json!(slot.map(|_| ".slot.env"))
            || !s["session"].is_null()
            || s.get("task").is_some_and(|v| v != name)
        {
            return Err("foreign allocation".into());
        }
    }
    let clear = || -> Result<(), String> {
        if let Some(dir) = &record {
            claim(&dir.join("slopmeister-config"), ws)?;
            worktree_locked(repo, ws, dir)?;
            on_branch(repo, ws, dir, name)?;
        }
        if id.is_some() {
            nested(ws, &[ws.to_owned()])?;
        }
        Ok(())
    };
    clear()?;
    // Without Git's record only the launch reference shows that this folder was a launched workspace.
    if !pin::launched(ws, id)? && (record.is_none() || pin::launched(ws, None)?) {
        return Err("no launch record confirms this slot".into());
    }
    let owned = slot
        .map(|(plot, n)| slots::owned(repo, ws, plot, Some(n), true))
        .transpose()?;
    if let Some((plot, n)) = slot
        && id.is_some()
        && !force
    {
        return Err(format!(
            "Git's link to this worktree is gone, so nobody can tell whether unsaved work is lost. Inspect {} first. To delete it anyway run: {}",
            clients::quote(&repository::sanitize(&ws.to_string_lossy())),
            slots::command(repo, plot, name, n, true)
        ));
    }
    if let Some(slot) = &owned {
        slot.stop()?;
        // Stopping a stack can take minutes, so the state can differ now.
        vacant(ws)?;
        clear()?;
        slot.check()?;
    }
    if let Some(id) = id {
        make_writable(ws, Some(id))?;
        fs::remove_dir_all(ws).map_err(|e| {
            format!(
                "cannot delete {}: {}",
                repository::sanitize(&ws.to_string_lossy()),
                repository::sanitize(&e.to_string())
            )
        })?;
    }
    if record.is_some() {
        let path = ws.to_str().ok_or("invalid path")?;
        git(repo, &["worktree", "remove", "--force", path])?;
    }
    if let Some(slot) = owned {
        slot.release()?;
    }
    pin::retire(ws)?;
    gates(ws, name);
    Ok(json!({"workspace":ws,"removed":true,"branches_kept":true}))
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
    // Only an explicit slot number completes a removal that stopped halfway.
    let partial = slot.is_some_and(|(_, n)| n.is_some());
    if let (Some(repo), Some((plot, n))) = (repo, slot) {
        let lost = if absent(ws) {
            Some("worktree")
        } else if unlinked(ws) {
            Some("Git link of the worktree")
        } else {
            None
        };
        match (lost, n) {
            (Some(_), Some(n)) => return finish(repo, ws, Some((plot, n)), force),
            (None, Some(_)) => (),
            (lost, None) => {
                let slot_file = absent(&ws.join(".slot.env")).then_some(".slot.env");
                if let Some(lost) = lost.or(slot_file) {
                    return Err(format!(
                        "missing {lost}, add --slot <n>. slop slot status <repo> names the number."
                    ));
                }
            }
        }
    }
    if slot.is_none() && absent(ws) && pin::launched(ws, None)? {
        let Some(repo) = repo else {
            vacant(ws)?;
            pin::retire(ws)?;
            gates(ws, name);
            return Ok(json!({"workspace":ws,"removed":true,"branches_kept":true}));
        };
        return finish(repo, ws, None, force);
    }
    let s = inspect(ws, partial)?;
    if s["directory"] != repo.is_none() || s.get("task").is_some_and(|v| v != name) {
        return Err("wrong session type or name".into());
    }
    let stop = retiring.is_some_and(|(_, _, stop)| stop);
    let (rows, absent_companions) = if let Some(repo) = repo {
        repository::registered(repo, ws, name)?;
        if stop {
            (repository::members(ws, &s)?, vec![])
        } else {
            repository::removable_members(ws, &s, partial)?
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
            partial,
            repo.is_some(),
            retiring.filter(|_| path == ws).map(|r| r.0),
        )?;
        if let Some(root) = row["repository"].as_str() {
            worktree_locked(Path::new(root), path, &git_dir(path)?)?;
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
            partial,
        )?)
    } else {
        if !s["allocation"].is_null() || ws.join(".slot.env").symlink_metadata().is_ok() {
            return Err("release allocated workspace with slot down".into());
        }
        None
    };
    for companion in &absent_companions {
        pin::retire(companion)?;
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
        if checked(path, force, partial, root.is_some(), None)? != (dev, ino) {
            return Err("workspace replaced".into());
        }
        if let Some(root) = root {
            delete(Path::new(root), path, name, (dev, ino), true)?;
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
        // The launch reference confirms the slot when a release stops here, so it goes last.
        if path == ws
            && let Some(slot) = &allocation
        {
            slot.release().map_err(|e| {
                let (plot, n) = (&slot.env["SLOT_TARGET"], &slot.env["SLOT"]);
                let command = slots::command(repo.unwrap(), plot, name, n, false);
                format!("{e}, finish with: {command}")
            })?;
        }
        pin::retire(path).map_err(|e| format!("{e}. The folder is gone. Repeat the command"))?;
    }
    gates(ws, name);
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
        if listed(repo, ws)? {
            return Err("cannot forget live or registered workspace".into());
        }
        slots::settled(repo, ws)?;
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
    pin::retire(ws)?;
    Ok(json!({"forgotten":ws}))
}
