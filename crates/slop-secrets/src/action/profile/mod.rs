mod provider;
pub(crate) use provider::{execute, serve};

use super::transport::{self, Result};
use crate::{approval::origin, op, tier};
use regex::Regex;
use serde_json::Value;
use slop_core::api::{hex, release::Digest, state};
use std::{
    env,
    ffi::OsString,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::LazyLock,
};

static ISSUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9_]{0,106}-[1-9][0-9]{0,15}$").unwrap());
static ORIGIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://[A-Za-z0-9.-]+(?::([0-9]+))?(?:/[A-Za-z0-9_-]+)*/?$").unwrap()
});

pub(super) const BAD: &str = "CONFIG_INVALID";
pub(super) const INVALID: &str = "ARGUMENTS_NOT_SUPPORTED";
pub(super) const FAILED: &str = "ACTION_FAILED";
pub(super) fn field<'a>(data: &'a Value, k: &str) -> Result<&'a str> {
    data[k]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 2048 && !v.contains(char::is_control))
        .ok_or(BAD)
}
pub(super) fn number(s: &str) -> bool {
    !s.is_empty() && s.len() <= 20 && !s.starts_with('0') && s.bytes().all(|c| c.is_ascii_digit())
}
pub(super) fn issue(s: &str) -> bool {
    ISSUE.is_match(s)
}

fn validate(data: &Value, action: &str) -> Result<()> {
    let keys = data.as_object().ok_or(BAD)?;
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
        return Err(BAD);
    }
    for k in ["account_id", "vault_id"] {
        let id = field(data, k)?;
        if id.len() != 26 || !id.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err(BAD);
        }
    }
    if !Path::new(field(data, "token_file")?).is_absolute() {
        return Err(BAD);
    }
    for key in ["vault_name", "certificate_document"] {
        if let Some(s) = data[key].as_str()
            && (s.starts_with('-') || s.contains('/'))
        {
            return Err(BAD);
        }
    }
    for key in required.iter().filter(|s| s.ends_with("_ref")) {
        let r = field(data, key)?.strip_prefix("op://").ok_or(BAD)?;
        let parts = r.split('/').collect::<Vec<_>>();
        if parts.len() != 3
            || parts.iter().any(|s| s.is_empty() || s.contains(['?', '#']))
            || (data["vault_name"] != parts[0] && data["vault_id"] != parts[0])
            || (*key == "password_ref" && data["certificate_document"] != parts[1])
        {
            return Err(BAD);
        }
    }
    if asc {
        return number(field(data, "app_id")?).then_some(()).ok_or(BAD);
    }
    let addr = field(data, "origin")?;
    let groups = ORIGIN.captures(addr).ok_or(BAD)?;
    if groups
        .get(1)
        .is_some_and(|s| s.as_str().parse::<u16>().unwrap_or(0) == 0)
    {
        return Err(BAD);
    }
    transport::check_ca(data["server_ca"].as_str().map(Path::new), cert)
}
fn state_file(ws: &Path) -> Result<PathBuf> {
    let dot = ws.join(".git");
    let root = match dot.symlink_metadata() {
        Ok(m) if m.is_dir() => dot.join("slopmeister-config"),
        Ok(m) if m.is_file() && m.len() < 4096 => {
            let git = fs::read_to_string(dot).map_err(|_| BAD)?;
            let dir = Path::new(git.trim_end().strip_prefix("gitdir: ").ok_or(BAD)?);
            if !dir.is_absolute() {
                return Err(BAD);
            }
            dir.join("slopmeister-config")
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ws.join(".slopmeister-config"),
        _ => return Err(BAD),
    };
    if root.canonicalize().map_err(|_| BAD)? != root {
        return Err(BAD);
    }
    Ok(root.join("state.json"))
}
fn enabled() -> Result<()> {
    if !op::enabled("service_actions") || !op::enabled("onepassword") {
        return Err("service_actions or onepassword is disabled");
    }
    Ok(())
}

pub(crate) fn load_read<'a>(action: &str, argv: &'a [OsString]) -> Result<(Value, &'a [OsString])> {
    enabled()?;
    if env::var_os(origin::WORKSPACE).is_none()
        && let Some(bot) = op::bot::installed()?
    {
        let plots = bot["actions"][action].as_object().ok_or(BAD)?;
        let (plot, args) = match argv {
            [flag, name, rest @ ..] if flag == "--plot" => (name.to_str().ok_or(INVALID)?, rest),
            [flag] if flag == "--plot" => return Err(INVALID),
            _ if plots.len() == 1 => (plots.keys().next().unwrap().as_str(), argv),
            _ => return Err("PLOT_REQUIRED: specify --plot before the lookup"),
        };
        if args.iter().any(|a| a == "--plot") {
            return Err(INVALID);
        }
        let data = plots.get(plot).ok_or(BAD)?;
        if data["plot"] != plot {
            return Err(BAD);
        }
        validate(data, action)?;
        return Ok((data.clone(), args));
    }
    let id = origin::identity_wait(|| false)?;
    Ok((worker_for(&id.workspace, &id.task, &id.tool, action)?, argv))
}

pub(crate) fn load_for(id: &origin::Identity, action: &str) -> Result<Value> {
    enabled()?;
    worker_for(&id.workspace, &id.task, &id.tool, action)
}

pub(crate) fn load_startup(action: &str) -> Result<(PathBuf, String, Value)> {
    enabled()?;
    let ws = origin::check_startup()?;
    let state: Value = state::load(&state_file(&ws)?).map_err(|_| BAD)?;
    let tool = state["tool"]
        .as_str()
        .filter(|t| matches!(*t, "codex" | "claude"))
        .ok_or(BAD)?;
    let task = ws
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(origin::WRONG_WORKSPACE)?;
    let data = worker_with_state(&ws, task, tool, action, &state)?;
    Ok((ws, tool.to_owned(), data))
}

fn worker_for(ws: &Path, task: &str, tool: &str, action: &str) -> Result<Value> {
    if !matches!(tool, "codex" | "claude") {
        return Err(BAD);
    }
    let state: Value = state::load(&state_file(ws)?).map_err(|_| BAD)?;
    worker_with_state(ws, task, tool, action, &state)
}

fn worker_with_state(
    ws: &Path,
    task: &str,
    tool: &str,
    action: &str,
    state: &Value,
) -> Result<Value> {
    let selected = state["service_actions"].as_array().ok_or(BAD)?;
    if state["worktree"] != ws.to_str().ok_or(BAD)? {
        return Err(origin::WRONG_WORKSPACE);
    }
    if state["task"] != task
        || state["run"] != "worker"
        || !selected.iter().any(|a| a == action)
        || state.get("tool").is_some_and(|t| t != tool)
    {
        return Err(BAD);
    }
    let exe = env::current_exe().map_err(|_| BAD)?;
    if state["release"] != Digest::of(&exe).map_err(|_| BAD)?.as_str() {
        return Err(BAD);
    }
    let name = format!(".{tool}/service-actions/{action}/config.json");
    let path = ws.join(&name);
    let meta = path.symlink_metadata().map_err(|_| BAD)?;
    if path.canonicalize().map_err(|_| BAD)? != path
        || meta.nlink() != 1
        || meta.mode() & 0o7777 != 0o400
        || !meta.is_file()
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.len() > tier::LIMIT
    {
        return Err(BAD);
    }
    let bytes = fs::read(path).map_err(|_| BAD)?;
    if state["files"][&name] != serde_json::json!([hash(&bytes), 0o400]) {
        return Err(BAD);
    }
    let data: Value = serde_json::from_slice(&bytes).map_err(|_| BAD)?;
    if data["plot"] != state["plot"] {
        return Err(BAD);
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
    for (key, value) in [
        ("origin", "http://example.invalid"),
        ("origin", "https://example.invalid/../bad"),
        ("pat_ref", "op://Other/Item/field"),
        ("password_ref", "op://Example/Item/password"),
    ] {
        let mut bad = data.clone();
        bad[key] = value.into();
        assert_eq!(validate(&bad, "jira-read"), Err(BAD));
    }
    data["action"] = "jira-write".into();
    assert_eq!(validate(&data, "jira-read"), Err(BAD));
}
