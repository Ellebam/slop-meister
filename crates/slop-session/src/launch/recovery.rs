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

pub(crate) fn timestamp_utc(now: time::OffsetDateTime) -> String {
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
    let members = repository::worktrees(ws, state)?;
    let mut guards = Vec::with_capacity(members.len());
    let mut paths = Vec::with_capacity(members.len());
    for path in members {
        let dir = workspace::location(&path)?;
        guards.push(
            Lock::acquire(&dir.join("spine.guard"))
                .map_err(|_| "workspace busy, retry re-pin after review or delivery")?,
        );
        workspace::restartable(&path)?;
        paths.push((path, dir));
    }
    Ok(RepinGuard {
        paths,
        _guards: guards,
    })
}

fn install_agy_repin(
    path: &Path,
    next: &mut Value,
    delivery: &repository::Delivery<'_>,
    added: &mut Vec<PathBuf>,
) -> Result<(), String> {
    if next["tool"] != "agy" {
        return Ok(());
    }
    let agy = workspace::payload::agy_repin(
        delivery.dist,
        &delivery.pin.binary,
        path,
        next,
        delivery.home,
    )?;
    let entries = [
        ".agents/agy-settings.json",
        ".agents/service-actions",
        ".agents/plugins",
    ];
    let missing: Vec<&str> = entries
        .into_iter()
        .filter(|entry| {
            agy.keys()
                .any(|k| k == entry || k.starts_with(&format!("{entry}/")))
                && path.join(entry).symlink_metadata().is_err()
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let stage = tempfile::tempdir_in(path).map_err(|_| "cannot stage agy re-pin")?;
    workspace::payload::write(stage.path(), &agy)?;
    for entry in missing {
        let dest = path.join(entry);
        std::fs::rename(stage.path().join(entry), &dest)
            .map_err(|_| "cannot publish agy re-pin")?;
        added.push(dest);
    }
    let roots = next["roots"]
        .as_array()
        .ok_or("missing roots")?
        .iter()
        .filter(|v| **v != next["allocation"])
        .map(|v| v.as_str().ok_or("invalid root"))
        .collect::<Result<Vec<_>, _>>()?;
    next["files"] = workspace::files(path, &roots)?;
    Ok(())
}

/// Puts back the pinned profile that a stopped re-pin replaced, in the workspace and its companions.
pub(super) fn settle(ws: &Path, state: &mut Value) -> Result<(), String> {
    for path in repository::worktrees(ws, state)? {
        let mut saved = workspace::restartable(&path)?;
        if saved["spine_lock"].is_null() {
            continue;
        }
        let dir = workspace::location(&path)?;
        restore_lock(&dir, workspace::profile(&dir, &saved)?.as_bytes())?;
        saved.as_object_mut().map(|row| row.remove("spine_lock"));
        state::save(&dir.join("state.json"), &saved)
            .map_err(|_| "cannot save the state, repeat the command")?;
    }
    state.as_object_mut().map(|row| row.remove("spine_lock"));
    Ok(())
}

/// A worker that already stopped can move too.
pub(super) fn ended(ws: &Path, tool: Option<&str>) -> Result<(), String> {
    let tool = tool.ok_or("missing saved tool")?;
    let inventory = crate::worker::inventory("local")?;
    let path = ws.to_str().ok_or("invalid workspace")?;
    let turn = match crate::redispatch::live(&inventory, path, tool, "", tool == "agy") {
        Ok(agent) => crate::redispatch::wait(agent, tool),
        Err(_) if workspace::occupants(ws)?.is_empty() => return Ok(()),
        Err(e) => e,
    };
    if turn == "redispatch" {
        return Ok(());
    }
    Err(format!(
        "the worker's turn has not ended or background work is open ({turn}). Nothing was changed. Repeat the command later."
    ))
}

/// Apply an explicit `--repin` to primary and companion workspaces while holding `RepinGuard`.
pub(super) fn apply_repin(
    guard: RepinGuard,
    state: &mut Value,
    settings: &Resolved,
    repin: &Repin,
    delivery: &repository::Delivery<'_>,
) -> Result<Value, String> {
    let next_lock = slop_spine::lock::digest_of(settings)?;
    let mut backups = Vec::with_capacity(guard.paths.len());
    for (path, dir) in &guard.paths {
        let prior_state = workspace::verify(path)?;
        let mut kept = prior_state.clone();
        kept["spine_lock"] =
            json!({"text":workspace::profile(dir, &prior_state)?,"next":next_lock});
        backups.push((path.clone(), dir.clone(), prior_state, kept));
    }
    let entry = json!({
        "at": timestamp_utc(time::OffsetDateTime::now_utc()),
        "old": repin.old,
        "new": repin.new,
    });
    let mut applied = Vec::new();
    let mut added: Vec<Vec<PathBuf>> = vec![Vec::new(); backups.len()];
    let update = (|| -> Result<(), String> {
        for (index, (path, dir, prior_state, kept)) in backups.iter().enumerate() {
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
            applied.push(index);
            install_agy_repin(path, &mut next, delivery, &mut added[index])?;
            // A stop before the last save leaves the next lock, and `settle` needs this one.
            state::save(&dir.join("state.json"), kept)
                .map_err(|_| "cannot save the pinned profile")?;
            let digest = slop_spine::lock::replace(dir, settings)?;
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
            let (_, dir, prior_state, kept) = &backups[index];
            let file = dir.join("state.json");
            // The state goes first, so that a stop here finds the old lock, too. When it cannot be
            // saved, a finished member keeps the next state and lock, which belong together.
            let _ = state::save(&file, kept);
            if !state::load::<Value>(&file)
                .is_ok_and(|now| now["spine_digest"] == prior_state["spine_digest"])
            {
                continue;
            }
            for path in added[index].iter().rev() {
                if path.is_dir() {
                    let _ = std::fs::remove_dir_all(path);
                } else {
                    let _ = std::fs::remove_file(path);
                }
            }
            let text = kept["spine_lock"]["text"].as_str().unwrap_or_default();
            if restore_lock(dir, text.as_bytes()).is_ok() {
                let _ = state::save(&file, prior_state);
            }
        }
        return Err(err);
    }
    Ok(entry)
}

pub(super) fn stop(
    o: &Options,
    ws: &Path,
    home: &Path,
    stopped: &mut Option<Options>,
) -> Result<(), String> {
    let previous = match o.get("resume") {
        Some(session) => {
            let path = crate::meter::identity::path(ws)?;
            let previous: Value = state::load(&path).map_err(|_| "missing launch identity")?;
            crate::account::check_resume(ws, session)?;
            Some((path, previous))
        }
        None => None,
    };
    let closed = clients::close(ws, home, &o.name, None)?;
    *stopped = closed.then(|| o.clone());
    clients::settle(ws, home, &o.name, closed)?;
    *stopped = Some(o.clone());
    let Some((path, previous)) = previous else {
        return Ok(());
    };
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
    let dir = workspace::location(ws)?;
    match state::load::<Value>(&dir.join("issue.json")) {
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
        // A launch that failed early saved no association, so its retry names the issue again.
        // The association is saved before `pending.json`, so without it next to that file it was lost.
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && (id.is_none() || o.has("redispatch") && !dir.join("pending.json").exists()) =>
        {
            Ok(id)
        }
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
