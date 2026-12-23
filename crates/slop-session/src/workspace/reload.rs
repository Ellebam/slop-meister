use super::{files, location, payload, shipping, verify};
use crate::{launch::pin, repository};
use serde_json::{Value, json};
use slop_core::api::state;
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

struct Change {
    ws: PathBuf,
    before: Value,
    next: TempDir,
    backup: TempDir,
    keys: Vec<&'static str>,
    applied: Vec<&'static str>,
    repinned: Option<Value>,
}

impl Change {
    fn apply(&mut self, release: &Value, index: Option<&pin::IndexLock>) -> Result<(), String> {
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
        if &after["release"] != release {
            pin::repin(
                index.ok_or("missing launch index lock")?,
                &self.ws,
                &after["release"],
                release,
            )?;
            self.repinned = Some(release.clone());
            after["release"] = release.clone();
        }
        state::save(&location(&self.ws)?.join("state.json"), &after)
            .map_err(|_| "cannot save refreshed state")?;
        verify(&self.ws)?;
        Ok(())
    }
    fn restore(&mut self, index: Option<&pin::IndexLock>) -> Result<(), String> {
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
        if let Some(next) = &self.repinned {
            pin::repin(
                index.ok_or("missing launch index lock")?,
                &self.ws,
                next,
                &self.before["release"],
            )?;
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
        fs::create_dir_all(backup.path().join(key).parent().unwrap())
            .map_err(|_| "cannot prepare reload backup")?;
    }
    Ok(Change {
        ws: path.into(),
        before,
        next,
        backup,
        applied: vec![],
        keys,
        repinned: None,
    })
}

fn publish(
    mut changes: Vec<Change>,
    release: &Value,
    index: Option<&pin::IndexLock>,
) -> Result<(), String> {
    for i in 0..changes.len() {
        if let Err(e) = changes[i].apply(release, index) {
            let mut retained = Vec::new();
            for mut change in changes.into_iter().take(i + 1).rev() {
                if !change.applied.is_empty() && change.restore(index).is_err() {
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
pub(super) fn swap(
    members: Vec<(PathBuf, Value, payload::Files)>,
    release: &Value,
) -> Result<(), String> {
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
    publish(changes, release, None)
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
    let release = json!(delivery.pin.release);
    let mut changes = Vec::new();
    for row in members {
        let path = Path::new(row["worktree"].as_str().ok_or("missing member")?);
        let before = verify(path)?;
        if before["release"] != s["release"] {
            return Err("companion release mismatch".into());
        }
        let (keys, new) = if release == s["release"] {
            (
                vec![
                    "AGENTS.md",
                    "CLAUDE.md",
                    ".agents/skills",
                    ".claude/skills",
                    ".agents/AGENTS.md",
                ],
                payload::agreements(delivery.dist, &before, delivery.plot, delivery.home)?,
            )
        } else {
            // Keep frozen rules and permissions. Substitute the verified binary path
            // and replace any legacy tilde-named long-task gate root in `.codex/config.toml`.
            let old = format!(
                "/releases/{}/slop",
                s["release"].as_str().ok_or("missing release")?
            );
            let next = format!("/releases/{}/slop", delivery.pin.release.as_str());
            let gate_swap = before["task"]
                .as_str()
                .filter(|task| task.len() > 20)
                .map(|task| -> Result<(String, String), String> {
                    let current = slop_spine::receipt::gate_root(delivery.home, task)?;
                    let legacy = slop_spine::receipt::legacy_gate_root(delivery.home, task)?
                        .ok_or("unexpected gate root")?;
                    Ok((json!(legacy).to_string(), json!(current).to_string()))
                })
                .transpose()?;
            let mut keys = Vec::new();
            let mut new = payload::Files::new();
            for key in [
                ".claude/settings.json",
                ".claude/access-settings.json",
                ".claude/service-actions/mcp.json",
                ".agents/plugins/slop-service-actions/mcp_config.json",
                ".codex/hooks.json",
                ".codex/config.toml",
                ".codex/rules/git-permission.rules",
            ] {
                let Some(entry) = before["files"].get(key) else {
                    continue;
                };
                let text = String::from_utf8(super::read(&path.join(key))?)
                    .map_err(|_| "invalid configuration")?;
                let mut updated = text.replace(&old, &next);
                if key == ".codex/config.toml"
                    && let Some((legacy_gate, current_gate)) = &gate_swap
                {
                    updated = updated.replace(legacy_gate, current_gate);
                }
                if updated != text {
                    let mode = entry[1].as_u64().ok_or("missing file mode")? as u32;
                    new.insert(key.into(), (updated.into_bytes(), mode));
                    keys.push(key);
                }
            }
            if !keys.contains(&".codex/hooks.json") {
                return Err("missing pinned hooks".into());
            }
            (keys, new)
        };
        changes.push(stage(path, before, keys, &new)?);
    }
    let index = if release != s["release"] {
        let guard = pin::lock_index(&super::home()?.state())?;
        super::pinned(&delivery.pin.release)?;
        Some(guard)
    } else {
        None
    };
    let count = changes.len();
    publish(changes, &release, index.as_ref())?;
    Ok(json!({"workspace":ws,"verified":true,"reloaded":count}))
}
