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

mod handled;
pub(crate) mod identity;
mod limits;
use crate::{board, redispatch, worker, workspace};
use handled::{BACKGROUND, Handled};
use identity::Identity;
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, release::Digest};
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
    } else if redispatch::blocked(&head) {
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
const UNNAMED: &str = "The first kickoff had no mode line. Your rules for that case apply to it and not to this text.\n\n";

pub(crate) fn mode(task: &str) -> Option<&'static str> {
    Some(opening(task)?.strip_prefix("Mode: ")?.trim_end())
}

/// The first lines of the restart text. The start accepts a kickoff without a mode, so the restart
/// does too and leaves the choice to the worker's rules. A wrong or late mode gives nothing.
fn opening(task: &str) -> Option<&'static str> {
    let path = records().ok()?.join(format!("{task}.md"));
    let bytes = board::transport::read(&path, 65536, true).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    // Any spelling counts, such as `1. **Mode** : spine`.
    let named = |s: &str| {
        let s = s.trim_start_matches(|c: char| !c.is_alphabetic());
        s.get(..4).is_some_and(|m| m.eq_ignore_ascii_case("mode"))
            && s[4..]
                .trim_start_matches(|c: char| c != ':' && !c.is_alphanumeric())
                .starts_with(':')
    };
    text.lines()
        .take(5)
        .find_map(|s| match s {
            "Mode: spine" => Some("Mode: spine\n\n"),
            "Mode: freeform" => Some("Mode: freeform\n\n"),
            _ => None,
        })
        .or_else(|| (!text.lines().any(named)).then_some(UNNAMED))
}

fn arguments(i: &Identity, data: &Value) -> Result<Vec<String>, String> {
    let target = if data["directory"] == false {
        let repo = i
            .workspace
            .parent()
            .filter(|p| p.ends_with(".worktrees"))
            .and_then(Path::parent)
            .and_then(Path::to_str);
        repo.ok_or("repository unreadable")?
    } else {
        "--directory"
    };
    let plot = data["plot"].as_str().ok_or("unknown planet")?;
    let args = [
        "launch",
        target,
        plot,
        &i.task,
        "--redispatch",
        "--tool",
        &i.tool,
    ];
    Ok(args.map(String::from).to_vec())
}

/// Start the worker. The second value is the reason when no start is confirmed.
fn launch(i: &Identity, data: &Value, opening: &str) -> Result<(&'static str, String), String> {
    let digest = Digest::try_from(
        data["release"]
            .as_str()
            .ok_or("unknown release")?
            .to_owned(),
    )?;
    let mut cmd = process::Command::new(workspace::pinned(&digest)?);
    cmd.arg("--json").args(arguments(i, data)?);
    let kickoff = format!(
        "{opening}Continue from your task notes at {}/{}-NOTES.md. Your previous native session ({}) reached the compaction limit.\nDispatcher: bot:Dispatcher\nSole recovery owner: host:local\n",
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
            ("redispatched", String::new())
        }
        Ok(o) if o.code != 0 => ("launch-failed", handled::cause(&o.stdout, &o.stderr)),
        _ => (
            "launch-unconfirmed",
            "the launcher gave no readable answer".into(),
        ),
    })
}

fn row(i: &Identity, action: &str) -> Value {
    json!({"workspace":i.workspace,"task":i.task,"tool":i.tool,"session_id":i.session_id,"action":action})
}

/// Start a checked worker and tell its manager once when that fails.
fn start(
    i: &Identity,
    data: &Value,
    opening: &str,
    handled: &mut Handled,
    file: &Path,
) -> Result<Value, String> {
    let plot = data["plot"].as_str().ok_or("missing planet")?;
    let Ok(owner) = crate::node::guard(plot, data["manager_run"].as_str()) else {
        return Ok(row(i, "owner-held"));
    };
    let unheard = handled.reserve(i);
    handled.save(file)?;
    // The launcher takes the roster lock again before starting the worker.
    drop(owner);
    let (action, reason) = launch(i, data, opening)
        .unwrap_or_else(|e| ("launch-failed", handled::cause(b"", e.as_bytes())));
    let mut out = row(i, action);
    if action != "launch-failed" {
        // An unconfirmed start can still arrive, so it gets no second one.
        handled.settle(&i.session_id);
        handled.save(file)?;
    }
    if action == "redispatched" {
        return Ok(out);
    }
    if unheard {
        let next = if handled.retries(&i.session_id) {
            "The job tries once more in its next run."
        } else {
            "The job does not try again."
        };
        // The running manager may know only the old command.
        let shown = reason.replace("ikarus ", "slop ");
        let command: Vec<_> = arguments(i, data)?
            .iter()
            .map(|s| crate::clients::quote(s))
            .collect();
        let text = format!(
            "The automatic restart of this worker did not succeed.\nReason: {shown}\nAn old session that still runs was left alone. {next} If no session runs in the workspace after five minutes, start the worker on its host with:\nprintf '{}Continue from your task notes.\\n' | slop {}\nThis notice grants no authority.",
            opening.replace('\n', "\\n"),
            command.join(" ")
        );
        if tell(i, &mut out, "Automatic restart failed", &text) {
            handled.mailed(&i.session_id);
            handled.save(file)?;
        }
    }
    out["reason"] = reason.into();
    Ok(out)
}

/// Mail the manager and note the result in the row. False when the mail did not leave.
fn tell(i: &Identity, out: &mut Value, subject: &str, text: &str) -> bool {
    let text = format!(
        "This is an automatic notice of the restart job on this host. The worker did not write it.\n{text}"
    );
    let receipt = identity::home()
        .map_err(String::from)
        .and_then(|home| crate::clients::sender(&i.workspace, &home, &i.task))
        .and_then(|from| {
            let limit = Duration::from_secs(45);
            crate::mail::notify(i, &from, "handoff", subject, &text, limit)
        })
        .unwrap_or_else(|e| json!({"sent":false,"error":e}));
    out["mail"] = match receipt["sent"].as_bool() {
        Some(true) => "sent",
        Some(false) => "not-sent",
        None => "unconfirmed",
    }
    .into();
    if receipt["sent"] != true {
        out["mailError"] = receipt["error"].clone();
    }
    receipt["sent"] != false
}

/// True when neither Orca nor the process list shows anything that runs in the workspace.
fn empty(i: &Identity, inventory: &Value) -> bool {
    let ws = json!(i.workspace);
    let mut trees = inventory["worktrees"].as_array().into_iter().flatten();
    let listed = trees.any(|w| {
        let mut agents = w["agents"].as_array().into_iter().flatten();
        w["path"] == ws && agents.any(|a| a["hasLivePty"] != false)
    });
    !listed
        && identity::home()
            .is_ok_and(|home| crate::clients::known(&i.workspace, &home, &i.task) == Ok(None))
        && workspace::occupants(&i.workspace).is_ok_and(|found| found.is_empty())
}

/// The run after a failed start. Only a workspace without any session gets the one more try.
fn recover(
    old: &Identity,
    inventory: &Value,
    handled: &mut Handled,
    file: &Path,
    dry: bool,
) -> Result<Option<Value>, String> {
    let same = Identity::read(&old.workspace).as_ref() == Ok(old);
    let stopped = identity::path(&old.workspace)?
        .symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
    let out = if !same && !stopped || !old.workspace.is_dir() {
        // Somebody started a new session or removed the workspace.
        None
    } else if !empty(old, inventory) {
        if same {
            handled.keep(&old.session_id);
            if !dry {
                handled.save(file)?;
            }
            return Ok(None);
        }
        let mut v = row(old, "skipped");
        v["reason"] = "workspace-not-empty".into();
        Some(v)
    } else {
        match (saved(old), opening(&old.task)) {
            _ if dry => return Ok(Some(row(old, "would-redispatch"))),
            (Some(data), Some(opening)) => Some(start(old, &data, opening, handled, file)?),
            (None, _) => Some(row(old, "session-state")),
            (_, None) => Some(row(old, "unknown-mode")),
        }
    };
    // A held owner used no try, so a later run looks again.
    let held = out.as_ref().is_some_and(|v| v["action"] == "owner-held");
    if !dry && !held {
        handled.settle(&old.session_id);
        handled.save(file)?;
    }
    Ok(out)
}

fn evaluate(
    i: &Identity,
    inventory: &Value,
    handled: &mut Handled,
    file: &Path,
    dry: bool,
) -> Result<Option<Value>, String> {
    let Some(reason_now) = reason(i) else {
        return Ok(None);
    };
    let skipped = |why: &str| {
        let mut v = row(i, "skipped");
        v["reason"] = why.into();
        Ok(Some(v))
    };
    if reason_now != "ready" {
        return skipped(reason_now);
    }
    if handled.closed(&i.session_id) {
        return skipped("already-handled");
    }
    let Some(data) = saved(i) else {
        return skipped("session-state");
    };
    let plot = data["plot"].as_str().ok_or("missing planet")?;
    let binding = match verify(i, inventory, "") {
        Ok(v) => v,
        Err(s) => {
            let mut out = row(i, s);
            if s == BACKGROUND {
                out["kind"] = i.background().into();
            }
            return Ok(Some(out));
        }
    };
    if dry {
        let held = crate::node::check(plot, data["manager_run"].as_str()).is_err();
        let action = if held {
            "owner-held"
        } else {
            "would-redispatch"
        };
        return Ok(Some(row(i, action)));
    }
    let Some(opening) = opening(&i.task) else {
        return Ok(Some(row(i, "unknown-mode")));
    };
    let fresh = worker::inventory("local")?;
    if Identity::read(&i.workspace).as_ref() != Ok(i) {
        return Ok(Some(row(i, "stale-session")));
    }
    if saved(i).as_ref() != Some(&data)
        || reason(i) != Some("ready")
        || verify(i, &fresh, &binding.0).as_ref() != Ok(&binding)
    {
        return Ok(Some(row(i, "state-changed")));
    }
    start(i, &data, opening, handled, file).map(Some)
}

/// Results that end by themselves, that somebody ordered or that `start` has reported.
/// Every other one keeps a worker without its restart until a person looks.
const NORMAL: [&str; 13] = [
    "turn-not-ended",
    "wait-not-clear",
    "question-not-clear",
    "open-question-or-window",
    "other-owner",
    "owner-held",
    "state-changed",
    "stale-session",
    "already-handled",
    "would-redispatch",
    "redispatched",
    "launch-failed",
    "launch-unconfirmed",
];

/// The manager hears once about a refusal that lasts for 30 minutes.
fn patience(
    i: &Identity,
    inventory: &Value,
    out: Option<&mut Value>,
    handled: &mut Handled,
    file: &Path,
) -> Result<(), String> {
    let why = out.as_ref().map(|v| {
        let key = if v["action"] == "skipped" {
            "reason"
        } else {
            "action"
        };
        v[key].as_str().unwrap_or_default().to_owned()
    });
    let ws = i.workspace.to_str().unwrap_or_default();
    // A bad line in the notes is found before anything looks at the turn.
    let busy = redispatch::live(inventory, ws, &i.tool, "", i.tool == "agy").is_ok_and(|a| {
        let action = redispatch::wait(a, &i.tool);
        matches!(action, "turn-not-ended" | "wait-not-clear")
    });
    let why = why.filter(|s| !busy && !NORMAL.contains(&s.as_str()));
    if why.as_deref().is_none_or(|s| s == BACKGROUND) && handled.calm(&i.session_id) {
        handled.save(file)?;
    }
    let (Some(why), Some(out)) = (why, out) else {
        return Ok(());
    };
    let due = handled.overdue(&i.session_id, &why, worker::now());
    // Saved first, so a job that dies here never sends a second mail.
    handled.save(file)?;
    if !due {
        return Ok(());
    }
    let (subject, state) = if why == BACKGROUND {
        let kind = out["kind"].as_str().unwrap_or("unknown");
        (
            "Restart waits for background work",
            format!(
                "Its turn has ended, but background work is still open: {kind}.\nNext step: wait until it ends, or ask the worker to end it."
            ),
        )
    } else {
        (
            "Restart check refuses a worker",
            format!(
                "The check has refused it for 30 minutes.\nReason: {why}\nNext step: look at the worker and correct the cause. The page host-meter.md in the docs explains the reasons."
            ),
        )
    };
    let text = format!(
        "This worker waits for an automatic restart with a fresh context. {state} The restart then follows by itself. Nothing was stopped.\nThis notice grants no authority."
    );
    if !tell(i, out, subject, &text) {
        handled.unsent(&i.session_id, &why);
        handled.save(file)?;
    }
    Ok(())
}

pub(crate) fn run(dry: bool) -> Result<Value, String> {
    let dir = workspace::home()?.state();
    let _guard = if dry {
        None
    } else {
        crate::launch::pin::ensure(&dir)?;
        Some(Lock::acquire(&dir.join("host-meter.lock")).map_err(|_| "host meter busy or unsafe")?)
    };
    let result = sweep(&dir, dry);
    if !dry && let Err(e) = limits::record(&dir) {
        eprintln!("The weekly limits have no new cost record: {e}");
    }
    result
}

fn sweep(dir: &Path, dry: bool) -> Result<Value, String> {
    let file = dir.join("host-meter-handled.json");
    let mut handled = Handled::load(&file)?;
    let inventory = worker::inventory("local")?;
    let mut checked = BTreeSet::new();
    let mut actions = vec![];
    // A stopped worker is in no agent list, so the failed starts come from the saved state.
    for old in handled.stopped() {
        actions.extend(recover(&old, &inventory, &mut handled, &file, dry)?);
    }
    for tree in inventory["worktrees"].as_array().unwrap() {
        let ws = Path::new(tree["path"].as_str().unwrap());
        if !tree["agents"].as_array().unwrap().is_empty()
            && checked.insert(ws)
            && let Ok(i) = Identity::read(ws)
        {
            let mut out = evaluate(&i, &inventory, &mut handled, &file, dry)?;
            if !dry {
                patience(&i, &inventory, out.as_mut(), &mut handled, &file)?;
            }
            actions.extend(out);
        }
    }
    Ok(json!({"status":"ok","checked":checked.len(),"actions":actions}))
}
