use crate::{
    meter::identity::Identity,
    worker::{self, activity},
};
use clap::ArgMatches;
use serde_json::{Value, json};
use slop_core::Command;
use std::path::PathBuf;

const FLAGS: &[(&str, usize)] = &[
    ("workspace", 1),
    ("questions-clear", 0),
    ("windows-clear", 0),
    ("handoff-checked", 0),
    ("tool", 1),
    ("session-id", 1),
    ("orca-session", 1),
    ("owner-run", 1),
    ("self-run", 1),
    ("host", 1),
];
pub const COMMANDS: &[Command] = &[
    Command {
        path: &["redispatch", "inspect"],
        flags: FLAGS,
    },
    Command {
        path: &["redispatch", "verify"],
        flags: FLAGS,
    },
    Command {
        path: &["redispatch", "stall"],
        flags: FLAGS,
    },
    Command {
        path: &["redispatch", "bot"],
        flags: FLAGS,
    },
];

pub(crate) fn request<'a>(head: &'a str, session: &str) -> Option<(&'static str, &'a str)> {
    let asked = activity::values(head, "Context redispatch request:");
    let mut seen = false;
    for line in asked {
        if line.contains(session) {
            if line != session {
                return Some(("bad-request-line", line));
            }
            seen = true
        }
    }
    if !seen {
        return None;
    }
    match activity::owner(head) {
        Some(owner) => Some(("ready", owner)),
        None => Some(("bad-owner-line", "")),
    }
}
pub(crate) fn bad_line(reason: &str) -> &'static str {
    if reason == "bad-request-line" {
        "Context redispatch request:"
    } else {
        "Context recovery owner:"
    }
}
/// Whether the notes name an open question or window that a restart must not cut off.
pub(crate) fn blocked(head: &str) -> bool {
    ["Board question open:", "Window open:"]
        .iter()
        .any(|key| head.contains(key))
        || activity::values(head, "Restart blocked:")
            .iter()
            .any(|what| !what.is_empty() && !what.eq_ignore_ascii_case("none"))
}
pub(crate) fn worker_action(
    count: Option<u64>,
    sent: bool,
    questions: bool,
    windows: bool,
) -> &'static str {
    match count {
        None => "unknown",
        Some(n) if n < 3 => "continue",
        Some(_) if sent => "already-requested",
        Some(_) if questions && windows => "request",
        _ => "protected",
    }
}

fn inspect(i: Identity, m: &ArgMatches) -> Result<Value, String> {
    if i.tool == "codex"
        && std::env::var_os("CODEX_THREAD_ID").is_some_and(|s| s != i.session_id.as_str())
    {
        return Err("native session mismatch".into());
    }
    let path = i.workspace.join(format!("{}-NOTES.md", i.task));
    let head = if path
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        String::new()
    } else {
        activity::head(&i.workspace).ok_or("unknown notes")?
    };
    let sent = request(&head, &i.session_id);
    let count = i.count();
    let action = worker_action(
        count.ok(),
        matches!(sent, Some(("ready", _))),
        m.get_flag("questions-clear"),
        m.get_flag("windows-clear"),
    );
    let mut out = json!({"action":action,"task":i.task,"tool":i.tool,"session_id":i.session_id,"compactions":count.ok()});
    if let Err(reason) = count {
        out["reason"] = reason.into()
    }
    if action == "request"
        && let Some((reason, _)) = sent
    {
        out["action"] = "fix-notes".into();
        out["reason"] = reason.into();
        out["line"] = bad_line(reason).into();
    }
    Ok(out)
}

pub(crate) fn tool(a: &Value) -> &str {
    match a["agentType"].as_str() {
        Some("antigravity") => "agy",
        Some(s) => s,
        _ => "",
    }
}
pub(crate) fn live<'a>(
    inventory: &'a Value,
    path: &str,
    client: &str,
    session: &str,
    agy: bool,
) -> Result<&'a Value, &'static str> {
    let agents: Vec<_> = inventory["worktrees"]
        .as_array()
        .ok_or("unavailable-host")?
        .iter()
        .filter(|w| w["path"] == path)
        .flat_map(|w| w["agents"].as_array().into_iter().flatten())
        .collect();
    let mut active = agents.iter().copied().filter(|a| {
        a["hasLivePty"] == true || agy && tool(a) == "agy" && a["hasLivePty"].is_null()
    });
    let current = active.next().ok_or("unknown-agent")?;
    if active.next().is_some() || !session.is_empty() && current["orcaSessionId"] != session {
        return Err("unknown-agent");
    }
    let valid = |a: &Value| {
        a["updatedAt"]
            .as_u64()
            .filter(|n| *n > 0 && *n <= worker::now())
    };
    if agents.iter().any(|a| {
        !std::ptr::eq(*a, current)
            && (tool(a).trim().is_empty() || tool(a) == client)
            && !valid(a)
                .zip(valid(current))
                .is_some_and(|(old, new)| old < new)
    }) {
        return Err("unknown-agent");
    }
    Ok(current)
}
pub(crate) fn wait(agent: &Value, client: &str) -> &'static str {
    // Orca keeps `working` after the turn while a background task or a timer is open.
    let open = agent["workingMode"] == "monitoring" && agent["mainAgent"]["state"] == "done";
    if tool(agent) != client || agent["state"] != "done" && !open {
        "turn-not-ended"
    } else if agent.get("agentWait") != Some(&Value::Null) {
        "wait-not-clear"
    } else if agent["state"] != "done" {
        "background-open"
    } else {
        "redispatch"
    }
}
fn decide(op: &str, m: &ArgMatches) -> Result<Value, String> {
    let arg = |k: &str| m.get_one::<String>(k).map_or("", String::as_str);
    let ws = if arg("workspace").is_empty() {
        std::env::current_dir().map_err(|_| "no workspace")?
    } else {
        PathBuf::from(arg("workspace"))
    };
    if op == "inspect" {
        return inspect(Identity::read(&ws)?, m);
    }
    if op == "bot" {
        return bot::decide(&ws, m.get_flag("questions-clear"));
    }
    let verdict = |action: &str| Ok(json!({"action":action}));
    let owner = arg("owner-run");
    if activity::owner(&format!("Context recovery owner: {owner}")) != Some(owner) {
        return verdict("unknown-route");
    }
    if owner != arg("self-run") {
        return verdict("wrong-recovery-owner");
    }
    for (flag, action) in [
        ("handoff-checked", "handoff-not-verified"),
        ("questions-clear", "question-not-clear"),
        ("windows-clear", "window-not-clear"),
    ] {
        if !m.get_flag(flag) {
            return verdict(action);
        }
    }
    let path = ws.to_str().ok_or("unknown workspace")?;
    let host = match arg("host") {
        "" => "local",
        _ if op == "stall" => return Err("stall requires local observation".into()),
        h => h,
    };
    let client = arg("tool");
    let session = arg("session-id");
    let mut agy = false;
    if op == "verify" {
        if session.is_empty() {
            return verdict("unknown-session");
        }
        let evidence = worker::measure(host, path)?;
        if evidence["session"] != session || evidence["tool"] != client {
            return verdict("unknown-session");
        }
        let Some(n) = evidence["count"].as_u64() else {
            return verdict("unknown-figures");
        };
        if n < 3 {
            return verdict("below-threshold");
        }
        agy = client == "agy" && evidence["live"] == true;
    }
    let refused = |action: &str| {
        let mut out = json!({"action":action});
        if action == "background-open" {
            // Only this host can read the session log.
            let worker = Identity::read(&ws).ok().filter(|_| host == "local");
            out["kind"] = worker.map_or("unknown".into(), |i| i.background()).into();
        }
        Ok(out)
    };
    let mut orca = arg("orca-session").to_owned();
    for attempt in 0..=60 {
        let data = worker::inventory(host)?;
        let agent = match live(&data, path, client, &orca, agy) {
            Ok(a) => a,
            Err(s) => return verdict(s),
        };
        let action = wait(agent, client);
        if op == "stall" {
            if action != "redispatch" {
                return refused(action);
            }
            if orca.is_empty()
                || data["worktrees"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v["path"] == path && v["hostId"] != "local")
            {
                return verdict("unknown-agent");
            }
            return verdict(crate::account::idle(&ws, client)?);
        }
        if action != "turn-not-ended" || attempt == 60 {
            return refused(action);
        }
        orca = agent["orcaSessionId"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("unknown-agent")?
            .to_owned();
        std::thread::sleep(std::time::Duration::from_secs(5))
    }
    unreachable!()
}
mod bot;
pub(crate) fn run(op: &str, m: &ArgMatches) -> crate::api::ResultData {
    let result = decide(op, m).unwrap_or_else(|reason| json!({"action":"unknown","reason":reason}));
    let success = matches!(
        result["action"].as_str(),
        Some(
            "continue"
                | "request"
                | "already-requested"
                | "fix-notes"
                | "redispatch"
                | "restart"
                | "reset"
                | "already-reset"
        )
    );
    Ok((u8::from(!success), result))
}

#[test]
fn an_ended_turn_with_open_background_work_is_not_a_running_turn() {
    let agent = |state: &str, mode: Value, main: &str, wait: Value| json!({"agentType":"claude","state":state,"workingMode":mode,"mainAgent":{"state":main},"agentWait":wait});
    let question = json!({"kind":"approval"});
    for (row, expected) in [
        (
            agent("working", "monitoring".into(), "done", Value::Null),
            "background-open",
        ),
        (
            agent("working", "monitoring".into(), "done", question.clone()),
            "wait-not-clear",
        ),
        (
            agent("working", "monitoring".into(), "working", Value::Null),
            "turn-not-ended",
        ),
        (
            agent("working", Value::Null, "working", Value::Null),
            "turn-not-ended",
        ),
        (
            agent("working", Value::Null, "done", Value::Null),
            "turn-not-ended",
        ),
        (
            agent("done", Value::Null, "done", question),
            "wait-not-clear",
        ),
        (
            agent("done", Value::Null, "done", Value::Null),
            "redispatch",
        ),
    ] {
        assert_eq!(wait(&row, "claude"), expected, "{row}");
        assert_eq!(wait(&row, "codex"), "turn-not-ended");
    }
    let old = json!({"agentType":"codex","state":"working","agentWait":null});
    assert_eq!(wait(&old, "codex"), "turn-not-ended");
}
