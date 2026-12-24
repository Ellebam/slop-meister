//! The check at the end of a worker's turn. It looks at mail, notes and context and gives the worker one text at most.
//! It takes no mail, writes no file and restarts nothing.
use crate::{
    clients::{OrcaError, orca_program, orca_raw, quote},
    mail,
    meter::{self, identity::Identity},
    redispatch,
    worker::activity,
    workspace,
};
use serde_json::{Value, json};
use slop_core::{Command, api::state};
use std::{
    io::{IsTerminal, Read},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub const COMMANDS: &[Command] = &[Command {
    path: &["hook", "turn-end"],
    flags: &[],
}];

const LIMIT: Duration = Duration::from_secs(2);
// Shorter than the whole check, so that a hanging Orca call is ended before this program ends.
const ORCA: Duration = Duration::from_millis(1500);
const NOTES_KB: u64 = 64;
type Text = Result<Option<String>, String>;
type Check = fn(&Identity) -> Text;

fn notes(ws: &Path) -> Result<(PathBuf, Option<String>, u64), String> {
    let name = ws.file_name().and_then(|s| s.to_str()).unwrap_or_default();
    let path = ws.join(format!("{name}-NOTES.md"));
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((path, None, 0)),
        meta => {
            let head = activity::head(ws).ok_or(format!("cannot read {}", path.display()))?;
            Ok((path, Some(head), meta.map_or(0, |m| m.len())))
        }
    }
}

fn unread(i: &Identity) -> Text {
    let handle = std::env::var("ORCA_TERMINAL_HANDLE").unwrap_or_default();
    if !mail::id(&handle, "term_") {
        return Err("no terminal handle".into());
    }
    let file = meter::records()?.join(format!("{}.run", i.task));
    let run = std::fs::read_to_string(file).map_err(|_| "no saved inbox")?;
    let run = run.trim();
    if !mail::id(run, "run_") {
        return Err("invalid saved inbox".into());
    }
    // Without the Run, Orca answers a wrong terminal with an empty inbox.
    let check = [
        "orchestration",
        "check",
        "--terminal",
        &handle,
        "--run",
        run,
    ];
    let result =
        orca_raw(&[&check[..], &["--peek", "--full"]].concat(), ORCA).map_err(|e| match e {
            OrcaError::Timeout => late(ORCA),
            e => e.code().to_owned(),
        })?;
    let count = result["messages"]
        .as_array()
        .ok_or("invalid Orca response")?
        .len();
    let program = quote(&orca_program().to_string_lossy());
    Ok((count > 0).then(|| {
        format!(
            "You have {count} unread mail. Read it with `{program} {} --json --full`.",
            check.join(" ")
        )
    }))
}

fn size(i: &Identity) -> Text {
    let (path, _, bytes) = notes(&i.workspace)?;
    Ok((bytes > NOTES_KB * 1024).then(|| {
        format!(
            "Your notes {} have {} KB, the limit is {NOTES_KB} KB. Trim them as the probe skill says.",
            path.display(),
            bytes.div_ceil(1024)
        )
    }))
}

fn context(i: &Identity) -> Text {
    // No log of this client tells how often it was compacted.
    if i.tool == "opencode" {
        return Ok(None);
    }
    // The other check reports unreadable notes.
    let Ok((path, head, _)) = notes(&i.workspace) else {
        return Ok(None);
    };
    let head = head.unwrap_or_default();
    let sent = redispatch::request(&head, &i.session_id);
    if matches!(sent, Some(("ready", _))) || redispatch::blocked(&head) {
        return Ok(None);
    }
    let count = i.count()?;
    if count < 3 || i.open_work().is_some_and(|work| !work.is_empty()) {
        return Ok(None);
    }
    let next = match sent {
        Some((reason, _)) => format!(
            "Correct the line `{}` in {}.",
            redispatch::bad_line(reason),
            path.display()
        ),
        None => "Save your handoff and request the restart as launch-agent/recovery.md says. A restart also waits for open background work. While an operator question, a lab or deploy window or background work is open, write `Restart blocked: <what>` in your notes instead.".into(),
    };
    Ok(Some(format!(
        "This session was compacted {count} times, the limit is 3. {next}"
    )))
}

fn late(limit: Duration) -> String {
    format!("no answer within {} seconds", limit.as_secs_f32())
}

fn text(worker: &Identity) -> Option<String> {
    let checks: [(&str, Check); 3] = [("mail", unread), ("notes", size), ("context", context)];
    let end = Instant::now() + LIMIT;
    let running = checks.map(|(name, check)| {
        let (send, reply) = mpsc::channel();
        let worker = worker.clone();
        thread::spawn(move || send.send(check(&worker)));
        (name, reply)
    });
    let lines: Vec<_> = running
        .into_iter()
        .filter_map(|(name, reply)| {
            let left = end.saturating_duration_since(Instant::now());
            let result = reply.recv_timeout(left).unwrap_or_else(|e| {
                Err(match e {
                    mpsc::RecvTimeoutError::Timeout => late(LIMIT),
                    mpsc::RecvTimeoutError::Disconnected => "it crashed".into(),
                })
            });
            result.unwrap_or_else(|reason| Some(format!("The {name} check failed ({reason}).")))
        })
        .collect();
    (!lines.is_empty()).then(|| format!("Turn end check:\n{}", lines.join("\n")))
}

fn event() -> Value {
    let mut input = std::io::stdin();
    let mut bytes = Vec::new();
    if input.is_terminal() || input.read_to_end(&mut bytes).is_err() {
        return Value::Null;
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn worker(event: &Value) -> Option<Identity> {
    // A second stop of the same turn, and an agy turn that was cancelled or failed.
    if event["stop_hook_active"] == true
        || event["continuationActive"] == true
        || event["terminationReason"]
            .as_str()
            .is_some_and(|why| why != "NO_TOOL_CALL")
    {
        return None;
    }
    let ws = PathBuf::from(std::env::var_os("SLOPMEISTER_SESSION_WORKSPACE")?);
    // Bots, chats and helper runs have no launch record or another session.
    let worker = Identity::read(&ws).ok()?;
    // The launcher also starts dispatchers, which are bots, and proof sessions, which help their owner.
    let saved = workspace::location(&ws).and_then(|dir| {
        state::load::<Value>(&dir.join("state.json")).map_err(|_| "missing session state".into())
    });
    if saved.is_ok_and(|s| matches!(s["run"].as_str(), Some("dispatcher" | "proof"))) {
        return None;
    }
    let session = event["session_id"]
        .as_str()
        .or(event["conversationId"].as_str());
    match session {
        Some(id) => id == worker.session_id,
        None => worker.tool == "opencode",
    }
    .then_some(worker)
}

pub(crate) fn run() -> ExitCode {
    let event = event();
    let text = worker(&event).as_ref().and_then(text);
    let agy = event["conversationId"].is_string();
    match text {
        Some(text) if event.is_null() => println!("{text}"),
        Some(text) => {
            let decision = if agy { "continue" } else { "block" };
            println!("{}", json!({"decision":decision,"reason":text}));
        }
        None if agy => println!("{}", json!({"decision":""})),
        None => {}
    }
    ExitCode::SUCCESS
}
