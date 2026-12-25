use super::{Value, hash, json};
use slop_core::api::{paths::Paths, release::Digest, state};
use slop_spine::ship::{child, git};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    time::Duration,
};

pub(crate) const ROOTS: [&str; 8] = [
    ".agents",
    ".claude",
    ".codex",
    ".mcp.json",
    "AGENTS.md",
    "AGENTS.override.md",
    "CLAUDE.local.md",
    "CLAUDE.md",
];
pub(crate) const REQUIRED: [&str; 4] = [
    ".claude/skills",
    ".claude/agents",
    ".claude/commands",
    ".agents/skills",
];

pub(crate) fn home() -> Result<Paths, String> {
    Paths::new(Path::new(&std::env::var_os("HOME").ok_or("missing HOME")?))
        .map_err(|e| e.to_string())
}

pub(crate) fn private(dir: &Path) -> Result<(), String> {
    let meta = dir
        .symlink_metadata()
        .map_err(|_| "missing state directory")?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.mode() & 0o077 != 0
        || dir.canonicalize().ok().as_deref() != Some(dir)
    {
        return Err("unsafe state directory".into());
    }
    Ok(())
}

pub(crate) fn absent(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Whether Git's link in this worktree is gone or leads to a folder that is gone.
pub(crate) fn unlinked(ws: &Path) -> bool {
    let link = ws.join(".git");
    absent(&link)
        || link
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 65536)
            && fs::read_to_string(&link).is_ok_and(|text| {
                text.trim_end()
                    .strip_prefix("gitdir: ")
                    .is_some_and(|dir| absent(&ws.join(dir)))
            })
}

pub(crate) fn location(ws: &Path) -> Result<PathBuf, String> {
    if absent(&ws.join(".git")) {
        return Ok(ws.join(".slopmeister-config"));
    }
    if ws.join(".git").is_symlink() || Path::new(&git(ws, &["rev-parse", "--show-toplevel"])?) != ws
    {
        return Err("not a workspace root".into());
    }
    Ok(Path::new(&git(ws, &["rev-parse", "--absolute-git-dir"])?).join("slopmeister-config"))
}

pub(crate) fn read(file: &Path) -> Result<Vec<u8>, String> {
    if !file
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 16 * 1024 * 1024)
        || file.canonicalize().ok().as_deref() != Some(file)
    {
        return Err("unsafe or missing configuration file".into());
    }
    fs::read(file).map_err(|_| "cannot read configuration file".into())
}

/// Files that a client writes while it runs. No client loads them as instructions.
const RUNTIME: [&str; 2] = [
    ".claude/settings.local.json",
    ".claude/scheduled_tasks.lock",
];

pub(crate) fn files(ws: &Path, roots: &[&str]) -> Result<Value, String> {
    scan(ws, roots, &BTreeSet::new())
}

fn scan(ws: &Path, roots: &[&str], skip: &BTreeSet<String>) -> Result<Value, String> {
    let mut entries = json!({});
    let mut stack = Vec::new();
    for root in roots {
        if root.split('/').any(|p| matches!(p, "" | "." | "..")) {
            return Err("unsafe configuration root".into());
        }
        let path = ws.join(root);
        if path
            .parent()
            .unwrap()
            .ancestors()
            .take_while(|p| *p != ws)
            .any(Path::is_symlink)
        {
            return Err("symlinked configuration root".into());
        }
        if path
            .try_exists()
            .map_err(|_| "cannot check configuration")?
            || path.is_symlink()
        {
            stack.push(path);
        }
    }
    let mut count = 0;
    while let Some(path) = stack.pop() {
        count += 1;
        if count > 32768 {
            return Err("excessive configuration entries".into());
        }
        let rel = path.strip_prefix(ws).unwrap();
        let name = rel.to_str().ok_or("invalid configuration path")?;
        if RUNTIME.contains(&name) || skip.contains(name) {
            continue;
        }
        let m = path
            .symlink_metadata()
            .map_err(|_| "missing configuration")?;
        if !m.is_file() && !m.is_dir() || name == ".claude/.cc-writes" && !m.is_dir() {
            let name = crate::repository::sanitize(name);
            return Err(format!("unsafe configuration path: {name}"));
        }
        if m.is_dir() {
            for entry in path.read_dir().map_err(|e| e.to_string())? {
                stack.push(entry.map_err(|e| e.to_string())?.path());
            }
        }
        if !rel.starts_with(".claude/.cc-writes") {
            let digest = if m.is_file() {
                Some(hash(&read(&path)?))
            } else {
                None
            };
            entries[name] = json!([digest, m.mode() & 0o7777]);
        }
    }
    Ok(entries)
}

fn legacy(dir: &Path, s: &Value) -> Result<(), String> {
    let snapshot = dir.join("snapshot");
    let bytes = read(&snapshot.join("manifest.json"))?;
    if hash(&read(&dir.join("config-install.py"))?) != s["helper_sha256"]
        || hash(&bytes) != s["snapshot_sha256"]
    {
        return Err("saved helper or manifest changed".into());
    }
    let manifest: Value =
        serde_json::from_slice(&bytes).map_err(|_| "invalid snapshot manifest")?;
    let mut found = json!({});
    for (name, row) in files(dir, &["snapshot"])?.as_object().unwrap() {
        if row[0].is_null()
            || name == "snapshot/manifest.json"
            || name.split('/').any(|p| p == "__pycache__")
        {
            continue;
        }
        found[name.strip_prefix("snapshot/").unwrap()] = row[0].clone();
    }
    if found != manifest {
        return Err("session snapshot changed".into());
    }
    Ok(())
}

pub(crate) fn pinned(release: &Digest) -> Result<PathBuf, String> {
    let exe = home()?.release(release);
    if !exe.symlink_metadata().is_ok_and(|m| {
        m.is_file()
            && m.mode() & 0o022 == 0
            && m.uid() == rustix::process::getuid().as_raw()
            && m.mode() & 0o100 != 0
    }) || exe.canonicalize().ok().as_deref() != Some(exe.as_path())
        || !Digest::of(&exe).is_ok_and(|d| d == *release)
    {
        return Err("pinned workspace binary digest mismatch".into());
    }
    Ok(exe)
}

/// Tracked files that Git wrote under the delivered roots, although the launch left them out.
/// Only an exact copy of the commit counts, so an edit, staged work and a foreign link stay.
fn surplus(ws: &Path, s: &Value, roots: &[&str]) -> Result<BTreeSet<String>, String> {
    let list = |args: &[&str]| {
        git(
            ws,
            &[&["--literal-pathspecs"], args, &["--"], roots].concat(),
        )
    };
    let staged = list(&["diff-index", "--cached", "--name-only", "-z", "HEAD"])?;
    let staged = staged.split_terminator('\0').collect::<BTreeSet<_>>();
    let saved = s["files"].as_object().ok_or("missing saved files")?;
    let mut found = BTreeSet::new();
    for row in list(&["ls-files", "--stage", "-z"])?.split_terminator('\0') {
        let (entry, name) = row.split_once('\t').ok_or("unreadable Git index")?;
        let (mode, oid) = entry.split_once(' ').ok_or("unreadable Git index")?;
        let path = ws.join(name);
        let parent = path.parent().ok_or("unreadable Git index")?;
        if parent.canonicalize().ok().as_deref() != Some(parent)
            || staged.contains(name)
            || RUNTIME.contains(&name)
            || saved.keys().any(|key| Path::new(key).starts_with(name))
        {
            continue;
        }
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        let bytes = if mode == "120000" && meta.is_symlink() {
            let target = fs::read_link(&path).map_err(|_| "cannot read configuration file")?;
            // The launch can have left out the target too, so a missing part counts by its name.
            let end = target
                .components()
                .fold(parent.to_owned(), |mut end, part| {
                    if part == Component::ParentDir {
                        end.pop();
                        return end;
                    }
                    end.push(part);
                    end.canonicalize().unwrap_or(end)
                });
            if !end.starts_with(ws) {
                continue;
            }
            Ok(target.into_os_string().into_vec())
        } else if meta.is_file()
            && mode == ["100644", "100755"][usize::from(meta.mode() & 0o100 != 0)]
        {
            fs::read(&path)
        } else {
            continue;
        };
        let bytes = bytes.map_err(|_| "cannot read configuration file")?;
        let hash = feed(ws, &["hash-object", "--stdin"], &bytes)?;
        if format!("{hash} 0") == oid {
            found.insert(name.to_owned());
        }
    }
    Ok(found)
}

fn feed(ws: &Path, args: &[&str], bytes: &[u8]) -> Result<String, String> {
    let mut cmd = child(ws, "git")?;
    crate::remote::input(cmd.args(args), bytes, Duration::from_secs(30), 65536)
        .ok()
        .filter(|out| out.code == 0)
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|text| text.trim_end().to_owned())
        .ok_or_else(|| format!("git {} failed", args[0]))
}

/// Deletes what `surplus` finds in a workspace and its companions. Every member passes the whole
/// check first, and Git then hides the missing files as it does after a launch.
pub(crate) fn clean(ws: &Path) -> Result<(), String> {
    let first = check(ws, false, true)?;
    let mut members = vec![];
    for path in crate::repository::worktrees(ws, &first.0)? {
        members.push((check(&path, false, true)?, path));
    }
    for ((_, names), path) in &members {
        let list = names.iter().flat_map(|n| [n.as_bytes(), b"\0"]);
        let list = list.flatten().copied().collect::<Vec<_>>();
        if !list.is_empty() {
            feed(
                path,
                &["update-index", "--skip-worktree", "-z", "--stdin"],
                &list,
            )?;
        }
    }
    for ((s, names), path) in &members {
        for name in names {
            let file = path.join(name);
            fs::remove_file(&file).map_err(|_| "cannot remove a file that Git wrote")?;
            for dir in Path::new(name).ancestors().skip(1) {
                if !s["files"][dir.to_str().unwrap_or_default()].is_null()
                    || fs::remove_dir(path.join(dir)).is_err()
                {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// The pinned profile that the state names. A re-pin that stopped halfway leaves the next one in the
/// file, and then the state holds this text. No other content of the file counts.
pub(crate) fn profile(dir: &Path, s: &Value) -> Result<String, String> {
    let mut text = read(&dir.join("spine.lock.toml"))?;
    if s["spine_digest"] != hash(&text) && s["spine_lock"]["next"] == hash(&text) {
        text = s["spine_lock"]["text"].as_str().unwrap_or_default().into();
    }
    String::from_utf8(text)
        .ok()
        .filter(|text| s["spine_digest"] == hash(text.as_bytes()))
        .ok_or_else(|| "invalid task or profile digest".into())
}

pub(crate) fn verify(ws: &Path) -> Result<Value, String> {
    check(ws, false, false).map(|v| v.0)
}

/// `finish` accepts missing files, because a removal that stopped halfway already deleted some.
pub(crate) fn inspect(ws: &Path, finish: bool) -> Result<Value, String> {
    check(ws, finish, false).map(|v| v.0)
}

/// Accepts files of the previous release, because an upgrade that stopped halfway left some, and
/// files that `clean` deletes after the worker stopped.
pub(crate) fn restartable(ws: &Path) -> Result<Value, String> {
    check(ws, false, true).map(|v| v.0)
}

fn check(ws: &Path, finish: bool, restart: bool) -> Result<(Value, BTreeSet<String>), String> {
    let dir = location(ws)?;
    private(&dir)?;
    let s: Value =
        state::load(&dir.join("state.json")).map_err(|_| "missing or invalid session state")?;
    if s["version"] != 3
        || s["worktree"] != json!(ws)
        || s["directory"] != (dir == ws.join(".slopmeister-config"))
        || !s["plot"].as_str().is_some_and(crate::plots::name)
        || !s["grants"].is_array()
        || !(matches!(s["commit"].as_str(), Some("allow" | "deny"))
            || (s["directory"] == true && s["commit"] == "-"))
        || ["shipping"]
            .iter()
            .any(|k| !matches!(s[k].as_str(), Some("allow" | "deny")))
    {
        return Err("foreign workspace or invalid permissions".into());
    }
    let roots = s["roots"]
        .as_array()
        .ok_or("missing roots")?
        .iter()
        .filter(|v| **v != s["allocation"])
        .map(|v| v.as_str().ok_or("invalid root"))
        .collect::<Result<Vec<_>, _>>()?;
    let extra = if restart && s["directory"] == false {
        surplus(ws, &s, &roots)?
    } else {
        BTreeSet::new()
    };
    let found = scan(ws, &roots, &extra)?;
    let saved = s["files"].as_object().ok_or("missing saved files")?;
    let changed = |name: &&String| {
        let (row, old) = (&found[name.as_str()], &s["files"][name.as_str()]);
        // Git deletes a folder with its last tracked file. A lost delivered file has its own row.
        let emptied = row.is_null() && old[0].is_null();
        // Removal makes folders writable first, so only the mode of a file counts.
        let removing = row.is_null() || !old.is_null() && row[0].is_null() && old[0].is_null();
        let previous = !row.is_null() && *row == s["previous"]["files"][name.as_str()];
        // The folder of a file that `clean` deletes. Every other file in it has its own row.
        let holds = old.is_null() && extra.iter().any(|f| Path::new(f).starts_with(name));
        row != old && !emptied && !holds && !(finish && removing) && !(restart && previous)
    };
    let names = found.as_object().unwrap().keys();
    if let Some(name) = names.chain(saved.keys()).find(changed) {
        let hint = if s["files"][name].is_null() {
            "ikarus workspace check removes it if it is committed and unchanged"
        } else {
            "It was delivered. If a merge replaced it, launch a new workspace"
        };
        let name = crate::repository::sanitize(name);
        return Err(format!("workspace configuration changed: {name}. {hint}"));
    }
    if !ROOTS.iter().all(|r| roots.contains(r)) {
        return Err("workspace configuration changed".into());
    }
    if s["directory"] == false {
        let baseline = s["baseline"].as_str().ok_or("missing baseline")?;
        let exclude = dir.join("exclude");
        let wired = git(ws, &["config", "--get", "core.excludesFile"])?;
        if !matches!(baseline.len(), 40 | 64)
            || !baseline.bytes().all(|b| b.is_ascii_hexdigit())
            || ws.join(wired).canonicalize().ok().as_deref() != Some(exclude.as_path())
            || hash(&read(&exclude)?) != s["exclude_sha256"]
        {
            return Err("workspace exclusion or baseline changed".into());
        }
    }
    if s.get("release").is_none() || s.get("helper_sha256").is_some() {
        legacy(&dir, &s)?;
    }
    if s.get("release").is_some() {
        let text = profile(&dir, &s)?;
        if !s["task"].as_str().is_some_and(crate::plots::name) || !s["run"].is_string() {
            return Err("invalid task or profile digest".into());
        }
        if !restart && read(&dir.join("spine.lock.toml"))? != text.as_bytes() {
            return Err(
                "a restart with --repin stopped halfway. Finish it with ikarus launch and --redispatch"
                    .into(),
            );
        }
    }
    Ok((s, extra))
}
