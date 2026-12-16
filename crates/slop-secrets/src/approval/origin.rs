use crate::tier::{self, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{env, path::PathBuf};
const BAD: &str = "launcher identity is unavailable or unconfirmed";
pub(crate) const WORKSPACE: &str = "SLOPMEISTER_SESSION_WORKSPACE";
#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    version: u8,
    state: String,
    pub workspace: PathBuf,
    pub task: String,
    pub tool: String,
    session_id: String,
    manager_run: Option<String>,
    terminal: Option<String>,
}
pub(crate) fn identity() -> Result<Identity> {
    let ws = env::var_os(WORKSPACE)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(BAD)?;
    let ws = ws.canonicalize().map_err(|_| BAD)?;
    let key = Sha256::digest(ws.as_os_str().as_encoded_bytes());
    let name = key.iter().map(|b| format!("{b:02x}")).collect::<String>() + ".json";
    let state = tier::home()?.join(".local/state");
    let native = state.join("slop/launch").join(&name);
    let old = matches!(native.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound);
    let path = if old {
        state.join("slopmeister/launch").join(name)
    } else {
        native
    };
    let raw = tier::private(&path).map_err(|_| BAD)?;
    let id: Identity = serde_json::from_slice(&raw).map_err(|_| BAD)?;
    let uuid = regex::Regex::new(r"^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$").unwrap();
    if id.version != 1
        || id.state != "confirmed"
        || id.workspace != ws
        || ws.file_name().and_then(|s| s.to_str()) != Some(&id.task)
        || !regex::Regex::new("^[a-z0-9][a-z0-9-]{0,63}$")
            .unwrap()
            .is_match(&id.task)
        || !matches!(id.tool.as_str(), "codex" | "claude" | "agy" | "opencode")
        || (id.tool != "opencode" && !uuid.is_match(&id.session_id))
        || id.session_id.is_empty()
        || (old && (id.manager_run.is_some() || id.terminal.is_some()))
        || (id.tool == "codex"
            && env::var_os("CODEX_THREAD_ID").is_some_and(|s| s != id.session_id.as_str()))
    {
        return Err(BAD);
    }
    Ok(id)
}

pub(super) fn session() -> Result<Option<Identity>> {
    if env::var_os(WORKSPACE).is_none()
        && env::var("SLOPMEISTER_PHONE_SESSION").as_deref() == Ok("1")
    {
        Ok(None)
    } else {
        identity().map(Some)
    }
}
