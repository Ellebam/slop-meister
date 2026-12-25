use super::{actions, files, hash, location, payload, read, restartable, shipping, verify};
use crate::{launch::pin, repository};
use serde_json::{Value, json};
use slop_core::api::state;
use std::{
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::TempDir;

/// The files that name the program of the release.
const PINNED: [&str; 7] = [
    ".claude/settings.json",
    ".claude/access-settings.json",
    ".claude/service-actions/mcp.json",
    ".agents/plugins/slop-service-actions/mcp_config.json",
    ".codex/hooks.json",
    ".codex/config.toml",
    ".codex/rules/git-permission.rules",
];

struct Change {
    ws: PathBuf,
    before: Value,
    next: TempDir,
    backup: TempDir,
    keys: Vec<&'static str>,
    applied: Vec<&'static str>,
}

impl Change {
    fn apply(&mut self) -> Result<(), String> {
        if verify(&self.ws)? != self.before {
            return Err("workspace changed during reload".into());
        }
        let mut after = self.before.clone();
        let roots = after["roots"]
            .as_array()
            .ok_or("missing roots")?
            .iter()
            .filter(|v| **v != after["allocation"])
            .map(|v| v.as_str().ok_or("invalid root"))
            .collect::<Result<Vec<_>, _>>()?;
        for &key in &self.keys {
            let path = self.ws.join(key);
            if path.symlink_metadata().is_ok() {
                fs::rename(&path, self.backup.path().join(key))
                    .map_err(|_| "cannot stage current configuration")?;
            }
            self.applied.push(key);
            let staged = self.next.path().join(key);
            if staged.exists() {
                fs::rename(staged, path).map_err(|_| "cannot publish reload")?;
            }
        }
        after["files"] = files(&self.ws, &roots)?;
        state::save(&location(&self.ws)?.join("state.json"), &after)
            .map_err(|_| "cannot save refreshed state")?;
        verify(&self.ws)?;
        Ok(())
    }
    fn restore(&mut self) -> Result<(), String> {
        for key in self.applied.drain(..).rev() {
            let path = self.ws.join(key);
            if path.exists() {
                fs::rename(&path, self.next.path().join(key))
                    .map_err(|_| "cannot move new configuration")?;
            }
            let prior = self.backup.path().join(key);
            if prior.exists() {
                fs::rename(prior, path).map_err(|_| "cannot restore prior configuration")?;
            }
        }
        state::save(&location(&self.ws)?.join("state.json"), &self.before)
            .map_err(|_| "cannot restore workspace state".into())
    }
}

fn stage(
    path: &Path,
    before: Value,
    keys: Vec<&'static str>,
    new: &payload::Files,
) -> Result<Change, String> {
    let stage = || tempfile::tempdir_in(path).map_err(|_| "cannot stage reload");
    let next = stage()?;
    payload::write(next.path(), new)?;
    let backup = stage()?;
    for key in &keys {
        let dir = Path::new(key).parent().unwrap();
        fs::create_dir_all(backup.path().join(dir)).map_err(|_| "cannot prepare reload backup")?;
        // After a kill the backup is copied back, and the state also names the mode of a folder.
        for dir in dir.ancestors().filter(|dir| !dir.as_os_str().is_empty()) {
            if let Ok(meta) = path.join(dir).metadata() {
                fs::set_permissions(backup.path().join(dir), meta.permissions())
                    .map_err(|_| "cannot prepare reload backup")?;
            }
        }
    }
    Ok(Change {
        ws: path.into(),
        before,
        next,
        backup,
        applied: vec![],
        keys,
    })
}

fn publish(mut changes: Vec<Change>) -> Result<(), String> {
    for i in 0..changes.len() {
        if let Err(e) = changes[i].apply() {
            let mut retained = Vec::new();
            for mut change in changes.into_iter().take(i + 1).rev() {
                if !change.applied.is_empty() && change.restore().is_err() {
                    retained.push(change.backup.keep());
                }
            }
            if !retained.is_empty() {
                return Err(format!("reload failed, backups retained at {retained:?}"));
            }
            return Err(e);
        }
    }
    Ok(())
}

/// Replace the files that name the shipping permission in every member.
pub(super) fn swap(members: Vec<(PathBuf, Value, payload::Files)>) -> Result<(), String> {
    let changes = members
        .into_iter()
        .map(|(path, before, new)| {
            // A shorter agreement needs no continuation, so that file may only go.
            let keys = shipping::KEYS
                .into_iter()
                .filter(|k| new.contains_key(*k) || *k == shipping::CONTINUED)
                .collect();
            stage(&path, before, keys, &new)
        })
        .collect::<Result<_, _>>()?;
    publish(changes)
}

/// Refuses when the plot names another acceptance than the agreement of a member. `verify` has
/// checked that agreement, and it names the value in workspaces of older programs, too.
pub(crate) fn same_acceptance(
    ws: &Path,
    s: &Value,
    plot: &toml::Table,
    next: &str,
) -> Result<(), String> {
    let new = crate::plots::acceptance(plot)?;
    for path in repository::worktrees(ws, s)? {
        let text = String::from_utf8(read(&path.join("AGENTS.md"))?)
            .map_err(|_| "invalid agent instructions")?;
        let old = payload::delivered_acceptance(&text).unwrap_or("unknown");
        if old != new {
            return Err(format!(
                "saved acceptance disagrees with launch. The worker has {old} in {}, the planet now says {new}. Nothing was changed. To work with {new}, start a new worker with {next}",
                repository::sanitize(&path.to_string_lossy())
            ));
        }
    }
    Ok(())
}

pub(crate) fn reload(
    ws: &Path,
    s: &Value,
    delivery: &repository::Delivery<'_>,
) -> Result<Value, String> {
    let members = if s["directory"] == true {
        vec![json!({"worktree":ws})]
    } else {
        repository::members(ws, s)?
    };
    let keys = [
        "AGENTS.md",
        "CLAUDE.md",
        ".agents/skills",
        ".claude/skills",
        ".agents/AGENTS.md",
    ];
    let mut changes = Vec::new();
    for row in members {
        let path = Path::new(row["worktree"].as_str().ok_or("missing member")?);
        let before = verify(path)?;
        if before["release"] != s["release"] {
            return Err("companion release mismatch".into());
        }
        let new = payload::agreements(delivery.dist, &before, delivery.plot, delivery.home)?;
        changes.push(stage(path, before, keys.to_vec(), &new)?);
    }
    let count = changes.len();
    publish(changes)?;
    Ok(json!({"workspace":ws,"verified":true,"reloaded":count}))
}

/// A pinned file and its row in the state, as they are and as they are after a move from `old`.
/// The frozen rules and permissions stay. Only the path of the program changes, with `limits` also
/// the time limits of the write tools, and in the Codex settings a gate folder with an older name.
fn moved(
    ws: &Path,
    key: &str,
    s: &Value,
    old: &Value,
    home: &Path,
    limits: bool,
) -> Result<(Value, Vec<u8>, Value), String> {
    let path = ws.join(key);
    let bytes = read(&path)?;
    let mode = path.metadata().map_err(|e| e.to_string())?.mode() & 0o7777;
    let row = json!([hash(&bytes), mode]);
    let program = |v: &Value| v.as_str().map(|id| format!("/releases/{id}/slop"));
    let (from, to) = (program(old), program(&s["release"]));
    let mut text = String::from_utf8(bytes)
        .map_err(|_| "invalid configuration")?
        .replace(
            &from.ok_or("missing release")?,
            &to.ok_or("missing release")?,
        );
    if key == ".codex/config.toml"
        && let Some(task) = s["task"].as_str().filter(|task| task.len() > 20)
    {
        let current = slop_spine::receipt::gate_root(home, task)?;
        let legacy =
            slop_spine::receipt::legacy_gate_root(home, task)?.ok_or("unexpected gate root")?;
        text = text.replace(&json!(legacy).to_string(), &json!(current).to_string());
    }
    if limits {
        text = actions::limits(key, text)?;
    }
    let next = json!([hash(text.as_bytes()), mode]);
    Ok((row, text.into_bytes(), next))
}

/// Writes the files that still belong to the previous release, each in one step.
fn complete(ws: &Path, s: &Value, home: &Path) -> Result<(), String> {
    let previous = &s["previous"];
    for key in PINNED {
        if previous["files"][key].is_null() {
            continue;
        }
        let (row, mut text, mut next) = moved(ws, key, s, &previous["release"], home, true)?;
        if row == s["files"][key] {
            continue;
        }
        if next != s["files"][key] {
            // An earlier release started this upgrade and kept the old limits.
            (_, text, next) = moved(ws, key, s, &previous["release"], home, false)?;
        }
        if row != previous["files"][key] || next != s["files"][key] {
            return Err(format!("workspace configuration changed: {key}"));
        }
        let tmp = ws.join(".slopmeister-tmp");
        pin::ensure(&tmp)?;
        let write = || -> std::io::Result<()> {
            let mut file = tempfile::NamedTempFile::new_in(&tmp)?;
            file.write_all(&text)?;
            let mode = row[1].as_u64().unwrap_or_default() as u32;
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(mode))?;
            file.as_file().sync_all()?;
            file.persist(ws.join(key))?;
            Ok(())
        };
        write().map_err(|e| format!("cannot write {key}: {e}"))?;
    }
    Ok(())
}

/// Moves every member to the release of this launch. The state names the new release and keeps the
/// old hashes before the first file changes, so a repeat finishes what a stop left.
pub(crate) fn upgrade(
    ws: &Path,
    s: &mut Value,
    delivery: &repository::Delivery<'_>,
) -> Result<(), String> {
    let mut members = Vec::new();
    for path in repository::worktrees(ws, s)? {
        members.push((restartable(&path)?, path));
    }
    // The primary goes last, so its state names the new release only when every member has it.
    for (state, path) in members.iter_mut().rev() {
        complete(path, state, delivery.home)?;
        let old = state["release"].clone();
        if old.is_string() && old != delivery.pin.release.as_str() {
            state["release"] = json!(delivery.pin.release);
            let mut files = json!({});
            for key in PINNED {
                if state["files"][key].is_null() {
                    continue;
                }
                let (row, _, next) = moved(path, key, state, &old, delivery.home, true)?;
                if row != next {
                    state["files"][key] = next;
                    files[key] = row;
                }
            }
            if files[".codex/hooks.json"].is_null() {
                return Err("missing pinned hooks".into());
            }
            // A stop can leave the hook of any earlier release trusted. The next launch moves it.
            let mut hooks = state["previous"]["hooks"].as_array().cloned();
            let hooks = hooks.get_or_insert_default();
            hooks.retain(|id| *id != old && *id != state["release"]);
            hooks.push(old.clone());
            state["previous"] = json!({"release":old,"files":files,"hooks":hooks});
            delivery.pin.record(path, &[])?;
            state::save(&location(path)?.join("state.json"), state)
                .map_err(|_| "cannot save the upgrade, repeat the command")?;
            complete(path, state, delivery.home)?;
        }
        verify(path)?;
    }
    let saved = &members[0].0;
    if !saved["previous"].is_null() {
        for key in ["release", "files", "previous"] {
            s[key] = saved[key].clone();
        }
    }
    Ok(())
}

#[test]
fn a_backup_keeps_the_modes_of_the_folders() {
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().canonicalize().unwrap();
    fs::create_dir_all(ws.join(".codex/rules")).unwrap();
    for (dir, mode) in [(".codex", 0o700), (".codex/rules", 0o711)] {
        fs::set_permissions(ws.join(dir), fs::Permissions::from_mode(mode)).unwrap();
    }
    let key = ".codex/rules/git-permission.rules";
    let change = stage(&ws, json!({}), vec![key], &payload::Files::new()).unwrap();
    for (dir, mode) in [(".codex", 0o700), (".codex/rules", 0o711)] {
        let meta = change.backup.path().join(dir).metadata().unwrap();
        assert_eq!(meta.mode() & 0o777, mode, "{dir}");
    }
}
