use super::{orca, quote};
use crate::{
    claims::Claim,
    launch::{Options, pin::ensure},
    repository, workspace,
};
use serde_json::{Value, json};
use slop_core::api::state;
use slop_spine::profile::Resolved;
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

pub(super) fn records(home: &Path) -> PathBuf {
    std::env::var_os("PLOT_SESSION_STATE_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".slopmeister/checkout/tmp/plot-session"))
}

// Resolve the user-owned ~/.slopmeister/checkout symlink once without allowing link chains,
// foreign or world-writable targets, or links inside the resolved directory.
pub(super) fn resolved_records_in(home: &Path, dir: PathBuf) -> Result<PathBuf, String> {
    let uid = rustix::process::getuid().as_raw();
    let checkout = home.join(".slopmeister/checkout");
    let resolved = if let Ok(tail) = dir.strip_prefix(&checkout) {
        if !checkout.is_absolute() {
            return Err("unsafe launcher storage: not absolute".into());
        }
        let parent = checkout
            .parent()
            .ok_or("unsafe launcher storage: not absolute")?;
        if parent.ancestors().any(Path::is_symlink) {
            return Err("unsafe launcher storage: linked ancestor".into());
        }
        let base = match checkout.symlink_metadata() {
            Ok(m) if m.is_symlink() => {
                if m.uid() != uid {
                    return Err("unsafe launcher storage: foreign owner".into());
                }
                let target = parent.join(
                    checkout
                        .read_link()
                        .map_err(|_| "unsafe launcher storage: unreadable link")?,
                );
                // Check each component without trailing slashes or `.`, which make lstat follow links.
                let mut walk = PathBuf::new();
                for part in target.components() {
                    match part {
                        std::path::Component::CurDir => continue,
                        std::path::Component::ParentDir => walk.push(part),
                        _ => {
                            walk.push(part);
                            if walk.is_symlink() {
                                return Err("unsafe launcher storage: link chain".into());
                            }
                        }
                    }
                }
                target
                    .canonicalize()
                    .map_err(|_| "missing launcher storage")?
            }
            Ok(m) if m.is_dir() => checkout
                .canonicalize()
                .map_err(|_| "missing launcher storage")?,
            Ok(_) => return Err("unsafe launcher storage: not a directory".into()),
            Err(_) => return Err("missing launcher storage".into()),
        };
        let meta = base
            .symlink_metadata()
            .map_err(|_| "missing launcher storage")?;
        if !meta.is_dir() {
            return Err("unsafe launcher storage: not a directory".into());
        }
        if meta.uid() != uid {
            return Err("unsafe launcher storage: foreign owner".into());
        }
        if meta.mode() & 0o002 != 0 {
            return Err("unsafe launcher storage: world-writable".into());
        }
        if tail.as_os_str().is_empty() {
            base
        } else {
            base.join(tail)
        }
    } else {
        dir
    };
    let meta = resolved
        .symlink_metadata()
        .map_err(|_| "missing launcher storage")?;
    if meta.is_symlink() {
        return Err("unsafe launcher storage: link chain".into());
    }
    if !meta.is_dir() {
        return Err("unsafe launcher storage: not a directory".into());
    }
    if meta.uid() != uid {
        return Err("unsafe launcher storage: foreign owner".into());
    }
    if meta.mode() & 0o002 != 0 {
        return Err("unsafe launcher storage: world-writable".into());
    }
    if resolved
        .canonicalize()
        .map_err(|_| "missing launcher storage")?
        != resolved
    {
        return Err("unsafe launcher storage: non-canonical path".into());
    }
    Ok(resolved)
}

pub(super) fn resolved_records(home: &Path) -> Result<PathBuf, String> {
    resolved_records_in(home, records(home))
}

/// The terminal that the launcher files of this name belong to.
fn bound(home: &Path, name: &str) -> Result<Option<String>, String> {
    let file = records(home).join(format!("{name}.orca"));
    if !file
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        if !file.symlink_metadata().is_ok_and(|m| {
            m.is_file()
                && m.nlink() == 1
                && m.uid() == rustix::process::getuid().as_raw()
                && m.len() <= 256
        }) {
            return Err("unsafe terminal record".into());
        }
        let text = fs::read_to_string(file).map_err(|_| "invalid terminal record")?;
        Ok(Some(text.trim().to_owned()))
    } else {
        Ok(None)
    }
}

/// The saved terminal of a worker, as the sender of a job that has none. Orca also takes a closed one.
pub(crate) fn sender(ws: &Path, home: &Path, name: &str) -> Result<String, String> {
    let handle = bound(home, name)?.ok_or("the worker has no saved terminal")?;
    let list = orca(&["terminal", "list", "--limit", "1000"])?;
    let mut rows = list["terminals"].as_array().into_iter().flatten();
    if rows.any(|r| r["handle"] == handle && r["worktreePath"] != serde_json::json!(ws)) {
        return Err("the saved terminal belongs to another workspace now".into());
    }
    Ok(handle)
}

/// Whether the launcher files of this name belong to another workspace, which only an older program
/// allowed. Without both terminals nobody can tell, so the files count as those of this workspace.
pub(crate) fn taken(ws: &Path, home: &Path, name: &str) -> Result<bool, String> {
    let pending = workspace::location(ws)?.join("pending.json");
    let own = state::load::<Value>(&pending).ok();
    let own = own.as_ref().and_then(|start| start["terminal"].as_str());
    Ok(own.is_some() && bound(home, name)?.is_some_and(|handle| Some(handle.as_str()) != own))
}

pub(crate) fn known(ws: &Path, home: &Path, name: &str) -> Result<Option<String>, String> {
    let handle = bound(home, name)?;
    let list = orca(&["terminal", "list", "--limit", "1000"])?;
    if list["truncated"] != false {
        return Err("incomplete terminal list".into());
    }
    let mut matched = None;
    for row in list["terminals"].as_array().ok_or("missing terminals")? {
        let id = row["handle"].as_str().ok_or("invalid terminal")?;
        let path = row["worktreePath"]
            .as_str()
            .ok_or("missing terminal workspace")?;
        let left = || Path::new(path) == ws && crate::account::left(ws, row);
        if Some(id) == handle.as_deref() || matched.is_none() && left() {
            if (!ws.as_os_str().is_empty() && Path::new(path) != ws)
                || matched.replace(id.to_owned()).is_some()
            {
                return Err("ambiguous or foreign terminal".into());
            }
        } else if !ws.as_os_str().is_empty() && Path::new(path) == ws {
            // Orca shows a person the title, not the handle.
            let title: String = row["title"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(80)
                .collect();
            let shown = repository::sanitize(&format!("{id} \"{title}\""));
            return Err(format!(
                "unowned terminal {shown} in workspace. Look at it, close it in Orca, then repeat this command"
            ));
        }
    }
    Ok(matched)
}

pub(crate) fn proof_owner(home: &Path, name: &str) -> Result<Value, String> {
    if !crate::plots::name(name) {
        return Err("invalid proof owner".into());
    }
    let handle = known(Path::new(""), home, name)?.ok_or("proof owner is not live")?;
    Ok(json!({"name":name,"handle":handle}))
}

fn identity(ws: &Path) -> Result<PathBuf, String> {
    let file = crate::meter::identity::path(ws)?;
    ensure(file.parent().unwrap())?;
    Ok(file)
}

fn check_identity(ws: &Path) -> Result<(), String> {
    let file = crate::meter::identity::path(ws)?;
    if !file
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        crate::meter::identity::Identity::read(ws)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RetryPhase {
    Redispatch,
    Confirm,
    Inspect,
}

const MARK_REDISPATCH: &str = " [retry:redispatch]";
const MARK_CONFIRM: &str = " [retry:confirm]";
const MARK_INSPECT: &str = " [retry:inspect]";

pub(crate) fn strip_retry_marker(text: &str) -> Option<(&str, RetryPhase)> {
    for (marker, phase) in [
        (MARK_REDISPATCH, RetryPhase::Redispatch),
        (MARK_CONFIRM, RetryPhase::Confirm),
        (MARK_INSPECT, RetryPhase::Inspect),
    ] {
        if let Some(prefix) = text.strip_suffix(marker) {
            return Some((prefix, phase));
        }
    }
    None
}

fn safe_arg(text: &str) -> String {
    quote(&super::sanitize_text(text, 4096))
}

pub(crate) fn retry_command(
    o: &Options,
    ws: Option<&Path>,
    phase: RetryPhase,
    host: Option<&str>,
    remote_binary: Option<&str>,
) -> String {
    if o.has("proof-for") && phase != RetryPhase::Confirm {
        if let Some(ws) = ws {
            return format!(
                "ikarus workspace remove {} (then start a fresh proof launch)",
                safe_arg(&ws.to_string_lossy())
            );
        }
        return "remove the unused proof workspace before starting a fresh proof launch".into();
    }
    if phase == RetryPhase::Inspect {
        return "inspect Orca terminals and the workspace before retrying".into();
    }
    let mut parts = vec!["ikarus".to_owned(), "launch".to_owned()];
    if !o.has("directory")
        && let Some(repo) = o.repo.as_deref()
    {
        parts.push(safe_arg(repo));
    }
    parts.push(safe_arg(&o.plot));
    parts.push(safe_arg(&o.name));
    if o.has("directory") {
        parts.push("--directory".into());
    }
    match phase {
        RetryPhase::Confirm => {
            parts.push("--confirm".into());
        }
        RetryPhase::Redispatch => {
            parts.push("--redispatch".into());
            // Without a tool the remote worker keeps its saved one, which this side does not know.
            // A failed re-pin can have saved the old or the new one, so the saved one counts there too.
            if !o.has("repin") && (host.is_none() || o.has("tool")) {
                parts.push("--tool".into());
                parts.push(safe_arg(o.tool()));
            }
        }
        RetryPhase::Inspect => unreachable!(),
    }
    if let Some(manager) = o.get("managed-by") {
        parts.push("--managed-by".into());
        parts.push(safe_arg(manager));
    }
    if let Some(host) = host {
        parts.push("--host".into());
        parts.push(safe_arg(host));
    }
    if let Some(binary) = remote_binary {
        parts.push("--remote-binary".into());
        parts.push(safe_arg(binary));
    }
    if phase == RetryPhase::Redispatch {
        // Once the new manager is saved, a normal restart goes on.
        let saved = ws.and_then(|ws| {
            state::load::<Value>(&workspace::location(ws).ok()?.join("state.json")).ok()
        });
        if o.has("take-over")
            && saved.is_none_or(|s| s["manager_run"].as_str() != o.get("managed-by"))
        {
            parts.push("--take-over".into());
        }
        // Without it the repeat of a stopped order would refuse a half-changed group.
        if o.has("allow-shipping") {
            parts.push("--allow-shipping".into());
        }
        if o.has("upgrade") {
            parts.push("--upgrade".into());
        }
        // A restart that failed early saved no new target. Without it the repeat keeps the old one.
        for pair in o.all("push-branch").as_chunks::<2>().0 {
            if o.has("redispatch") {
                parts.push(format!(
                    "--push-branch {} {}",
                    safe_arg(&pair[0]),
                    safe_arg(&pair[1])
                ));
            }
        }
        if let Some(resume) = o.get("resume") {
            parts.push("--resume".into());
            parts.push(safe_arg(resume));
        } else if let Some(issue) = o.get("issue") {
            parts.push("--issue".into());
            parts.push(safe_arg(issue));
        } else if let Some(note) = o.get("note") {
            parts.push("--note".into());
            parts.push(safe_arg(note));
        } else {
            if let Some(issue) = o.get("issue-id") {
                parts.push("--issue-id".into());
                parts.push(safe_arg(issue));
            }
            parts.push("<".into());
            parts.push("<kickoff-file>".into());
        }
    }
    parts.join(" ")
}

/// The command that starts another worker with the role, the manager, the slot and the host of the
/// saved one.
pub(crate) fn new_worker(o: &Options, repo: Option<&Path>, saved: &Value) -> String {
    let entry = if saved["allocation"].is_null() {
        "ikarus launch"
    } else {
        "ikarus slot up"
    };
    let mut parts = vec![entry.to_owned()];
    parts.extend(repo.map(|repo| safe_arg(&repo.to_string_lossy())));
    parts.push(format!("{0} {0}-<new-name>", safe_arg(&o.plot)));
    if repo.is_none() {
        parts.push("--directory".into());
    }
    parts.push(format!("--tool {}", safe_arg(o.tool())));
    if o.tool() == "opencode" {
        parts.push("--model <provider/model>".into());
    }
    for (key, option) in [
        ("weekly_update", "--weekly-update"),
        ("weekly_housekeeping", "--weekly-housekeeping"),
    ] {
        if saved[key] == true {
            parts.push(option.into());
        }
    }
    for (value, option) in [
        (&saved["manager_run"], "--managed-by"),
        (&saved["proof_owner"]["name"], "--proof-for"),
    ] {
        if let Some(value) = value.as_str().filter(|v| !v.is_empty()) {
            parts.push(format!("{option} {}", safe_arg(value)));
        }
    }
    if let Some(host) = o.get("host") {
        parts.push(format!("--host {}", safe_arg(host)));
    }
    parts.push("< <kickoff-file>".into());
    parts.join(" ")
}

pub(crate) fn describe_existing(ws: &Path, terminal_note: &str) -> String {
    let mut items = Vec::new();
    if ws.exists() {
        items.push(format!(
            "workspace {}",
            super::sanitize_text(&ws.to_string_lossy(), 4096)
        ));
    } else {
        items.push("no workspace".into());
    }
    if let Ok(dir) = workspace::location(ws) {
        if dir.join("state.json").is_file() {
            items.push("state.json".into());
        }
        if dir.join("pending.json").is_file() {
            items.push("pending.json".into());
        }
        if dir.join("issue.json").is_file() {
            items.push("issue.json".into());
        }
    }
    if ws.join(".slot.env").is_file() {
        items.push(".slot.env".into());
    }
    if !terminal_note.is_empty() {
        items.push(terminal_note.to_owned());
    }
    items.join(", ")
}

pub(crate) fn format_post_write(
    o: &Options,
    ws: &Path,
    cause: &str,
    terminal_note: &str,
    phase: RetryPhase,
    remote: bool,
) -> String {
    // Only a restart gets here with this option, and it stops the worker before its first write.
    let note = if o.has("redispatch") {
        format!("previous worker stopped, {terminal_note}")
    } else {
        terminal_note.into()
    };
    let exists = describe_existing(ws, &note);
    if remote {
        let marker = match phase {
            RetryPhase::Redispatch => MARK_REDISPATCH,
            RetryPhase::Confirm => MARK_CONFIRM,
            RetryPhase::Inspect => MARK_INSPECT,
        };
        return format!("{cause}; exists: {exists}{marker}");
    }
    let retry = retry_command(o, Some(ws), phase, None, None);
    format!("{cause}; exists: {exists}; retry: {retry}")
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct StartMode {
    pub(crate) remote: bool,
    pub(crate) probe: bool,
}

fn repo_list() -> Result<Value, String> {
    let list = orca(&["repo", "list"])?;
    list["repos"]
        .as_array()
        .ok_or("unreadable Orca repositories")?;
    Ok(list)
}

pub(crate) fn preflight_start(
    o: &Options,
    ws: &Path,
    home: &Path,
    policy: &super::Policy,
    pin: &crate::launch::pin::Pin,
    reuse: bool,
    probe: bool,
) -> Result<(), String> {
    check_identity(ws)?;
    if !probe {
        super::confirm::root(home, o.tool(), policy)?;
    }
    super::command::check_op_path(&pin.release, &pin.binary)?;
    let records_dir = records(home);
    if !reuse {
        super::inbox::saved(&records_dir.join(format!("{}.run", o.name)))?;
    }
    repo_list()?;
    let active = known(ws, home, &o.name)?;
    if !reuse && (active.is_some() || (ws.exists() && !workspace::occupants(ws)?.is_empty())) {
        return Err("workspace already active".into());
    }
    Ok(())
}

pub(crate) fn stop(ws: &Path, home: &Path, name: &str, caller: Option<&str>) -> Result<(), String> {
    let closed = close(ws, home, name, caller)?;
    settle(ws, home, name, closed)
}

/// Whether a worker ran and its terminal is confirmed closed. A later step can still fail.
pub(crate) fn close(
    ws: &Path,
    home: &Path,
    name: &str,
    caller: Option<&str>,
) -> Result<bool, String> {
    let id = identity(ws)?;
    if id.exists() {
        let saved: Value = state::load(&id).map_err(|_| "invalid launch identity")?;
        if saved["workspace"] != json!(ws) || saved["task"] != name {
            return Err("foreign identity".into());
        }
    }
    let saved = known(ws, home, name)?;
    if caller.is_some() && caller != saved.as_deref() {
        return Err("calling terminal changed".into());
    }
    let Some(handle) = saved else {
        return Ok(false);
    };
    if caller.is_none() && std::env::var("ORCA_TERMINAL_HANDLE").ok().as_ref() == Some(&handle) {
        return Err("live or current terminal".into());
    }
    let closed = orca(&["terminal", "close", "--terminal", &handle])?;
    if closed["close"]["handle"] != handle || closed["close"]["ptyKilled"] != true {
        return Err("unconfirmed terminal stop".into());
    }
    Ok(true)
}

/// Waits until a closed terminal and its processes are gone, then ends the session record.
pub(crate) fn settle(ws: &Path, home: &Path, name: &str, closed: bool) -> Result<(), String> {
    if closed {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while known(ws, home, name)?.is_some() || !workspace::occupants(ws)?.is_empty() {
            if std::time::Instant::now() >= deadline {
                return Err("terminal closure not confirmed".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    if !workspace::occupants(ws)?.is_empty() {
        return Err(format!(
            "workspace still occupied by an agent. Find it with ikarus workspace occupants {}, end it, then repeat this command",
            safe_arg(&ws.to_string_lossy())
        ));
    }
    let id = identity(ws)?;
    if id.exists() {
        fs::remove_file(id).map_err(|_| "cannot invalidate session")?;
    }
    Ok(())
}

pub(crate) fn write(path: &Path, text: &str, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if path.symlink_metadata().is_ok_and(|m| {
        !m.is_file() || m.uid() != rustix::process::getuid().as_raw() || m.nlink() != 1
    }) {
        return Err("unsafe launch file".into());
    }
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
    tmp.write_all(text.as_bytes())
        .and_then(|_| {
            tmp.as_file()
                .set_permissions(fs::Permissions::from_mode(mode))
        })
        .map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn register(ws: &Path, directory: bool) -> Result<(), String> {
    let root = if directory {
        ws
    } else {
        ws.parent().unwrap().parent().unwrap()
    };
    let name = root.to_str().ok_or("invalid workspace path")?;
    let list = repo_list()?;
    let found = list["repos"]
        .as_array()
        .ok_or("unreadable Orca repositories")?
        .iter()
        .find(|r| r["path"] == name);
    if found.is_none() {
        let mut args = vec!["repo", "add", "--path", name];
        if directory {
            args.extend(["--kind", "folder"]);
        }
        orca(&args)?;
    }
    if !directory && found.is_none_or(|r| r["externalWorktreeVisibility"] != "show") {
        orca(&[
            "repo",
            "set",
            "--repo",
            &format!("path:{name}"),
            "--external-worktree-visibility",
            "show",
        ])?;
    }
    Ok(())
}

const CREATE_RETRY_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);

fn create_terminal_with<F>(
    ws: &Path,
    directory: bool,
    title: &str,
    command: &Path,
    window: std::time::Duration,
    sleep_step: std::time::Duration,
    mut call: F,
) -> Result<(String, u32), super::OrcaError>
where
    F: FnMut(&[&str], std::time::Duration) -> Result<Value, super::OrcaError>,
{
    use std::time::{Duration, Instant};
    // The window limits when a call may start. Each call keeps its full time.
    let deadline = Instant::now() + window;
    let selector = format!("path:{}", ws.display());
    let quoted = quote(&command.to_string_lossy());
    let mut retries = 0u32;
    loop {
        match call(
            &[
                "terminal",
                "create",
                "--worktree",
                &selector,
                "--title",
                title,
                "--command",
                &quoted,
            ],
            Duration::from_secs(30),
        ) {
            Ok(created) => {
                let handle = created["terminal"]["handle"]
                    .as_str()
                    .filter(|s| s.starts_with("term_"))
                    .ok_or(super::OrcaError::UnreadableReply)?;
                return Ok((handle.to_owned(), retries));
            }
            Err(super::OrcaError::Failed { code }) if code == "selector_not_found" => {
                retries = retries.saturating_add(1);
                if !directory && let Some(repo) = ws.parent().and_then(Path::parent) {
                    let _ = call(
                        &[
                            "worktree",
                            "list",
                            "--repo",
                            &format!("path:{}", repo.display()),
                        ],
                        Duration::from_secs(5),
                    );
                }
                std::thread::sleep(sleep_step);
                if Instant::now() >= deadline {
                    return Err(super::OrcaError::Failed { code });
                }
            }
            Err(err) => return Err(err),
        }
    }
}

fn create_terminal(
    ws: &Path,
    directory: bool,
    title: &str,
    command: &Path,
) -> Result<(String, u32), super::OrcaError> {
    create_terminal_with(
        ws,
        directory,
        title,
        command,
        CREATE_RETRY_WINDOW,
        std::time::Duration::from_millis(250),
        super::orca_raw,
    )
}

enum ObservedTerminal {
    Observed(Vec<String>),
    NoneObserved,
    Unknown,
}

// Never bind an unverified terminal handle into `.orca` or `pending.json` after a failed create:
// an unrelated terminal at the same workspace path could otherwise be closed by a later redispatch.
fn poll_created_terminal(ws: &Path, err: &super::OrcaError) -> ObservedTerminal {
    let attempts =
        if matches!(err, super::OrcaError::Unavailable) || err.code() == "selector_not_found" {
            1
        } else {
            4
        };
    for attempt in 0..attempts {
        match super::orca_raw(
            &["terminal", "list", "--limit", "1000"],
            std::time::Duration::from_secs(5),
        ) {
            Ok(list) => {
                if list["truncated"] != false {
                    return ObservedTerminal::Unknown;
                }
                let Some(rows) = list["terminals"].as_array() else {
                    return ObservedTerminal::Unknown;
                };
                let mut handles = Vec::new();
                for row in rows {
                    if row["worktreePath"] == json!(ws)
                        && let Some(id) = row["handle"].as_str().filter(|s| s.starts_with("term_"))
                    {
                        handles.push(super::sanitize_text(id, 128));
                    }
                }
                if !handles.is_empty() {
                    return ObservedTerminal::Observed(handles);
                }
            }
            Err(_) => return ObservedTerminal::Unknown,
        }
        if attempt + 1 < attempts {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
    ObservedTerminal::NoneObserved
}

pub(crate) fn start(
    o: &Options,
    s: &Value,
    settings: &Resolved,
    kickoff: &str,
    claim: Option<&Claim>,
    (login, policy): (&Path, super::Policy),
    (branches, mode): (Option<std::collections::BTreeSet<String>>, StartMode),
) -> Result<(Value, Value), String> {
    let StartMode { remote, probe } = mode;
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("missing HOME")?);
    let ws = Path::new(s["worktree"].as_str().ok_or("missing workspace")?);
    let wrap = |cause: String, terminal_note: &str, phase: RetryPhase| {
        if probe {
            cause
        } else {
            format_post_write(o, ws, &cause, terminal_note, phase, remote)
        }
    };
    let dir = workspace::location(ws)?;
    let path = identity(ws).map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?;
    check_identity(ws).map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?;
    let root = super::confirm::root(login, o.tool(), &policy)
        .map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?;
    let records = records(&home);
    let file = |ext: &str| records.join(format!("{}.{ext}", o.name));
    let pending = dir.join("pending.json");
    let mut start: Value;
    let mut create_retries = 0u32;
    if o.has("confirm") {
        let refuse = |cause: &str| wrap(cause.into(), "nothing to confirm", RetryPhase::Redispatch);
        start = state::load(&pending).map_err(|_| refuse("no pending launch"))?;
        let Some(open) = known(ws, &home, &o.name)? else {
            return Err(refuse("the launch has no open terminal"));
        };
        if start["workspace"] != json!(ws)
            || start["tool"] != o.tool()
            || start["terminal"] != json!(open)
        {
            return Err(refuse("pending launch mismatch"));
        }
    } else {
        register(ws, s["directory"] == true)
            .map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?;
        if known(ws, &home, &o.name)
            .map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?
            .is_some()
            || !workspace::occupants(ws)
                .map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?
                .is_empty()
        {
            return Err(wrap(
                "workspace already active".into(),
                "terminal or process already active",
                RetryPhase::Inspect,
            ));
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&records)
            .map_err(|_| {
                wrap(
                    "cannot create launcher storage".into(),
                    "no terminal started",
                    RetryPhase::Redispatch,
                )
            })?;
        let session = match o.get("resume") {
            Some(session) => session.to_owned(),
            None if o.tool() == "opencode" => {
                format!("ses_{}", super::confirm::uuid().replace('-', ""))
            }
            None => super::confirm::uuid(),
        };
        let line = super::command::script(o, policy, &home, s, settings, &file("md"), &session)
            .map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?;
        // Without a pending record no terminal of this workspace ever used the saved inbox. Only the
        // Python launcher wrote none, and its workspace keeps the inbox.
        let retire = !o.has("redispatch")
            || workspace::absent(&pending) && s["helper_sha256"].is_null()
            || taken(ws, &home, &o.name)
                .map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?;
        if retire && file("run").symlink_metadata().is_ok() {
            super::inbox::saved(&file("run"))
                .map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?;
            fs::remove_file(file("run")).map_err(|_| {
                wrap(
                    "cannot retire previous inbox".into(),
                    "no terminal started",
                    RetryPhase::Redispatch,
                )
            })?;
        }
        write(&file("md"), &format!("{kickoff}\n"), 0o600)
            .map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?;
        write(&file("command"), &line, 0o700)
            .map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?;
        if let Some(claim) = claim {
            claim
                .pending(ws, &o.plot, &file("md"))
                .map_err(|e| wrap(e, "no terminal started", RetryPhase::Redispatch))?;
        }
        start = json!({"workspace":ws,"task":o.name,"session":session,"tool":o.tool(),"kickoff_sha256":workspace::hash(kickoff.as_bytes()),"time":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()});
        if let Some(branches) = branches {
            if o.has("redispatch") {
                start["worker"] = json!(settings.roles["worker"]);
            }
            start["tier"] =
                crate::launch::tier::entry(o, &settings.roles["worker"], branches, &file("tier"));
        }
        state::save(&pending, &start).map_err(|_| {
            wrap(
                "cannot save pending launch".into(),
                "no terminal started",
                RetryPhase::Redispatch,
            )
        })?;
        let (handle, retries) =
            match create_terminal(ws, s["directory"] == true, &o.name, &file("command")) {
                Ok(created) => created,
                Err(err) => {
                    let cause = format!("orca terminal create failed ({})", err.code());
                    return Err(match poll_created_terminal(ws, &err) {
                        ObservedTerminal::Observed(handles) => {
                            let list = handles.join(", ");
                            wrap(
                                cause,
                                &format!("terminal {list} observed in Orca (not bound)"),
                                RetryPhase::Inspect,
                            )
                        }
                        ObservedTerminal::NoneObserved => wrap(
                            cause,
                            "no terminal observed in Orca",
                            RetryPhase::Redispatch,
                        ),
                        ObservedTerminal::Unknown => {
                            wrap(cause, "Orca terminal list unreadable", RetryPhase::Inspect)
                        }
                    });
                }
            };
        create_retries = retries;
        write(&file("orca"), &handle, 0o600).map_err(|e| {
            wrap(
                e,
                &format!("terminal {handle} created in Orca"),
                RetryPhase::Inspect,
            )
        })?;
        start["terminal"] = json!(handle);
        state::save(&pending, &start).map_err(|_| {
            wrap(
                "cannot bind terminal".into(),
                &format!("terminal {handle} created in Orca"),
                RetryPhase::Inspect,
            )
        })?;
    }
    let bound = start["terminal"]
        .as_str()
        .map(|h| format!("terminal {h} bound in pending.json"))
        .unwrap_or_else(|| "terminal bound".into());
    let text = fs::read_to_string(file("md"))
        .map_err(|_| wrap("missing kickoff".into(), &bound, RetryPhase::Confirm))?;
    let text = text.trim_end_matches('\n');
    if workspace::hash(text.as_bytes()) != start["kickoff_sha256"] {
        return Err(wrap("kickoff changed".into(), &bound, RetryPhase::Confirm));
    }
    // A replacement may differ from the last delivered worker until confirmation succeeds.
    let replacement = start
        .get("worker")
        .map(|w| crate::launch::input::saved_worker(o, settings, w))
        .transpose()
        .map_err(|e| wrap(e, &bound, RetryPhase::Confirm))?;
    let worker = replacement.as_ref().unwrap_or(&settings.roles["worker"]);
    // Only the launch that has just opened the tab may press Enter there.
    let unsent = (o.tool() == "opencode" && !o.has("confirm"))
        .then(|| super::unsent::Unsent::new(ws, &start, text))
        .flatten();
    let proof = super::confirm::wait(&root, ws, &start, text, &worker.model, o.wait()?, unsent)
        .map_err(|e| wrap(e, &bound, RetryPhase::Confirm))?;
    let confirmed_note = start["terminal"]
        .as_str()
        .map(|h| format!("terminal {h} confirmed"))
        .unwrap_or_else(|| "terminal confirmed".into());
    let mut identity = json!({"version":1,"state":"confirmed","task":o.name,"workspace":ws,"tool":o.tool(),"session_id":proof["session"]});
    if o.user_wait()
        && s["unattended"] != true
        && s["manager_run"].as_str().is_some_and(|s| !s.is_empty())
    {
        identity["manager_run"] = s["manager_run"].clone();
        identity["terminal"] = start["terminal"].clone();
    }
    state::save(&path, &identity).map_err(|_| {
        wrap(
            "cannot publish confirmed identity".into(),
            &confirmed_note,
            RetryPhase::Confirm,
        )
    })?;
    if let Some(entry) = start.get("tier") {
        crate::launch::tier::save(&file("tier"), entry, worker)
            .map_err(|e| wrap(e, &confirmed_note, RetryPhase::Confirm))?;
        if replacement.is_some() {
            let mut delivered = s.clone();
            delivered["worker"] = json!(worker);
            state::save(&dir.join("state.json"), &delivered).map_err(|_| {
                wrap(
                    "cannot persist delivered worker".into(),
                    &confirmed_note,
                    RetryPhase::Confirm,
                )
            })?;
        }
    }
    if let Some(claim) = claim {
        claim
            .confirm(ws, &proof)
            .map_err(|e| wrap(e, &confirmed_note, RetryPhase::Confirm))?;
    }
    let mut output = json!({"workspace":ws,"task":o.name,"tool":o.tool(),"session":proof["session"],"orca_session":proof["orca_session"],"terminal":start["terminal"],"release":s["release"],"pid":proof["pid"],"evidence":proof["evidence"],"confirmed":true});
    if create_retries > 0 {
        output["terminal_create_retries"] = json!(create_retries);
    }
    Ok((output, proof))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selector_not_found_stops_at_deadline_and_never_retries_other_errors() {
        let ws = Path::new("/tmp/repo/.worktrees/slopmeister-test");
        let cmd = Path::new("/tmp/test.command");
        // Only the second create call outlasts the window, so a slow host still gets two.
        let window = std::time::Duration::from_secs(2);
        let mut seen = Vec::new();
        let err = create_terminal_with(
            ws,
            false,
            "slopmeister-test",
            cmd,
            window,
            std::time::Duration::from_millis(15),
            |args, timeout| {
                let call = format!("{} {}", args[0], args[1]);
                if args[0] == "terminal" && seen.contains(&call) {
                    std::thread::sleep(window);
                }
                seen.push(call);
                if args[0] == "terminal" {
                    assert_eq!(timeout, std::time::Duration::from_secs(30));
                }
                if args[0] == "worktree" {
                    Ok(json!({"worktrees": []}))
                } else {
                    Err(super::super::OrcaError::Failed {
                        code: "selector_not_found".into(),
                    })
                }
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), "selector_not_found");
        assert_eq!(
            seen.iter().filter(|s| *s == "terminal create").count(),
            2,
            "{seen:?}"
        );
        assert!(
            seen.iter().filter(|s| *s == "worktree list").count() >= 1,
            "{seen:?}"
        );

        // Non-selector_not_found errors must never retry.
        for non_retryable in [
            super::super::OrcaError::Timeout,
            super::super::OrcaError::Unavailable,
            super::super::OrcaError::UnreadableReply,
            super::super::OrcaError::Failed {
                code: "execution_failed".into(),
            },
        ] {
            let mut calls = 0;
            let got = create_terminal_with(
                ws,
                false,
                "slopmeister-test",
                cmd,
                std::time::Duration::from_secs(5),
                std::time::Duration::from_millis(10),
                |_, _| {
                    calls += 1;
                    Err(non_retryable.clone())
                },
            )
            .unwrap_err();
            assert_eq!(got, non_retryable);
            assert_eq!(calls, 1, "must not retry {non_retryable:?}");
        }
    }

    #[test]
    fn a_new_opencode_worker_names_its_model() {
        for (tool, model) in [("opencode", " --model <provider/model>"), ("codex", "")] {
            let opts = Options {
                repo: None,
                plot: "shop".into(),
                name: "shop-old".into(),
                slot: false,
                flags: [("tool".into(), vec![tool.into()])].into(),
                native: vec![],
            };
            assert_eq!(
                new_worker(&opts, Some(Path::new("/tmp/repo")), &serde_json::json!({})),
                format!(
                    "ikarus launch /tmp/repo shop shop-<new-name> --tool {tool}{model} < <kickoff-file>"
                )
            );
        }
    }

    #[test]
    fn retry_command_preserves_claude_resume_without_stdin_placeholder() {
        let mut flags = std::collections::BTreeMap::new();
        flags.insert("redispatch".into(), vec![]);
        flags.insert("tool".into(), vec!["claude".into()]);
        flags.insert(
            "resume".into(),
            vec!["00000000-0000-4000-8000-000000000001".into()],
        );
        let opts = Options {
            repo: Some("/tmp/repo".into()),
            plot: "slopmeister".into(),
            name: "slopmeister-resume".into(),
            slot: false,
            flags,
            native: vec![],
        };
        let cmd = retry_command(&opts, None, RetryPhase::Redispatch, None, None);
        assert_eq!(
            cmd,
            "ikarus launch /tmp/repo slopmeister slopmeister-resume --redispatch --tool claude --resume 00000000-0000-4000-8000-000000000001"
        );
        assert!(!cmd.contains("<kickoff-file>"));

        // The remote worker knows its saved tool, and a default from this side can be the wrong one.
        let mut saved = opts;
        saved.flags.remove("tool");
        let cmd = retry_command(&saved, None, RetryPhase::Redispatch, Some("sample"), None);
        assert!(!cmd.contains("--tool"), "{cmd}");
        assert!(!cmd.contains("--allow-shipping"), "{cmd}");
        saved.flags.insert("allow-shipping".into(), vec![]);
        let cmd = retry_command(&saved, None, RetryPhase::Redispatch, None, None);
        assert!(cmd.contains(" --tool claude --allow-shipping "), "{cmd}");
        // The new client is not saved before the re-pin, so the command must not name it.
        saved.flags.insert("tool".into(), vec!["codex".into()]);
        saved.flags.insert("repin".into(), vec![]);
        let cmd = retry_command(&saved, None, RetryPhase::Redispatch, None, None);
        assert!(!cmd.contains("--tool"), "{cmd}");
        saved.flags.insert("proof-for".into(), vec!["owner".into()]);
        let cmd = retry_command(&saved, None, RetryPhase::Redispatch, None, None);
        assert!(cmd.contains("fresh proof launch"), "{cmd}");
    }

    #[test]
    fn a_new_worker_keeps_the_kind_of_the_saved_one() {
        let opts = Options {
            repo: None,
            plot: "shop".into(),
            name: "shop-1".into(),
            slot: false,
            flags: [("tool".to_owned(), vec!["codex".to_owned()])].into(),
            native: vec![],
        };
        let repo = Some(Path::new("/tmp/my shop"));
        let start = "'/tmp/my shop' shop shop-<new-name> --tool codex";
        for (repo, saved, want) in [
            (repo, json!({}), format!("ikarus launch {start}")),
            (
                None,
                json!({"manager_run":""}),
                "ikarus launch shop shop-<new-name> --directory --tool codex".into(),
            ),
            (
                repo,
                json!({"allocation":".slot.env","manager_run":"bot:sample"}),
                format!("ikarus slot up {start} --managed-by bot:sample"),
            ),
            (
                repo,
                json!({"proof_owner":{"name":"shop-owner"}}),
                format!("ikarus launch {start} --proof-for shop-owner"),
            ),
            (
                repo,
                json!({"weekly_update":true}),
                format!("ikarus launch {start} --weekly-update"),
            ),
        ] {
            assert_eq!(
                new_worker(&opts, repo, &saved),
                format!("{want} < <kickoff-file>")
            );
        }
    }
}
