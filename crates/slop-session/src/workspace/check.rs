use super::{Value, hash, json};
use slop_core::api::{paths::Paths, release::Digest, state};
use slop_spine::ship::git;
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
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

pub(crate) fn files(ws: &Path, roots: &[&str]) -> Result<Value, String> {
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
        if matches!(
            name,
            ".claude/settings.local.json" | ".claude/scheduled_tasks.lock"
        ) {
            continue;
        }
        let m = path
            .symlink_metadata()
            .map_err(|_| "missing configuration")?;
        if !m.is_file() && !m.is_dir() || name == ".claude/.cc-writes" && !m.is_dir() {
            return Err("unsafe configuration path".into());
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

pub(crate) fn verify(ws: &Path) -> Result<Value, String> {
    check(ws, false, false)
}

/// `finish` accepts missing files, because a removal that stopped halfway already deleted some.
pub(crate) fn inspect(ws: &Path, finish: bool) -> Result<Value, String> {
    check(ws, finish, false)
}

/// Accepts files of the previous release, because an upgrade that stopped halfway left some.
pub(crate) fn restartable(ws: &Path) -> Result<Value, String> {
    check(ws, false, true)
}

fn check(ws: &Path, finish: bool, upgrade: bool) -> Result<Value, String> {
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
    let found = files(ws, &roots)?;
    let saved = s["files"].as_object().ok_or("missing saved files")?;
    let changed = |name: &&String| {
        let (row, old) = (&found[name.as_str()], &s["files"][name.as_str()]);
        // Removal makes folders writable first, so only the mode of a file counts.
        let removing = row.is_null() || !old.is_null() && row[0].is_null() && old[0].is_null();
        let previous = !row.is_null() && *row == s["previous"]["files"][name.as_str()];
        row != old && !(finish && removing) && !(upgrade && previous)
    };
    let names = found.as_object().unwrap().keys();
    if let Some(name) = names.chain(saved.keys()).find(changed) {
        let name = crate::repository::sanitize(name);
        return Err(format!("workspace configuration changed: {name}"));
    }
    if !ROOTS.iter().all(|r| roots.contains(r))
        || !finish && REQUIRED.iter().any(|d| !ws.join(d).is_dir())
    {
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
    if s.get("release").is_some()
        && (hash(&read(&dir.join("spine.lock.toml"))?) != s["spine_digest"]
            || !s["task"].as_str().is_some_and(crate::plots::name)
            || !s["run"].is_string())
    {
        return Err("invalid task or profile digest".into());
    }
    Ok(s)
}
