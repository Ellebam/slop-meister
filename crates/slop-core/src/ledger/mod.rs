use crate::{lock::Lock, paths};
use serde_json::Value;
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::time::Duration;

const LIMIT: u64 = 64 * 1024 * 1024;
// A reset time can differ a little between two readings. A new week starts days later.
const SAME_WEEK_S: u64 = 3600;

fn same_week(old: &Value, new: &Value) -> bool {
    let reset = |row: &Value| row["reset"].as_i64();
    new["kind"] == "limit"
        && ["kind", "tool", "limit"].iter().all(|k| old[k] == new[k])
        && reset(old)
            .zip(reset(new))
            .is_some_and(|(a, b)| a.abs_diff(b) < SAME_WEEK_S)
}

/// Adds one line for each row to `cost.jsonl`. A newer reading of a weekly limit replaces the line of its week.
pub fn record(state: &Path, rows: &[Value]) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(state)?;
    let path = state.join("cost.jsonl");
    let lock = state.join("cost.lock");
    let _lock = Lock::within(Duration::from_secs(5), || Lock::acquire(&lock))?;
    let text = match paths::read(&path, LIMIT, true) {
        Ok(bytes) => String::from_utf8(bytes).map_err(|_| ErrorKind::InvalidData)?,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut lines: Vec<_> = text.lines().map(str::to_owned).collect();
    for row in rows {
        let old = lines.iter_mut().find_map(|line| {
            let old: Value = serde_json::from_str(line).ok()?;
            same_week(&old, row).then_some((line, old["at"].as_i64()))
        });
        match old {
            Some((_, at)) if at >= row["at"].as_i64() => {}
            Some((line, _)) => *line = row.to_string(),
            None => lines.push(row.to_string()),
        }
    }
    let new = lines
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    if new == text {
        return Ok(());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(state)?;
    tmp.write_all(new.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
