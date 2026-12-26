use super::{
    orca_raw,
    terminal::{records, write},
};
use crate::workspace;
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    time::{Duration, Instant},
};

const RETRY_WINDOW: Duration = Duration::from_secs(5);
const RETRY_PAUSE: Duration = Duration::from_millis(250);

fn valid(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|id| {
        (1..=128).contains(&id.len())
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    })
}

pub(super) fn saved(path: &Path) -> Result<Option<String>, String> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(m)
            if m.is_file()
                && m.nlink() == 1
                && m.mode() & 0o077 == 0
                && m.uid() == rustix::process::getuid().as_raw()
                && m.len() <= 200 => {}
        _ => return Err("unsafe saved inbox".into()),
    }
    let text = fs::read_to_string(path).map_err(|_| "invalid saved inbox")?;
    let id = text.trim();
    if !valid(id, "run_") {
        return Err("invalid saved inbox".into());
    }
    Ok(Some(id.into()))
}

// This runs in the new pane. Only that process inherits the new terminal handle.
pub fn bootstrap() -> Result<(), String> {
    let ws = std::env::current_dir().map_err(|_| "missing workspace")?;
    let state = workspace::verify(&ws)?;
    let task = state["task"].as_str().ok_or("missing task")?;
    let home = std::env::var_os("HOME").ok_or("missing home")?;
    let path = records(Path::new(&home)).join(format!("{task}.run"));
    let previous = saved(&path)?;
    let handle = std::env::var("ORCA_TERMINAL_HANDLE").map_err(|_| "missing terminal")?;
    if !valid(&handle, "term_") {
        return Err("invalid terminal".into());
    }
    let mut deadline: Option<Instant> = None;
    let mut retries = 0;
    let binding = loop {
        let mut retry = false;
        let result = bind(&state, &handle, previous.as_deref(), task, |args| {
            let timeout = match deadline {
                Some(end) => end.saturating_duration_since(Instant::now()),
                None => Duration::from_secs(30),
            };
            let call = format!("{} {}", args[0], args[1]);
            if timeout.is_zero() {
                return Err(format!("Orca {call}: timeout"));
            }
            orca_raw(args, timeout).map_err(|error| {
                let code = error.code();
                retry = args[1] != "run-create"
                    && matches!(code, "stable_pane_required" | "terminal_handle_stale");
                format!("Orca {call}: {code}")
            })
        });
        if !retry || retries == 2 {
            break result?;
        }
        let end = deadline.get_or_insert_with(|| Instant::now() + RETRY_WINDOW);
        if Instant::now() + RETRY_PAUSE >= *end {
            break result?;
        }
        retries += 1;
        std::thread::sleep(RETRY_PAUSE);
        // Never switch tasks or turn a lost saved Run into a fresh creation.
        if workspace::verify(&ws)? != state || saved(&path)? != previous {
            return Err("workspace or saved inbox changed".into());
        }
    };
    let run = &binding["run"];
    let id = run["id"].as_str().ok_or("missing inbox")?;
    if !valid(id, "run_")
        || run["coordinator_handle"] != handle
        || run["objective"] != task
        || run["legacy"] != 0
        || previous.as_deref().is_some_and(|p| p != id)
    {
        return Err("foreign inbox binding".into());
    }
    write(&path, &format!("{id}\n"), 0o600)
}

fn bind(
    state: &Value,
    handle: &str,
    previous: Option<&str>,
    task: &str,
    mut orca: impl FnMut(&[&str]) -> Result<Value, String>,
) -> Result<Value, String> {
    let list = orca(&["terminal", "list", "--limit", "1000"])?;
    let mut matching = list["terminals"]
        .as_array()
        .ok_or("invalid terminal list")?
        .iter()
        .filter(|row| row["handle"] == handle);
    if list["truncated"] != false
        || matching
            .next()
            .is_none_or(|row| row["worktreePath"] != state["worktree"])
        || matching.next().is_some()
    {
        return Err("unconfirmed terminal".into());
    }
    let current = orca(&["orchestration", "run-current", "--from", handle, "--full"])?;
    if !current.get("run").ok_or("missing binding")?.is_null() {
        Ok(current)
    } else if let Some(id) = previous {
        orca(&[
            "orchestration",
            "run-use",
            "--id",
            id,
            "--from",
            handle,
            "--full",
        ])
    } else {
        orca(&[
            "orchestration",
            "run-create",
            "--from",
            handle,
            "--objective",
            task,
            "--full",
        ])
    }
}
