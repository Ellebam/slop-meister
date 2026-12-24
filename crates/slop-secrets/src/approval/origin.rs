use crate::tier::{self, Result};
use serde::Deserialize;
use slop_core::api::{hex, validate};
use std::{
    env,
    ffi::OsStr,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(crate) const WORKSPACE: &str = "SLOPMEISTER_SESSION_WORKSPACE";
pub(crate) const NO_RECORD: &str =
    "launcher identity unavailable: no record; retry after launch confirms or relaunch";
pub(crate) const NOT_CONFIRMED: &str = "launcher identity unavailable: record not confirmed; retry after launch confirms or run ikarus launch --confirm";
pub(crate) const WRONG_WORKSPACE: &str =
    "launcher identity unavailable: record for another workspace; run from the launched session";
pub(crate) const INVALID: &str =
    "launcher identity unavailable: record invalid or for another session; relaunch the session";

const WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug, Deserialize, PartialEq, Eq)]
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

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Probe {
    Ready(Identity),
    Wait(&'static str),
    Reject(&'static str),
}

fn missing(path: &Path) -> bool {
    matches!(path.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound)
}

pub(crate) fn workspace() -> Result<PathBuf> {
    let raw = env::var_os(WORKSPACE)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(NO_RECORD)?;
    raw.canonicalize().map_err(|_| NO_RECORD)
}

pub(crate) fn probe_at(
    home: &Path,
    ws: Option<&OsStr>,
    codex_thread: Option<&OsStr>,
    expected_tool: Option<&str>,
    expected_session: Option<&str>,
) -> Probe {
    let Some(ws) = ws
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .and_then(|p| p.canonicalize().ok())
    else {
        return Probe::Reject(NO_RECORD);
    };
    let name = format!("{}.json", hex::sha256(ws.as_os_str().as_encoded_bytes()));
    let state = home.join(".local/state");
    let native = state.join("slop/launch").join(&name);
    let legacy = state.join("slopmeister/launch").join(&name);
    let (path, old) = if !missing(&native) {
        (native, false)
    } else if !missing(&legacy) {
        (legacy, true)
    } else {
        return Probe::Wait(NO_RECORD);
    };
    let raw = match tier::private(&path) {
        Ok(raw) => raw,
        Err(_) if missing(&path) && missing(&state.join("slop/launch").join(&name)) => {
            return Probe::Wait(NO_RECORD);
        }
        Err(_) => return Probe::Reject(INVALID),
    };
    let Ok(id) = serde_json::from_slice::<Identity>(&raw) else {
        return Probe::Reject(INVALID);
    };
    if id.workspace != ws || ws.file_name().and_then(|s| s.to_str()) != Some(&id.task) {
        return Probe::Reject(WRONG_WORKSPACE);
    }
    if id.version != 1
        || !validate::is_slug(&id.task, 64)
        || !matches!(id.tool.as_str(), "codex" | "claude" | "agy" | "opencode")
        || expected_tool.is_some_and(|t| id.tool != t)
        || (id.tool != "opencode" && !validate::is_uuid_lower(&id.session_id))
        || id.session_id.is_empty()
        || expected_session.is_some_and(|s| id.session_id != s)
        || (old && (id.manager_run.is_some() || id.terminal.is_some()))
        || (id.tool == "codex"
            && codex_thread.is_some_and(|s| s != OsStr::new(id.session_id.as_str())))
    {
        return Probe::Reject(INVALID);
    }
    match id.state.as_str() {
        "confirmed" => Probe::Ready(id),
        "pending" | "prepared" => Probe::Wait(NOT_CONFIRMED),
        _ => Probe::Reject(INVALID),
    }
}

#[cfg(test)]
pub(crate) fn read_wait(
    home: &Path,
    ws: Option<&OsStr>,
    codex_thread: Option<&OsStr>,
    timeout: Duration,
    interval: Duration,
    cancel: impl Fn() -> bool,
) -> Result<Identity> {
    read_wait_for(
        home,
        ws,
        codex_thread,
        (None, None),
        (timeout, interval),
        cancel,
    )
}

pub(crate) fn wait_with(
    mut probe: impl FnMut() -> Probe,
    timeout: Duration,
    interval: Duration,
    cancel: impl Fn() -> bool,
) -> Result<Identity> {
    let start = Instant::now();
    let mut last: Option<&'static str> = None;
    loop {
        if cancel() {
            return Err("cancelled");
        }
        if let Some(err) = last
            && start.elapsed() >= timeout
        {
            return Err(err);
        }
        match probe() {
            Probe::Ready(id) => {
                if let Some(err) = last
                    && start.elapsed() >= timeout
                {
                    return Err(err);
                }
                return Ok(id);
            }
            Probe::Reject(e) => return Err(e),
            Probe::Wait(e) => {
                let left = timeout.saturating_sub(start.elapsed());
                if left.is_zero() {
                    return Err(e);
                }
                last = Some(e);
                std::thread::sleep(interval.min(left));
            }
        }
    }
}

pub(crate) fn read_wait_for(
    home: &Path,
    ws: Option<&OsStr>,
    codex_thread: Option<&OsStr>,
    expect: (Option<&str>, Option<&str>),
    window: (Duration, Duration),
    cancel: impl Fn() -> bool,
) -> Result<Identity> {
    let (expected_tool, expected_session) = expect;
    let (timeout, interval) = window;
    wait_with(
        || probe_at(home, ws, codex_thread, expected_tool, expected_session),
        timeout,
        interval,
        cancel,
    )
}

/// Non-waiting check used for post-approval verification and immediate reads.
pub(crate) fn identity() -> Result<Identity> {
    let home = tier::home().map_err(|_| INVALID)?;
    let ws = env::var_os(WORKSPACE);
    let thread = env::var_os("CODEX_THREAD_ID");
    match probe_at(&home, ws.as_deref(), thread.as_deref(), None, None) {
        Probe::Ready(id) => Ok(id),
        Probe::Wait(e) | Probe::Reject(e) => Err(e),
    }
}

/// Bounded wait used once before an action or approval when launch confirmation is still in flight.
pub(crate) fn identity_wait(cancel: impl Fn() -> bool) -> Result<Identity> {
    identity_wait_for(None, None, cancel)
}

pub(crate) fn identity_wait_for(
    expected_tool: Option<&str>,
    expected_session: Option<&str>,
    cancel: impl Fn() -> bool,
) -> Result<Identity> {
    let home = tier::home().map_err(|_| INVALID)?;
    let ws = env::var_os(WORKSPACE);
    let thread = env::var_os("CODEX_THREAD_ID");
    read_wait_for(
        &home,
        ws.as_deref(),
        thread.as_deref(),
        (expected_tool, expected_session),
        (WAIT, POLL),
        cancel,
    )
}

/// Startup check for native MCP servers: refuses missing workspace or any foreign/invalid record
/// (including another client or session ID) immediately while allowing an absent or pending record
/// for handshake only.
pub(crate) fn check_startup_for(
    expected_tool: Option<&str>,
    expected_session: Option<&str>,
) -> Result<PathBuf> {
    let home = tier::home().map_err(|_| INVALID)?;
    let ws_env = env::var_os(WORKSPACE);
    let thread = env::var_os("CODEX_THREAD_ID");
    let ws = workspace()?;
    match probe_at(
        &home,
        ws_env.as_deref(),
        thread.as_deref(),
        expected_tool,
        expected_session,
    ) {
        Probe::Ready(_) | Probe::Wait(_) => Ok(ws),
        Probe::Reject(e) => Err(e),
    }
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

pub(super) fn session_wait(cancel: impl Fn() -> bool) -> Result<Option<Identity>> {
    if env::var_os(WORKSPACE).is_none()
        && env::var("SLOPMEISTER_PHONE_SESSION").as_deref() == Ok("1")
    {
        Ok(None)
    } else {
        identity_wait(cancel).map(Some)
    }
}
