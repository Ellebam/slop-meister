#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod os;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod os;

use super::{
    profile::{self, INVALID, field},
    transport::Result,
    write,
};
use crate::approval::{self, origin};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, Read, Write},
    path::Path,
    sync::mpsc,
};
pub(crate) const DENIED: &str = "NATIVE_APPROVAL_REQUIRED";
pub(super) const PEER_NOT_SOCKET: &str =
    "ACTION_FAILED: supervisor peer socket check failed: not a socket";
pub(super) const PEER_DISCONNECTED: &str =
    "ACTION_FAILED: supervisor peer socket check failed: peer disconnected";
pub(super) const PEER_PERMISSION_DENIED: &str =
    "ACTION_FAILED: supervisor peer socket check failed: permission denied";
pub(super) const PEER_INVALID_PID: &str =
    "ACTION_FAILED: supervisor peer socket check failed: invalid peer pid";
pub(super) const PEER_FAILED: &str = "ACTION_FAILED: supervisor peer socket check failed";

pub(super) fn supervisor_action(argv: &[String]) -> Result<String> {
    let offset = if argv.get(1).map(String::as_str) == Some("--json") {
        2
    } else {
        1
    };
    if argv.len() < offset + 2
        || argv[offset] != "action"
        || !matches!(
            argv[offset + 1].as_str(),
            "jira-read" | "confluence-read" | "asc-read" | "jira-write" | "confluence-write"
        )
    {
        return Err(DENIED);
    }
    Ok(argv[offset + 1].clone())
}

pub(crate) fn supervisor() -> Result<String> {
    let peer = os::peer()?;
    let (binary, argv) =
        os::process(peer).map_err(|_| "ACTION_FAILED: supervisor process lookup failed")?;
    let current = env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|_| "ACTION_FAILED: supervisor binary mismatch")?;
    let caller_bin = binary
        .canonicalize()
        .map_err(|_| "ACTION_FAILED: supervisor binary mismatch")?;
    if caller_bin != current {
        return Err("ACTION_FAILED: supervisor binary mismatch");
    }
    supervisor_action(&argv).map_err(|_| "ACTION_FAILED: supervisor argv mismatch")
}

fn parent() -> Result<i32> {
    rustix::process::getppid()
        .map(|p| p.as_raw_nonzero().get())
        .ok_or(DENIED)
}
fn options<'a>(args: &'a [String], long: &str, short: &str) -> Vec<&'a str> {
    let mut values = vec![];
    for (i, s) in args.iter().take_while(|s| *s != "--").enumerate() {
        if s == long || s == short {
            values.push(args.get(i + 1).map_or("", String::as_str))
        } else if let Some(v) = s.strip_prefix(&format!("{long}=")) {
            values.push(v)
        } else if !short.is_empty()
            && let Some(v) = s.strip_prefix(short)
        {
            values.push(v.trim_start_matches('='))
        }
    }
    values
}
fn agy_args_pinned(args: &[String], settings_path: &str) -> Result<()> {
    let mut no_server = false;
    let mut settings = false;
    let mut model = false;
    let mut interactive = false;
    let mut i = 1;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--no-server" {
            if no_server {
                return Err(DENIED);
            }
            no_server = true;
            i += 1;
        } else if arg == "--settings" {
            if settings || args.get(i + 1).map(String::as_str) != Some(settings_path) {
                return Err(DENIED);
            }
            settings = true;
            i += 2;
        } else if let Some(v) = arg.strip_prefix("--settings=") {
            if settings || v != settings_path {
                return Err(DENIED);
            }
            settings = true;
            i += 1;
        } else if arg == "--model" {
            if model || args.get(i + 1).is_none_or(String::is_empty) {
                return Err(DENIED);
            }
            model = true;
            i += 2;
        } else if let Some(v) = arg.strip_prefix("--model=") {
            if model || v.is_empty() {
                return Err(DENIED);
            }
            model = true;
            i += 1;
        } else if arg == "-i" || arg == "--prompt-interactive" {
            if interactive || args.get(i + 1).is_none() {
                return Err(DENIED);
            }
            interactive = true;
            i += 2;
        } else if arg.starts_with("--prompt-interactive=") {
            if interactive {
                return Err(DENIED);
            }
            interactive = true;
            i += 1;
        } else {
            return Err(DENIED);
        }
    }
    (no_server && settings).then_some(()).ok_or(DENIED)
}

fn pinned(args: &[String], ws: &Path, action: &str, tool: &str) -> Result<()> {
    let alias = action.replace('-', "_");
    let exe = env::current_exe().map_err(|_| DENIED)?;
    let wanted = json!(["action", action, "--native"]);
    if tool == "claude" {
        let file = ws.join(".claude/service-actions/mcp.json");
        let config: Value =
            serde_json::from_slice(&fs::read(&file).map_err(|_| DENIED)?).map_err(|_| DENIED)?;
        let server = &config["mcpServers"][&alias];
        let skip = args
            .iter()
            .take_while(|s| *s != "--")
            .any(|s| s == "--dangerously-skip-permissions");
        let mode = options(args, "--permission-mode", "");
        if server["command"] != exe.to_str().ok_or(DENIED)?
            || server["args"] != wanted
            || options(args, "--settings", "")
                != [ws
                    .join(".claude/access-settings.json")
                    .to_str()
                    .ok_or(DENIED)?]
            || options(args, "--mcp-config", "") != [file.to_str().ok_or(DENIED)?]
            || !(if skip {
                mode.is_empty()
            } else {
                mode == ["auto"] || mode == ["bypassPermissions"]
            })
        {
            return Err(DENIED);
        }
    } else if tool == "codex" {
        if !options(args, "--profile", "-p").is_empty()
            || !options(args, "--ask-for-approval", "-a").is_empty()
            || args
                .iter()
                .any(|a| a.split('=').next() == Some("--worktree"))
        {
            return Err(DENIED);
        }
        let raw = fs::read_to_string(ws.join(".codex/config.toml")).map_err(|_| DENIED)?;
        let config: toml::Table = raw.parse().map_err(|_| DENIED)?;
        let server = config
            .get("mcp_servers")
            .and_then(|v| v.get(&alias))
            .ok_or(DENIED)?;
        let mut pinned = false;
        for option in options(args, "--config", "-c") {
            let (key, value) = option.split_once('=').ok_or(DENIED)?;
            let key = key.trim();
            let top = key.split('.').next().ok_or(DENIED)?;
            if key.contains(char::is_whitespace) || key.is_empty() {
                return Err(DENIED);
            }
            if key.contains(['"', '\'']) || matches!(top, "projects" | "profiles" | "auto_review") {
                return Err(DENIED);
            }
            if top == "mcp_servers" {
                let name = key.strip_prefix("mcp_servers.").ok_or(DENIED)?;
                let table: toml::Table = format!("pin={value}").parse().map_err(|_| DENIED)?;
                if table.len() != 1
                    || !matches!(name, "jira_write" | "confluence_write")
                    || table.get("pin") != config["mcp_servers"].get(name)
                {
                    return Err(DENIED);
                }
                pinned |= name == alias;
            }
            let v = value.trim().trim_matches(['"', '\'']);
            if (top == "approval_policy" && v != "on-request")
                || (top == "approvals_reviewer" && !matches!(v, "auto_review" | "user"))
            {
                return Err(DENIED);
            }
        }
        let spec = serde_json::to_value(server).map_err(|_| DENIED)?;
        if !pinned || spec["command"] != exe.to_str().ok_or(DENIED)? || spec["args"] != wanted {
            return Err(DENIED);
        }
    } else if tool == "agy" {
        let state_path = profile::state_file(ws).map_err(|_| DENIED)?;
        let state: Value = slop_core::api::state::load(&state_path).map_err(|_| DENIED)?;
        let settings_rel = ".agents/agy-settings.json";
        let plugin_rel = ".agents/plugins/slop-service-actions/plugin.json";
        let mcp_rel = ".agents/plugins/slop-service-actions/mcp_config.json";
        let settings_bytes =
            profile::verified_file(ws, &state, settings_rel, 0o400).map_err(|_| DENIED)?;
        let plugin_bytes =
            profile::verified_file(ws, &state, plugin_rel, 0o400).map_err(|_| DENIED)?;
        let mcp_bytes = profile::verified_file(ws, &state, mcp_rel, 0o400).map_err(|_| DENIED)?;
        let settings: Value = serde_json::from_slice(&settings_bytes).map_err(|_| DENIED)?;
        let plugin: Value = serde_json::from_slice(&plugin_bytes).map_err(|_| DENIED)?;
        let mcp: Value = serde_json::from_slice(&mcp_bytes).map_err(|_| DENIED)?;
        let server = &mcp["mcpServers"][&alias];
        let cmd = server["command"].as_str().ok_or(DENIED)?;
        let canonical_exe = exe.canonicalize().map_err(|_| DENIED)?;
        let canonical_cmd = Path::new(cmd).canonicalize().map_err(|_| DENIED)?;
        if plugin != json!({"name": "slop-service-actions"})
            || canonical_cmd != canonical_exe
            || server["args"] != wanted
            || settings["useG1Credits"] != false
            || settings["toolPermission"] != "always-proceed"
            || settings["enableTerminalSandbox"] != false
            || settings["trustedWorkspaces"] != json!([ws])
        {
            return Err(DENIED);
        }
        let settings_path = ws.join(settings_rel);
        agy_args_pinned(args, settings_path.to_str().ok_or(DENIED)?)?;
    } else {
        return Err(DENIED);
    }
    Ok(())
}
fn parent_session(args: &[String], tool: &str) -> Result<Option<String>> {
    if tool != "claude" {
        return Ok(None);
    }
    let mut ids = options(args, "--session-id", "");
    ids.extend(options(args, "--resume", ""));
    match ids.as_slice() {
        [id] if slop_core::api::validate::is_uuid_lower(id) => Ok(Some((*id).to_owned())),
        _ => Err(DENIED),
    }
}

fn host_for(data: &Value, pid: i32, ws: &Path, tool: &str) -> Result<Option<String>> {
    let binding = &data["native"];
    let (exe, args) = os::process(pid)?;
    if binding["workspace"] != ws.to_str().ok_or(DENIED)? {
        return Err(origin::WRONG_WORKSPACE);
    }
    if parent()? != pid
        || binding["tool"] != tool
        || Path::new(field(binding, "cli")?)
            .canonicalize()
            .map_err(|_| DENIED)?
            != exe
    {
        return Err(DENIED);
    }
    pinned(&args, ws, field(data, "action")?, tool)?;
    parent_session(&args, tool)
}

fn discover_error(id: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": -32601, "message": "Method not found"}
    })
}

fn call(
    data: &Value,
    ws: &Path,
    tool: &str,
    params: &Value,
    pid: i32,
    cancel: &dyn Fn() -> bool,
) -> Result<Value> {
    let action = field(data, "action")?;
    let input = &params["arguments"];
    if params["name"] != "run" || input.as_object().is_none_or(|o| o.len() != 2) {
        return Err(INVALID);
    }
    let args: Vec<String> = serde_json::from_value(input["args"].clone()).map_err(|_| INVALID)?;
    write::validate(action, &args)?;
    let expected_session = host_for(data, pid, ws, tool)?;
    let pre_id = origin::identity_wait_for(Some(tool), expected_session.as_deref(), cancel)?;
    if pre_id.workspace != ws {
        return Err(origin::WRONG_WORKSPACE);
    }
    if pre_id.tool != tool || profile::load_for(&pre_id, action)? != *data {
        return Err(DENIED);
    }
    let mut shown = vec!["ikarus".into(), "action".into(), action.into()];
    shown.extend_from_slice(&args);
    let mut references = vec![("JIRA_PAT".into(), field(data, "pat_ref")?.into())];
    if let Some(password) = data["password_ref"].as_str() {
        references.push(("JIRA_CERT_PASSWORD".into(), password.into()));
    }
    approval::approve(
        approval::Request {
            reason: field(input, "reason")?,
            args: &shown,
            references: &references,
            files: &[],
            literals: &[],
        },
        &pre_id,
        cancel,
    )?;
    let post_id = origin::identity()?;
    if post_id != pre_id || cancel() || profile::load_for(&post_id, action)? != *data {
        return Err(DENIED);
    }
    if host_for(data, pid, &post_id.workspace, &post_id.tool)? != expected_session {
        return Err(DENIED);
    }
    profile::execute(data, &args, None, cancel)
}

pub(crate) fn serve(action: &str) -> Result<u8> {
    let (ws, tool, data) = profile::load_startup(action)?;
    let pid = parent()?;
    let expected_session = host_for(&data, pid, &ws, &tool)?;
    origin::check_startup_for(Some(&tool), expected_session.as_deref())?;
    let channel = os::Channel::bind(pid, matches!(tool.as_str(), "codex" | "agy"))?;
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        const MAX: u64 = 128 * 1024;
        let mut stdin = io::stdin().lock();
        loop {
            let mut line = vec![];
            if stdin
                .by_ref()
                .take(MAX + 1)
                .read_until(b'\n', &mut line)
                .is_err()
                || line.len() as u64 > MAX
                || line.last() != Some(&b'\n')
            {
                break;
            }
            let Ok(req) = serde_json::from_slice::<Value>(&line) else {
                break;
            };
            if tx.send(req).is_err() {
                break;
            }
        }
    });
    while let Ok(req) = rx.recv() {
        if !channel.valid() || req["jsonrpc"] != "2.0" {
            return Err(DENIED);
        }
        if req.get("id").is_none() {
            continue;
        }
        if !req["id"].is_i64()
            && !req["id"]
                .as_str()
                .is_some_and(|id| id.len() <= 128 && !id.contains(char::is_control))
        {
            return Err(INVALID);
        }
        if req["method"].as_str() == Some("server/discover") {
            writeln!(io::stdout().lock(), "{}", discover_error(&req["id"])).map_err(|_| DENIED)?;
            continue;
        }
        let result = match req["method"].as_str() {
            Some("initialize") => {
                json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":action,"version":"1"}})
            }
            Some("tools/list") => {
                json!({"tools":[{"name":"run","description":field(&data["native"],"why")?,
              "inputSchema":{"type":"object","properties":{"args":{"type":"array","items":{"type":"string"}},"reason":{"type":"string"}},"required":["reason","args"],"additionalProperties":false}}]})
            }
            Some("tools/call") => {
                let stopped = std::cell::Cell::new(false);
                let cancel = || {
                    if !channel.valid()
                        || parent() != Ok(pid)
                        || !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty))
                    {
                        stopped.set(true)
                    }
                    stopped.get()
                };
                let response = call(&data, &ws, &tool, &req["params"], pid, &cancel)
                    .unwrap_or_else(|e| json!({"result":e}));
                let failed = !matches!(
                    response["result"].as_str(),
                    Some("JIRA_WRITE_PASS" | "CONFLUENCE_WRITE_PASS")
                );
                json!({"isError":failed,"content":[{"type":"text","text":response.to_string()}]})
            }
            _ => return Err(INVALID),
        };
        writeln!(
            io::stdout().lock(),
            "{}",
            json!({"jsonrpc":"2.0","id":req["id"],"result":result})
        )
        .map_err(|_| DENIED)?;
    }
    Ok(0)
}
#[cfg(test)]
pub(crate) fn peer_pid() -> Result<i32> {
    os::peer()
}

#[cfg(test)]
mod tests;
