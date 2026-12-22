use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["account", "status"],
        flags: &[],
    },
    Command {
        path: &["account", "stop"],
        flags: &[],
    },
];
mod process;
pub(crate) use process::idle;

#[test]
fn only_an_exact_unconfigured_ancestor_can_stop() {
    let ws = std::path::Path::new("/work/demo");
    assert!(stripped("claude --resume=sid", ws, "sid"));
    for line in [
        "claude --resume=sid2",
        "claude -- --resume sid",
        "other --resume sid",
        "claude --resume sid --settings /work/demo/.claude/access-settings.json",
    ] {
        assert!(!stripped(line, ws, "sid"))
    }
    assert!(configured(
        "claude --settings /work/demo/.claude/access-settings.json -- hello",
        ws
    ));
    assert!(!configured(
        "claude -- --settings /work/demo/.claude/access-settings.json",
        ws
    ));
}

use crate::{
    mail,
    meter::identity::{self, Identity},
    workspace,
};
use serde_json::{Value, json};
use slop_core::api::{hosts, state};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    io::Read,
    path::Path,
};

fn options(args: &str) -> &str {
    args.split(" -- ").next().unwrap_or_default()
}
fn configured(args: &str, ws: &Path) -> bool {
    let settings = format!("--settings {}/.claude/access-settings.json", ws.display());
    let opts = options(args);
    opts.match_indices(&settings).any(|(i, _)| {
        (i == 0 || opts.as_bytes()[i - 1].is_ascii_whitespace())
            && opts
                .as_bytes()
                .get(i + settings.len())
                .is_none_or(u8::is_ascii_whitespace)
    })
}
fn stripped(args: &str, ws: &Path, session: &str) -> bool {
    let mut fields = options(args).split_whitespace();
    if fields
        .next()
        .and_then(|s| Path::new(s).file_name())
        .is_none_or(|v| v != "claude")
        || configured(args, ws)
    {
        return false;
    }
    let mut ids = Vec::new();
    while let Some(arg) = fields.next() {
        if arg == "--resume" {
            ids.push(fields.next().unwrap_or_default())
        } else if let Some(s) = arg.strip_prefix("--resume=") {
            ids.push(s)
        }
    }
    ids == [session]
}
const NEEDS: &str = "needs-redispatch";

fn stopped_for(i: &Identity, v: &Value) -> bool {
    v["version"] == 1
        && v["workspace"] == json!(i.workspace)
        && v["session_id"] == i.session_id
        && v["task"] == i.task
}

pub(crate) fn check_resume(ws: &Path, session: &str) -> Result<(), String> {
    let i = Identity::read(ws)?;
    if i.tool != "claude" || i.session_id != session {
        return Err("unconfirmed account session".into());
    }
    let occupants = workspace::occupants(ws)?;
    match occupants.as_slice() {
        [] => {
            let marker = identity::path(ws)?.with_extension("stopped");
            let stopped: Value = state::load(&marker).map_err(|_| "missing stopped session")?;
            if stopped_for(&i, &stopped) {
                return Ok(());
            }
        }
        [p] if p["command"] == "claude" && p["cwd"] == json!(ws) => {
            let pid = p["pid"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .ok_or("missing pid")?;
            if process::arguments(
                pid,
                p["signature"].as_str().ok_or("missing process identity")?,
            )
            .is_some_and(|args| stripped(&args, ws, session))
            {
                return Ok(());
            }
        }
        _ => (),
    }
    Err("workspace not awaiting account recovery".into())
}

pub(crate) fn delivered(ws: &Path, session: &str) -> Result<(), String> {
    let id = Identity::read(ws)?;
    if id.session_id != session || id.tool != "claude" {
        return Err("unconfirmed resumed session".into());
    }
    let file = identity::path(ws)?.with_extension("stopped");
    match state::load::<Value>(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !file.is_symlink() => Ok(()),
        Ok(v) if stopped_for(&id, &v) => {
            std::fs::remove_file(file).map_err(|_| "cannot retire account stop".into())
        }
        _ => Err("account stop changed".into()),
    }
}

pub(crate) fn sessions() -> Result<Value, String> {
    let dir = workspace::home()?.state().join("launch");
    if dir
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(json!({"sessions":[]}));
    }
    workspace::private(&dir)?;
    let mut identities = BTreeMap::new();
    let mut stopped = BTreeSet::new();
    for (n, item) in dir
        .read_dir()
        .map_err(|_| "missing identities")?
        .enumerate()
    {
        if n >= 10000 {
            return Err("excessive identities".into());
        }
        let p = item.map_err(|_| "unreadable identity")?.path();
        if p.extension().is_none_or(|s| s != "json") {
            continue;
        }
        let Ok(value) = state::load::<Value>(&p) else {
            continue;
        };
        let Some(ws) = value["workspace"].as_str() else {
            continue;
        };
        let Ok(i) = Identity::read(Path::new(ws)) else {
            continue;
        };
        if identity::path(&i.workspace)? != p || !matches!(i.tool.as_str(), "codex" | "claude") {
            continue;
        }
        if i.tool == "claude"
            && state::load::<Value>(&p.with_extension("stopped")).is_ok_and(|v| stopped_for(&i, &v))
        {
            stopped.insert(ws.to_owned());
        }
        identities.insert(ws.to_owned(), i);
    }
    let mut sessions = vec![];
    if !identities.is_empty() {
        for p in workspace::occupants(Path::new("/"))? {
            let Some(tool @ ("claude" | "codex")) = p["command"].as_str() else {
                continue;
            };
            let Some(cwd) = p["cwd"].as_str() else {
                continue;
            };
            let Some(pid) = p["pid"].as_u64().and_then(|v| u32::try_from(v).ok()) else {
                continue;
            };
            let Some(args) = process::arguments(pid, p["signature"].as_str().unwrap_or_default())
            else {
                continue;
            };
            let mut item = identities.get(cwd);
            let argv = args.split_whitespace().collect::<Vec<_>>();
            if tool == "claude"
                && let [exe, "--resume", id] = argv.as_slice()
                && Path::new(exe).file_name().is_some_and(|s| s == "claude")
            {
                let mut found = identities
                    .values()
                    .filter(|v| v.tool == "claude" && v.session_id == *id);
                item = found.next().filter(|_| found.next().is_none());
            }
            let Some(i) = item.filter(|s| s.tool == tool) else {
                continue;
            };
            if tool == "codex"
                && (!argv
                    .first()
                    .is_some_and(|s| Path::new(s).ends_with("codex"))
                    || !matches!(
                        argv.as_slice(),
                        [_, "--no-daemon", ..] | [_, "resume", _, "--no-daemon", ..]
                    ))
            {
                continue;
            }
            let status = if tool == "codex" || configured(&args, &i.workspace) {
                "healthy"
            } else {
                NEEDS
            };
            stopped.remove(i.workspace.to_str().unwrap());
            sessions.push(json!({"workspace":i.workspace,"launchConfiguration":status}));
        }
    }
    sessions.extend(
        stopped
            .into_iter()
            .map(|ws| json!({"workspace":ws,"launchConfiguration":NEEDS})),
    );
    Ok(json!({"sessions":sessions}))
}

fn notify(i: &Identity) -> Result<(), String> {
    let dir = workspace::location(&i.workspace)?;
    workspace::private(&dir)?;
    let data: Value = state::load(&dir.join("state.json")).map_err(|_| "missing saved manager")?;
    if data["worktree"] != json!(i.workspace) || data["task"] != i.task {
        return Err("invalid saved task".into());
    }
    let config = identity::home()?.join(".config/slopmeister");
    let own = hosts::own(&config.join("host")).ok();
    let address = match data["manager_run"].as_str() {
        Some(s) if !s.is_empty() => s.to_owned(),
        None if !data["manager_run"].is_null() => return Err("invalid manager".into()),
        _ => {
            let bots = hosts::read(&config.join("hosts.json"), hosts::Part::Bots)
                .map_err(|_| "unknown bots host")?;
            match bots.first() {
                Some(_) if own.is_none() => return Err("unknown local alias".into()),
                Some(host) if Some(host) != own.as_ref() => format!("{host}:bot:Dispatcher"),
                _ => "bot:Dispatcher".into(),
            }
        }
    };
    let (host, to, bot) = mail::route(&address)?;
    let handle = env::var("ORCA_TERMINAL_HANDLE").map_err(|_| "missing terminal")?;
    if !bot || !mail::id(&handle, "term_") {
        return Err("invalid manager or terminal".into());
    }
    let mut args = vec!["orchestration", "send"];
    if let Some(alias) = host {
        args.extend(["--on", alias])
    }
    args.extend([
        "--from",
        &handle,
        "--to",
        to,
        "--type",
        "status",
        "--subject",
        "Account resume stopped",
        "--body-file",
        "-",
        "--json",
        "--full",
    ]);
    let body = format!(
        "A plain Claude resume omitted the launch settings. The hook stopped it. Inspect the worker before recovery. This notice grants no authority.\nHost: {}\nWorkspace: {}\nName: {}\nSession: {}\n",
        own.as_deref().unwrap_or("local"),
        i.workspace.display(),
        i.task,
        i.session_id
    );
    // The hook ends after 60 seconds and must still stop its session.
    if mail::send_once(&args, None, &body, std::time::Duration::from_secs(15))["sent"] != true {
        return Err("manager mail unconfirmed".into());
    }
    Ok(())
}

pub(crate) fn stop() -> Result<(), String> {
    let mut bytes = vec![];
    std::io::stdin()
        .take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read hook")?;
    let payload: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    if bytes.len() > 65536
        || payload["hook_event_name"] != "SessionStart"
        || payload["source"] != "resume"
        || env::var_os("SLOPMEISTER_SESSION_WORKSPACE").is_some()
    {
        return Ok(());
    }
    let Some(ws) = env::var_os("CLAUDE_PROJECT_DIR") else {
        return Ok(());
    };
    let Ok(i) = Identity::read(Path::new(&ws)) else {
        return Ok(());
    };
    if i.tool != "claude" || payload["session_id"] != i.session_id {
        return Ok(());
    }
    let Some((pid, sig)) = process::ancestor(&i)? else {
        return Ok(());
    };
    let file = identity::path(&i.workspace)?.with_extension("stopped");
    let saved = state::save(
        &file,
        &json!({"version":1,"workspace":i.workspace,"task":i.task,"session_id":i.session_id,"stopped":crate::worker::now()/1000}),
    );
    let mailed = notify(&i);
    process::terminate(&i, pid, &sig)?;
    saved.map_err(|_| "failed to save stop")?;
    mailed
}
