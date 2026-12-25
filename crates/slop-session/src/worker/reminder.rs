use super::{
    ORPHAN, SIGNED_OUT,
    command::is_wait,
    watch::{load, save},
};
use crate::clients::orca;
use serde_json::{Value, json};
use std::path::Path;
const PROMPT: &str = "Check .slopmeister-tmp/worker-watch/due.json in your folder. Verify each worker under Manage sessions before you act. Follow Automatic context redispatch for redispatch, over-limit and count-unknown. Only the listed owner can restart a worker. host:local runs automatically. For ci-stalled, check the listed runs and reason; the watch will not restart them again. Check and unblock a stalled worker yourself. Ask the operator only for a real decision.";

// The wake shows at once whether a stalled worker only waits, for example with `sleep`.
// A process can choose its own name, so it stays one quoted word.
pub(super) fn stalled(due: &[Value]) -> String {
    let plain = |s: &str| {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
            .take(80)
            .collect::<String>()
    };
    let mut out = String::new();
    for v in due.iter().filter(|v| matches!(class(v), 0 | 3 | 4)) {
        let path = Path::new(v["workspace"].as_str().unwrap_or(""));
        let worker = plain(path.file_name().and_then(|s| s.to_str()).unwrap_or(""));
        if v["review"] == "wait-over" {
            out.push_str(&format!(
                " {worker}: still waits after its time, its line is `waitingOn` in that file.{}",
                if v["last"] == true {
                    " This is the last reminder."
                } else {
                    ""
                }
            ));
            continue;
        }
        if v["review"] == SIGNED_OUT {
            let host = plain(v["host"].as_str().unwrap_or(""));
            out.push_str(&format!(
                " {worker} on {host}: the Claude sign-in on this host has ended. Its workers wait until the operator signs in there."
            ));
            continue;
        }
        let wake = if v["review"] == "nudge" {
            "first"
        } else if v["last"] == true {
            "third and last"
        } else {
            "second"
        };
        let command = match v["runningCommand"]["name"].as_str() {
            // A process that outlived its agent stays in the item.
            _ if v["state"] == ORPHAN => "no agent runs in Orca".into(),
            Some(name) => format!(
                "runs `{}` for {} minutes",
                if is_wait(name) {
                    name.into()
                } else {
                    plain(name)
                },
                v["runningCommand"]["ageMinutes"].as_u64().unwrap_or(0)
            ),
            None => "no running command seen".into(),
        };
        out.push_str(&format!(" {worker}: {wake} wake, {command}."));
    }
    out
}

fn valid(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn pending(id: &str) -> Result<bool, String> {
    if !valid(id) {
        return Err("invalid reminder id".into());
    }
    if orca(&["automations", "show", id, "--environment", "local"])
        .is_ok_and(|v| v["automation"]["id"] == id)
    {
        return Ok(true);
    }
    let list = orca(&["automations", "list", "--environment", "local"])?;
    let rows = list["automations"]
        .as_array()
        .filter(|a| a.iter().all(|v| v["id"].as_str().is_some_and(valid)))
        .ok_or("incomplete reminder list")?;
    Ok(rows.iter().any(|r| r["id"] == id))
}
fn remove(id: &str) -> Result<(), String> {
    if !valid(id)
        || orca(&["automations", "remove", id, "--environment", "local"]).is_err() && pending(id)?
    {
        return Err("unconfirmed watch reminder removal".into());
    }
    Ok(())
}
pub(super) fn cancel(dir: &Path) -> Result<(), String> {
    let path = dir.join("due.json");
    if let Some(saved) = load(&path)? {
        remove(saved["reminder"].as_str().ok_or("invalid reminder")?)?;
        std::fs::remove_file(path).map_err(|_| "cannot clear watch reminder")?;
    }
    Ok(())
}

pub(super) fn retain(dir: &Path, remaining: &[super::progress::Member]) -> Result<(), String> {
    let path = dir.join("due.json");
    let Some(mut pending) = load(&path)? else {
        return Ok(());
    };
    let workers = pending["workers"].as_array_mut().ok_or("invalid notice")?;
    workers.retain(|v| {
        remaining.iter().any(|w| {
            v["host"] == w.host && v["workspace"] == w.workspace && v["orcaSessionId"] == w.session
        })
    });
    if workers.is_empty() {
        cancel(dir)
    } else {
        save(&path, &pending)
    }
}

pub(super) fn clear_ci(dir: &Path, cleared: &[super::progress::Member]) -> Result<(), String> {
    clear_class(dir, cleared, 2)
}

pub(super) fn clear_stall(dir: &Path, cleared: &[super::progress::Member]) -> Result<(), String> {
    clear_class(dir, cleared, 0)
}

pub(super) fn has_stall(dir: &Path, member: &super::progress::Member) -> Result<bool, String> {
    let Some(pending) = load(&dir.join("due.json"))? else {
        return Ok(false);
    };
    let workers = pending["workers"].as_array().ok_or("invalid notice")?;
    Ok(workers.iter().any(|v| {
        class(v) == 0
            && v["host"] == member.host
            && v["workspace"] == member.workspace
            && v["orcaSessionId"] == member.session
    }))
}

fn clear_class(dir: &Path, cleared: &[super::progress::Member], target: u8) -> Result<(), String> {
    if cleared.is_empty() {
        return Ok(());
    }
    let path = dir.join("due.json");
    let Some(mut pending) = load(&path)? else {
        return Ok(());
    };
    let workers = pending["workers"].as_array_mut().ok_or("invalid notice")?;
    let before = workers.len();
    workers.retain(|v| {
        class(v) != target
            || !cleared.iter().any(|w| {
                v["host"] == w.host
                    && v["workspace"] == w.workspace
                    && v["orcaSessionId"] == w.session
            })
    });
    if workers.len() == before {
        return Ok(());
    }
    if workers.is_empty() {
        cancel(dir)
    } else {
        save(&path, &pending)
    }
}

fn class(v: &Value) -> u8 {
    match v["review"].as_str() {
        // Older releases also saved `escalate` and `daily`.
        Some("nudge" | "still-stalled" | "escalate" | "daily") => 0,
        Some("ci-stalled") => 2,
        // Its only wake must survive a new arming, which clears the stalls.
        Some("wait-over") => 3,
        Some(SIGNED_OUT) => 4,
        _ => 1,
    }
}

// `current` tells if an earlier entry is still true, whether the manager has read it or not.
pub(super) fn deliver(
    dir: &Path,
    run: &str,
    due: &[Value],
    current: impl Fn(&Value) -> bool,
) -> Result<(), String> {
    let path = dir.join("due.json");
    let mut previous = load(&path)?.unwrap_or_else(|| json!({"workers":[]}));
    let workers = previous["workers"].as_array_mut().ok_or("invalid notice")?;
    workers.retain(current);
    for item in due {
        workers.retain(|v| {
            class(item) != class(v)
                || ["host", "workspace", "orcaSessionId"]
                    .iter()
                    .any(|k| v[k] != item[k])
        });
        workers.push(item.clone());
    }
    if let Some(id) = previous["reminder"].as_str()
        && pending(id)?
    {
        save(&path, &previous)?;
        if pending(id)? {
            return Ok(());
        }
    }
    let time = time::OffsetDateTime::now_utc() + time::Duration::minutes(1);
    let at = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        time.year(),
        time.month() as u8,
        time.day(),
        time.hour(),
        time.minute(),
        time.second()
    );
    let reply = orca(&[
        "automations",
        "create",
        "--environment",
        "local",
        "--name",
        "Worker stall check",
        "--bot",
        run.strip_prefix("bot:").ok_or("not a bot")?,
        "--once",
        "--by",
        &at,
        "--prompt",
        &format!("{PROMPT}{}", stalled(due)),
    ])?;
    let id = reply["automation"]["id"]
        .as_str()
        .filter(|s| valid(s))
        .ok_or("unconfirmed watch reminder")?;
    previous["reminder"] = id.into();
    if let Err(e) = save(&path, &previous) {
        remove(id)?;
        return Err(e);
    }
    Ok(())
}
