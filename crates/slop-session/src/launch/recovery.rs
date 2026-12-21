use super::Options;
use crate::{claims, clients, repository, workspace};
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, state};
use slop_spine::profile::Resolved;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

const MAX_REPINS: usize = 50;

pub(super) struct Repin {
    pub old: Value,
    pub new: Value,
    pub changed: bool,
}

pub(super) fn snapshot(resolved: &Resolved, spine_digest: &str) -> Value {
    json!({
        "spine_digest": spine_digest,
        "axes": {
            "security": resolved.profile.security,
            "stability": resolved.profile.stability,
            "performance": resolved.profile.performance,
            "speed": resolved.profile.speed,
        },
        "worker": resolved.roles.get("worker"),
        "support": resolved.roles.get("support"),
        "end_reviewer": resolved.roles.get("end_reviewer"),
        "end_review": resolved.end_review,
        "gate": resolved.gate,
        "mutation": resolved.mutation,
        "benchmark": resolved.benchmark,
    })
}

fn timestamp_utc() -> String {
    let now = time::OffsetDateTime::now_utc();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
    )
}

fn append_repin(state: &mut Value, entry: &Value) -> Result<(), String> {
    let list = state
        .as_object_mut()
        .ok_or("invalid session state")?
        .entry("repins")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or("invalid repin history")?;
    list.push(entry.clone());
    if list.len() > MAX_REPINS {
        let drop = list.len() - MAX_REPINS;
        list.drain(..drop);
    }
    Ok(())
}

fn restore_lock(dir: &Path, bytes: &[u8]) -> Result<(), String> {
    let target = dir.join("spine.lock.toml");
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    tmp.write_all(bytes).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(target).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) struct RepinGuard {
    paths: Vec<(PathBuf, PathBuf)>,
    _guards: Vec<Lock>,
}

/// Acquire `spine.guard` on primary and all companions before stopping the old worker.
pub(super) fn lock_repin(ws: &Path, state: &Value) -> Result<RepinGuard, String> {
    let members: Vec<PathBuf> = if state["directory"] == true {
        vec![ws.to_path_buf()]
    } else {
        repository::paths(ws, state)?
    };
    let mut guards = Vec::with_capacity(members.len());
    let mut paths = Vec::with_capacity(members.len());
    for path in members {
        let dir = workspace::location(&path)?;
        guards.push(
            Lock::acquire(&dir.join("spine.guard"))
                .map_err(|_| "workspace busy, retry re-pin after review or delivery")?,
        );
        workspace::verify(&path)?;
        paths.push((path, dir));
    }
    Ok(RepinGuard {
        paths,
        _guards: guards,
    })
}

/// Apply an explicit `--repin` to primary and companion workspaces while holding `RepinGuard`.
pub(super) fn apply_repin(
    guard: RepinGuard,
    state: &mut Value,
    settings: &Resolved,
    repin: &Repin,
) -> Result<Value, String> {
    let mut backups = Vec::with_capacity(guard.paths.len());
    for (path, dir) in &guard.paths {
        let prior_state = workspace::verify(path)?;
        let prior_lock = workspace::read(&dir.join("spine.lock.toml"))?;
        backups.push((path.clone(), dir.clone(), prior_state, prior_lock));
    }
    let entry = json!({
        "at": timestamp_utc(),
        "old": repin.old,
        "new": repin.new,
    });
    let mut applied = Vec::new();
    let update = (|| -> Result<(), String> {
        for (index, (path, dir, prior_state, _)) in backups.iter().enumerate() {
            let mut next = if index == 0 {
                state.clone()
            } else {
                let mut child = prior_state.clone();
                child["tool"] = state["tool"].clone();
                child["native"] = state["native"].clone();
                child
            };
            if let Some(map) = next.as_object_mut() {
                map.remove("worker");
            }
            let digest = slop_spine::lock::replace(dir, settings)?;
            applied.push(index);
            next["spine_digest"] = json!(digest);
            if repin.changed {
                append_repin(&mut next, &entry)?;
            }
            state::save(&dir.join("state.json"), &next)
                .map_err(|_| "cannot save re-pinned state")?;
            workspace::verify(path)?;
            if index == 0 {
                *state = next;
            }
        }
        Ok(())
    })();
    if let Err(err) = update {
        for index in applied.into_iter().rev() {
            let (_, dir, prior_state, prior_lock) = &backups[index];
            let _ = restore_lock(dir, prior_lock);
            let _ = state::save(&dir.join("state.json"), prior_state);
        }
        return Err(err);
    }
    Ok(entry)
}

pub(super) fn stop(o: &Options, ws: &Path, home: &Path) -> Result<(), String> {
    let Some(session) = o.get("resume") else {
        return clients::stop(ws, home, &o.name, None);
    };
    let path = crate::meter::identity::path(ws)?;
    let previous: Value = state::load(&path).map_err(|_| "missing launch identity")?;
    crate::account::check_resume(ws, session)?;
    clients::stop(ws, home, &o.name, None)?;
    // A failed start must leave the same stopped session available for recovery.
    state::save(&path, &previous).map_err(|_| "cannot retain stopped session".into())
}

pub(super) fn issue(o: &Options, ws: &Path, reuse: bool) -> Result<Option<u64>, String> {
    let id = o
        .get("issue-id")
        .or(o.get("issue"))
        .map(claims::number)
        .transpose()?;
    if !reuse {
        return Ok(id);
    }
    let path = workspace::location(ws)?.join("issue.json");
    match state::load::<Value>(&path) {
        Ok(r) => {
            let saved = r["issue"]
                .as_u64()
                .filter(|n| *n > 0)
                .ok_or("invalid saved issue")?;
            if r["workspace"] != json!(ws)
                || r["plot"] != o.plot
                || r["tasks"] != "github"
                || id.is_some_and(|n| n != saved)
            {
                return Err("wrong issue association".into());
            }
            Ok(Some(saved))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && id.is_none() => Ok(None),
        Err(_) => Err("missing or unreadable issue association".into()),
    }
}

pub(super) fn abandon(
    o: &Options,
    ws: &Path,
    home: &Path,
    id: Option<u64>,
) -> Result<Value, String> {
    let path = Path::new(o.get("handoff").ok_or("missing handoff")?);
    if !path.starts_with(ws)
        || std::str::from_utf8(&workspace::read(path)?).map_or(true, |s| s.trim().is_empty())
    {
        return Err("abandon requires a nonempty handoff inside the workspace".into());
    }
    let stop = || clients::stop(ws, home, &o.name, None);
    if id.is_some() {
        claims::lifecycle("release", ws, Some(&o.plot), id, None, Some(&stop))?;
    } else {
        stop()?;
    }
    Ok(json!({"workspace":ws,"abandoned":true}))
}

pub(super) fn restore(o: &Options, prior: Option<&Value>) -> Result<Options, String> {
    let mut result = o.clone();
    if let Some(saved) = prior {
        if !result.has("tool") {
            // An older release saved no tool, so its client is unknown. Ask instead of guessing.
            let tool = saved["tool"].as_str().ok_or(super::NO_SAVED_TOOL)?;
            result.flags.insert("tool".into(), vec![tool.into()]);
        }
        if result.native.is_empty()
            && (!result.has("repin") || saved["tool"].as_str() == Some(result.tool()))
            && let Some(native) = saved.get("native")
        {
            result.native = serde_json::from_value(native.clone())
                .map_err(|_| "invalid saved client options")?;
        }
        result.validate()?;
    }
    Ok(result)
}
