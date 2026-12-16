use super::{files, location, payload, verify};
use crate::repository;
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
        for key in [
            "AGENTS.md",
            "CLAUDE.md",
            ".agents/skills",
            ".claude/skills",
            ".agents/AGENTS.md",
        ] {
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
    let mut changes = Vec::new();
    for row in members {
        let path = Path::new(row["worktree"].as_str().ok_or("missing member")?);
        let before = verify(path)?;
        if before["release"] != s["release"] {
            return Err("companion release mismatch".into());
        }
        let new = payload::agreements(delivery.dist, &before, delivery.plot, delivery.home)?;
        let stage = || tempfile::tempdir_in(path).map_err(|_| "cannot stage reload");
        let next = stage()?;
        payload::write(next.path(), &new)?;
        let backup = stage()?;
        for dir in [".agents", ".claude"] {
            fs::create_dir(backup.path().join(dir)).map_err(|_| "cannot prepare reload backup")?;
        }
        changes.push(Change {
            ws: path.into(),
            before,
            next,
            backup,
            applied: vec![],
        });
    }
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
    Ok(json!({"workspace":ws,"verified":true,"reloaded":changes.len()}))
}
