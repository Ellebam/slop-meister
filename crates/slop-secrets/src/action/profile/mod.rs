mod provider;
pub(crate) use provider::{execute, private_folder, serve};

use super::transport::{self, Result};
use crate::{approval::origin, op, tier};
use regex::Regex;
use serde_json::Value;
use slop_core::api::{hex, paths::Paths, release::Digest, state};
use std::{
    env,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};

static ISSUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9_]{0,106}-[1-9][0-9]{0,15}$").unwrap());
static ORIGIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://[A-Za-z0-9.-]+(?::([0-9]+))?(?:/[A-Za-z0-9_-]+)*/?$").unwrap()
});

pub(super) const BAD: &str = "CONFIG_INVALID: invalid service action configuration";
pub(super) const INVALID: &str = "ARGUMENTS_NOT_SUPPORTED";
pub(super) const FAILED: &str = "ACTION_FAILED";
pub(super) fn field<'a>(data: &'a Value, k: &str) -> Result<&'a str> {
    data[k]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 2048 && !v.contains(char::is_control))
        .ok_or("CONFIG_INVALID: missing or invalid profile field")
}
pub(super) fn number(s: &str) -> bool {
    !s.is_empty() && s.len() <= 20 && !s.starts_with('0') && s.bytes().all(|c| c.is_ascii_digit())
}
pub(super) fn issue(s: &str) -> bool {
    ISSUE.is_match(s)
}

fn validate(data: &Value, action: &str) -> Result<()> {
    let keys = data
        .as_object()
        .ok_or("CONFIG_INVALID: profile is not a JSON object")?;
    let asc = action == "asc-read";
    let cert = keys.contains_key("certificate_document");
    let mut required = vec![
        "plot",
        "action",
        "vault_id",
        "vault_name",
        "account_id",
        "token_file",
    ];
    if asc {
        required.extend(["key_ref", "key_id_ref", "issuer_ref", "app_id"]);
    } else {
        required.extend(["origin", "expected_user", "pat_ref"]);
        if cert {
            required.extend(["certificate_document", "password_ref"])
        }
        if keys.contains_key("server_ca") {
            required.push("server_ca")
        }
        if action == "jira-read" && keys.contains_key("backlog_jql") {
            required.push("backlog_jql")
        }
    }
    for k in &required {
        field(data, k)?;
    }
    if action.ends_with("-write") {
        required.push("native")
    }
    if data["action"] != action
        || keys.len() != required.len()
        || keys.keys().any(|k| !required.contains(&k.as_str()))
    {
        return Err("CONFIG_INVALID: profile keys do not match action schema");
    }
    for k in ["account_id", "vault_id"] {
        let id = field(data, k)?;
        if id.len() != 26 || !id.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err("CONFIG_INVALID: invalid account_id or vault_id");
        }
    }
    if !Path::new(field(data, "token_file")?).is_absolute() {
        return Err("CONFIG_INVALID: token_file must be an absolute path");
    }
    for key in ["vault_name", "certificate_document"] {
        if let Some(s) = data[key].as_str()
            && (s.starts_with('-') || s.contains('/'))
        {
            return Err("CONFIG_INVALID: invalid vault_name or certificate_document");
        }
    }
    for key in required.iter().filter(|s| s.ends_with("_ref")) {
        let r = field(data, key)?
            .strip_prefix("op://")
            .ok_or("CONFIG_INVALID: invalid 1Password reference")?;
        let parts = r.split('/').collect::<Vec<_>>();
        if parts.len() != 3
            || parts.iter().any(|s| s.is_empty() || s.contains(['?', '#']))
            || (data["vault_name"] != parts[0] && data["vault_id"] != parts[0])
            || (*key == "password_ref" && data["certificate_document"] != parts[1])
        {
            return Err("CONFIG_INVALID: invalid 1Password reference");
        }
    }
    if asc {
        return number(field(data, "app_id")?)
            .then_some(())
            .ok_or("CONFIG_INVALID: invalid app_id");
    }
    let addr = field(data, "origin")?;
    let groups = ORIGIN
        .captures(addr)
        .ok_or("CONFIG_INVALID: invalid origin URL")?;
    if groups
        .get(1)
        .is_some_and(|s| s.as_str().parse::<u16>().unwrap_or(0) == 0)
    {
        return Err("CONFIG_INVALID: invalid origin URL");
    }
    transport::check_ca(data["server_ca"].as_str().map(Path::new), cert)
        .map_err(|_| "CONFIG_INVALID: invalid server_ca")
}

pub(crate) fn state_file(ws: &Path) -> Result<PathBuf> {
    let dot = ws.join(".git");
    let root = match dot.symlink_metadata() {
        Ok(m) if m.is_dir() => dot.join("slopmeister-config"),
        Ok(m) if m.is_file() && m.len() < 4096 => {
            let git = fs::read_to_string(dot)
                .map_err(|_| "CONFIG_INVALID: session .git pointer unreadable")?;
            let dir = Path::new(
                git.trim_end()
                    .strip_prefix("gitdir: ")
                    .ok_or("CONFIG_INVALID: session .git pointer invalid")?,
            );
            if dir.is_absolute() {
                dir.join("slopmeister-config")
            } else {
                // Git writes a relative pointer with `worktree.useRelativePaths`.
                ws.join(dir)
                    .canonicalize()
                    .map_err(|_| "CONFIG_INVALID: session .git pointer invalid")?
                    .join("slopmeister-config")
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ws.join(".slopmeister-config"),
        _ => return Err("CONFIG_INVALID: session state path is unsafe"),
    };
    if root
        .canonicalize()
        .map_err(|_| "CONFIG_INVALID: session state directory missing")?
        != root
    {
        return Err("CONFIG_INVALID: session state directory is not canonical");
    }
    Ok(root.join("state.json"))
}

fn enabled() -> Result<()> {
    if !op::enabled("service_actions") || !op::enabled("onepassword") {
        return Err("service_actions or onepassword is disabled");
    }
    Ok(())
}

fn pinned_release(expected: &str) -> Option<(PathBuf, File)> {
    const MAX_BINARY: u64 = 128 * 1024 * 1024;
    let digest = Digest::try_from(expected.to_owned()).ok()?;
    let home = tier::home().ok()?;
    let path = Paths::new(&home).ok()?.release(&digest);
    if path.canonicalize().ok().as_deref() != Some(path.as_path()) {
        return None;
    }
    let parent = path.parent()?;
    let uid = rustix::process::getuid().as_raw();
    // Verify every ancestor up to $HOME is owned by this user and not group/other writable.
    let mut cursor = Some(parent);
    let mut reached_home = false;
    while let Some(dir) = cursor {
        let meta = dir.symlink_metadata().ok()?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o022 != 0 {
            return None;
        }
        if dir == parent && meta.mode() & 0o7777 != 0o700 {
            return None;
        }
        if dir == home {
            reached_home = true;
            break;
        }
        cursor = dir.parent();
    }
    if !reached_home {
        return None;
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(
            (rustix::fs::OFlags::NOFOLLOW
                | rustix::fs::OFlags::NONBLOCK
                | rustix::fs::OFlags::NOCTTY)
                .bits() as i32,
        )
        .open(&path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != uid
        || meta.mode() & 0o7777 != 0o755
        || meta.len() == 0
        || meta.len() > MAX_BINARY
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    (&mut file)
        .take(MAX_BINARY + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_BINARY || hex::sha256(&bytes) != digest.as_str()
    {
        return None;
    }
    drop(bytes);
    Some((path, file))
}

pub(crate) fn load_read<'a>(action: &str, argv: &'a [OsString]) -> Result<(Value, &'a [OsString])> {
    enabled()?;
    if env::var_os(origin::WORKSPACE).is_none()
        && let Some(bot) = op::bot::installed()?
    {
        let plots = bot["actions"][action]
            .as_object()
            .ok_or("CONFIG_INVALID: action not configured for bot")?;
        let (plot, args) = match argv {
            [flag, name, rest @ ..] if flag == "--plot" => (name.to_str().ok_or(INVALID)?, rest),
            [flag] if flag == "--plot" => return Err(INVALID),
            _ if plots.len() == 1 => (plots.keys().next().unwrap().as_str(), argv),
            _ => return Err("PLOT_REQUIRED: specify --plot before the lookup"),
        };
        if args.iter().any(|a| a == "--plot") {
            return Err(INVALID);
        }
        let data = plots
            .get(plot)
            .ok_or("CONFIG_INVALID: unknown planet for bot action")?;
        if data["plot"] != plot {
            return Err("CONFIG_INVALID: bot profile planet mismatch");
        }
        validate(data, action)?;
        return Ok((data.clone(), args));
    }
    let id = origin::identity_wait(|| false)?;
    Ok((
        worker_for(&id.workspace, &id.task, &id.tool, action, true)?,
        argv,
    ))
}

pub(crate) fn load_for(id: &origin::Identity, action: &str) -> Result<Value> {
    enabled()?;
    worker_for(&id.workspace, &id.task, &id.tool, action, false)
}

pub(crate) fn load_startup(action: &str) -> Result<(PathBuf, String, Value)> {
    enabled()?;
    let ws = origin::workspace()?;
    let state: Value = state::load(&state_file(&ws)?)
        .map_err(|_| "CONFIG_INVALID: session state.json is missing or invalid")?;
    let tool = state["tool"]
        .as_str()
        .filter(|t| matches!(*t, "codex" | "claude" | "agy"))
        .ok_or("CONFIG_INVALID: unsupported tool for worker action")?;
    let task = ws
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(origin::WRONG_WORKSPACE)?;
    let data = worker_with_state(&ws, task, tool, action, &state, false)?;
    Ok((ws, tool.to_owned(), data))
}

pub(super) fn action_config_rel(tool: &str, action: &str) -> Result<String> {
    match tool {
        "claude" | "codex" => Ok(format!(".{tool}/service-actions/{action}/config.json")),
        "agy" => Ok(format!(".agents/service-actions/agy/{action}/config.json")),
        _ => Err("CONFIG_INVALID: unsupported tool for worker action"),
    }
}

pub(super) fn verified_file(ws: &Path, state: &Value, name: &str, mode: u32) -> Result<Vec<u8>> {
    // One short text per failed command, so the leaked bytes stay few.
    let bad = |why: &str| -> &'static str {
        format!("CONFIG_INVALID: worker action file {name} {why}").leak()
    };
    let path = ws.join(name);
    let meta = path.symlink_metadata().map_err(|_| bad("is missing"))?;
    if path.canonicalize().map_err(|_| bad("is not canonical"))? != path
        || meta.nlink() != 1
        || meta.mode() & 0o7777 != mode
        || !meta.is_file()
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.len() > tier::LIMIT
    {
        return Err(bad("has unsafe permissions or metadata"));
    }
    let bytes = fs::read(path).map_err(|_| bad("is unreadable"))?;
    if state["files"][name] != serde_json::json!([hash(&bytes), mode]) {
        return Err(bad("digest mismatch"));
    }
    Ok(bytes)
}

fn worker_for(ws: &Path, task: &str, tool: &str, action: &str, reexec: bool) -> Result<Value> {
    if !matches!(tool, "codex" | "claude" | "agy") {
        return Err("CONFIG_INVALID: unsupported tool for worker action");
    }
    let state: Value = state::load(&state_file(ws)?)
        .map_err(|_| "CONFIG_INVALID: session state.json is missing or invalid")?;
    worker_with_state(ws, task, tool, action, &state, reexec)
}

fn worker_with_state(
    ws: &Path,
    task: &str,
    tool: &str,
    action: &str,
    state: &Value,
    reexec: bool,
) -> Result<Value> {
    let selected = state["service_actions"]
        .as_array()
        .ok_or("CONFIG_INVALID: session state missing service_actions")?;
    if state["worktree"]
        != ws
            .to_str()
            .ok_or("CONFIG_INVALID: non-UTF-8 workspace path")?
    {
        return Err(origin::WRONG_WORKSPACE);
    }
    if state["task"] != task
        || state["run"] != "worker"
        || state.get("tool").is_some_and(|t| t != tool)
    {
        return Err("CONFIG_INVALID: session state does not match worker identity");
    }
    if !selected.iter().any(|a| a == action) {
        return Err("CONFIG_INVALID: action not enabled for this session");
    }
    let exe = env::current_exe().map_err(|_| "CONFIG_INVALID: cannot locate current binary")?;
    let current = Digest::of(&exe).map_err(|_| "CONFIG_INVALID: cannot hash current binary")?;
    if state["release"] != current.as_str() {
        // Keep the session release pin: after `ikarus update`, PATH resolves to the new release,
        // so transparently re-exec the verified binary recorded in state.json for read actions.
        if reexec
            && let Some(expected) = state["release"].as_str()
            && let Some((pinned, file)) = pinned_release(expected)
        {
            #[cfg(target_os = "linux")]
            {
                use std::os::unix::io::AsRawFd;
                let fd_path = format!("/proc/self/fd/{}", file.as_raw_fd());
                let _ = Command::new(fd_path)
                    .arg0(&pinned)
                    .args(env::args_os().skip(1))
                    .exec();
                drop(file);
            }
            #[cfg(not(target_os = "linux"))]
            {
                drop(file);
                let _ = Command::new(&pinned).args(env::args_os().skip(1)).exec();
            }
        }
        return Err("CONFIG_INVALID: launch release changed; relaunch with --redispatch --upgrade");
    }
    let name = action_config_rel(tool, action)?;
    let bytes = verified_file(ws, state, &name, 0o400)?;
    let data: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "CONFIG_INVALID: worker action config.json is invalid JSON")?;
    if data["plot"] != state["plot"] {
        return Err("CONFIG_INVALID: worker action planet mismatch");
    }
    validate(&data, action)?;
    Ok(data)
}

pub(super) fn hash(bytes: &[u8]) -> String {
    hex::sha256(bytes)
}

#[test]
fn profiles_are_closed_and_scoped() {
    let mut data = serde_json::json!({"action":"jira-read","plot":"demo","account_id":"a".repeat(26),
        "vault_id":"b".repeat(26),"vault_name":"Example","origin":"https://example.invalid/app",
        "expected_user":"reader","pat_ref":"op://Example/Item/field","token_file":"/example"});
    assert!(validate(&data, "jira-read").is_ok());
    for (key, value, detail) in [
        ("origin", "http://example.invalid", "origin"),
        ("origin", "https://example.invalid/../bad", "origin"),
        ("pat_ref", "op://Other/Item/field", "1Password reference"),
        ("password_ref", "op://Example/Item/password", "schema"),
    ] {
        let mut bad = data.clone();
        bad[key] = value.into();
        let err = validate(&bad, "jira-read").unwrap_err();
        assert!(
            err.starts_with("CONFIG_INVALID:") && err.contains(detail),
            "{err}"
        );
    }
    data["action"] = "jira-write".into();
    let err = validate(&data, "jira-read").unwrap_err();
    assert!(
        err.starts_with("CONFIG_INVALID:") && err.contains("schema"),
        "{err}"
    );
}
