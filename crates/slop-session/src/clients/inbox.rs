use super::{
    orca,
    terminal::{records, write},
};
use crate::workspace;
use std::{fs, os::unix::fs::MetadataExt, path::Path};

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
    let current = orca(&["orchestration", "run-current", "--from", &handle, "--full"])?;
    let binding = if !current.get("run").ok_or("missing binding")?.is_null() {
        current
    } else if let Some(id) = previous.as_deref() {
        orca(&[
            "orchestration",
            "run-use",
            "--id",
            id,
            "--from",
            &handle,
            "--full",
        ])?
    } else {
        orca(&[
            "orchestration",
            "run-create",
            "--from",
            &handle,
            "--objective",
            task,
            "--full",
        ])?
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
