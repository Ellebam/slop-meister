use super::Options;
use crate::{claims, clients, workspace};
use serde_json::{Value, json};
use slop_core::api::state;
use std::path::Path;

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
            && let Some(native) = saved.get("native")
        {
            result.native = serde_json::from_value(native.clone())
                .map_err(|_| "invalid saved client options")?;
        }
        result.validate()?;
    }
    Ok(result)
}
