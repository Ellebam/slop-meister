use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["meter", "run"],
        flags: &[("dry-run", 0)],
    },
    Command {
        path: &["meter", "startup"],
        flags: &[],
    },
];

pub(crate) mod identity;
use crate::{board, redispatch, worker, workspace};
use identity::Identity;
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, release::Digest, state};
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    process,
    time::Duration,
};

fn reason(i: &Identity) -> Option<&'static str> {
    let head = worker::activity::head(&i.workspace)?;
    let (why, owner) = redispatch::request(&head, &i.session_id)?;
    Some(if why != "ready" {
        why
    } else if owner != "host:local" {
        "other-owner"
    } else if ["Board question open:", "Window open:"]
        .iter()
        .any(|key| head.contains(key))
    {
        "open-question-or-window"
    } else {
        "ready"
    })
}
fn saved(i: &Identity) -> Option<Value> {
    let data = workspace::verify(&i.workspace).ok()?;
    (data["task"] == i.task
        && data["tool"] == i.tool
        && data["run"] == "worker"
        && data["proof_owner"].is_null()
        && data["plot"].as_str().is_some_and(crate::plots::name)
        && data["release"].is_string()
        && data["directory"].is_boolean())
    .then_some(data)
}

pub(crate) fn records() -> Result<PathBuf, String> {
    std::env::var_os("PLOT_SESSION_STATE_DIR")
        .map(PathBuf::from)
        .unwrap_or(identity::home()?.join(".slopmeister/checkout/tmp/plot-session"))
        .canonicalize()
        .map_err(|_| "missing launch records".into())
}
fn verify(i: &Identity, inventory: &Value, orca: &str) -> Result<(String, String), &'static str> {
    if i.count()? < 3 {
        return Err("below-threshold");
    }
    let ws = i.workspace.to_str().ok_or("unknown-agent")?;
    let agy = i.tool == "agy"
        && workspace::occupants(&i.workspace)
            .map_err(|_| "unknown-agent")?
            .iter()
            .filter(|p| p["command"] == "agy" && p["cwd"] == ws)
            .count()
            == 1;
    let agent = redispatch::live(inventory, ws, &i.tool, orca, agy)?;
    let action = redispatch::wait(agent, &i.tool);
    if action != "redispatch" {
        return Err(action);
    }
    let session = agent["orcaSessionId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("unknown-agent")?;
    Ok((session.to_owned(), i.checked_run()?))
}
pub(crate) fn mode(task: &str) -> Option<&'static str> {
    let path = records().ok()?.join(format!("{task}.md"));
    let bytes = board::transport::read(&path, 65536, true).ok()?;
    std::str::from_utf8(&bytes)
        .ok()?
        .lines()
        .take(5)
        .find_map(|s| match s {
            "Mode: spine" => Some("spine"),
            "Mode: freeform" => Some("freeform"),
            _ => None,
        })
}

fn launch(i: &Identity, data: &Value, mode: &str) -> Result<&'static str, String> {
    let digest = Digest::try_from(
        data["release"]
            .as_str()
            .ok_or("unknown release")?
            .to_owned(),
    )?;
    let mut cmd = process::Command::new(workspace::pinned(&digest)?);
    cmd.args(["--json", "launch"]);
    if data["directory"] == false {
        let repo = i
            .workspace
            .parent()
            .filter(|p| p.ends_with(".worktrees"))
            .and_then(Path::parent)
            .ok_or("repository unreadable")?;
        cmd.arg(repo);
    } else {
        cmd.arg("--directory");
    }
    cmd.args([
        data["plot"].as_str().ok_or("unknown plot")?,
        &i.task,
        "--redispatch",
        "--tool",
        &i.tool,
    ]);
    let kickoff = format!(
        "Mode: {mode}\n\nContinue from your task notes at {}/{}-NOTES.md. Your previous native session ({}) reached the compaction limit.\nDispatcher: bot:Dispatcher\nSole recovery owner: host:local\n",
        i.workspace.display(),
        i.task,
        i.session_id
    );
    let result = crate::remote::input(
        &mut cmd,
        kickoff.as_bytes(),
        Duration::from_secs(180),
        1 << 20,
    );
    Ok(match result {
        Ok(o)
            if o.code == 0
                && serde_json::from_slice::<Value>(&o.stdout).is_ok_and(|r| {
                    r["ok"] == true
                        && r["result"]["confirmed"] == true
                        && r["result"]["workspace"] == json!(i.workspace)
                }) =>
        {
            "redispatched"
        }
        Ok(o) if o.code != 0 => "launch-failed",
        _ => "launch-unconfirmed",
    })
}

fn evaluate(
    i: &Identity,
    inventory: &Value,
    seen: &mut Vec<String>,
    file: &Path,
    dry: bool,
) -> Result<Option<Value>, String> {
    let Some(reason_now) = reason(i) else {
        return Ok(None);
    };
    let row = |action: &str| json!({"workspace":i.workspace,"task":i.task,"tool":i.tool,"session_id":i.session_id,"action":action});
    let skipped = |why: &str| {
        let mut v = row("skipped");
        v["reason"] = why.into();
        Ok(Some(v))
    };
    if reason_now != "ready" {
        return skipped(reason_now);
    }
    if seen.contains(&i.session_id) {
        return skipped("already-handled");
    }
    let Some(data) = saved(i) else {
        return skipped("session-state");
    };
    let plot = data["plot"].as_str().ok_or("missing plot")?;
    let manager = data["manager_run"].as_str();
    let binding = match verify(i, inventory, "") {
        Ok(v) => v,
        Err(s) => return Ok(Some(row(s))),
    };
    if dry {
        return Ok(Some(row(if crate::node::check(plot, manager).is_ok() {
            "would-redispatch"
        } else {
            "owner-held"
        })));
    }
    let Some(mode) = mode(&i.task) else {
        return Ok(Some(row("unknown-mode")));
    };
    let fresh = worker::inventory("local")?;
    if Identity::read(&i.workspace).as_ref() != Ok(i) {
        return Ok(Some(row("stale-session")));
    }
    if saved(i).as_ref() != Some(&data)
        || reason(i) != Some("ready")
        || verify(i, &fresh, &binding.0).as_ref() != Ok(&binding)
    {
        return Ok(Some(row("state-changed")));
    }
    let Ok(owner) = crate::node::guard(plot, manager) else {
        return Ok(Some(row("owner-held")));
    };
    seen.push(i.session_id.clone());
    if seen.len() > 500 {
        seen.drain(..seen.len() - 500);
    }
    state::save(file, &json!({"version":1,"sessions":seen}))
        .map_err(|_| "cannot reserve redispatch")?;
    // The launcher takes the roster lock again before starting the worker.
    drop(owner);
    Ok(Some(row(launch(i, &data, mode)?)))
}

pub(crate) fn run(dry: bool) -> Result<Value, String> {
    let dir = workspace::home()?.state();
    let _guard = if dry {
        None
    } else {
        crate::launch::pin::ensure(&dir)?;
        Some(Lock::acquire(&dir.join("host-meter.lock")).map_err(|_| "host meter busy or unsafe")?)
    };
    let file = dir.join("host-meter-handled.json");
    let mut seen: Vec<String> = match state::load::<Value>(&file) {
        Ok(v) if v["version"] == 1 => {
            serde_json::from_value(v["sessions"].clone()).map_err(|_| "invalid session list")?
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && !file.is_symlink() => vec![],
        _ => return Err("unsafe handled state".into()),
    };
    let inventory = worker::inventory("local")?;
    let mut checked = BTreeSet::new();
    let mut actions = vec![];
    for tree in inventory["worktrees"].as_array().unwrap() {
        let ws = Path::new(tree["path"].as_str().unwrap());
        if !tree["agents"].as_array().unwrap().is_empty()
            && checked.insert(ws)
            && let Ok(i) = Identity::read(ws)
            && let Some(v) = evaluate(&i, &inventory, &mut seen, &file, dry)?
        {
            actions.push(v)
        }
    }
    Ok(json!({"status":"ok","checked":checked.len(),"actions":actions}))
}
