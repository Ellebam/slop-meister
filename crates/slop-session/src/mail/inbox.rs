use super::{Result, id, orca, request_id};
use serde_json::{Value, json};
use slop_core::api::{process, state};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::{fs, path::Path, time::Duration};

pub(super) fn manager(ws: &Path) -> Result<String> {
    let git = process::run(
        std::process::Command::new("git")
            .current_dir(ws)
            .args(["rev-parse", "--absolute-git-dir"]),
        Duration::from_secs(5),
        8192,
    )
    .ok()
    .filter(|o| o.code == 0)
    .and_then(|o| String::from_utf8(o.stdout).ok());
    let saved = git
        .as_ref()
        .map(|s| Path::new(s.trim_end()).join("slopmeister-config/state.json"));
    for file in saved
        .into_iter()
        .chain([ws.join(".slopmeister-config/state.json")])
    {
        let data: Value = match state::load(&file) {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("invalid session state"),
        };
        if let Some(target) = data["manager_run"].as_str().filter(|s| !s.is_empty()) {
            return Ok(target.to_owned());
        }
    }
    Err("no manager_run in saved session state; pass --to explicitly")
}

pub(crate) fn current(ws: &Path, handle: &str) -> Result<String> {
    let dir = ws.join(".slopmeister-tmp");
    let bad = "unsafe route directory";
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        _ => return Err(bad),
    }
    let meta = dir.symlink_metadata().map_err(|_| bad)?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.mode() & 0o022 != 0
    {
        return Err(bad);
    }
    let cache = dir.join("comm-route.json");
    if let Ok(v) = state::load::<Value>(&cache)
        && v["handle"] == handle
        && let Some(run) = v["run_id"].as_str().filter(|s| id(s, "run_"))
    {
        return Ok(run.to_owned());
    }
    let (code, reply) = orca(
        &["orchestration", "run-current", "--from", handle, "--json"],
        "",
        Duration::from_secs(10),
    )?;
    let run = reply["result"]["runId"]
        .as_str()
        .filter(|s| code == 0 && reply["ok"] == true && id(s, "run_"))
        .ok_or("failed to resolve current Orca Run for terminal")?;
    state::save(&cache, &json!({"handle":handle,"run_id":run})).map_err(|_| "cannot save route")?;
    Ok(run.into())
}

fn messages(result: &Value) -> Option<Vec<Value>> {
    if result["truncated"] == true {
        return None;
    }
    result["messages"]
        .as_array()?
        .iter()
        .map(|row| {
            let sender = row.get("from_handle").unwrap_or(&row["from"]);
            if [sender, &row["type"], &row["subject"]]
                .into_iter()
                .any(|v| !v.is_null() && !v.is_string())
            {
                return None;
            }
            Some(
                json!({"id":row["id"].as_str()?,"body":row["body"].as_str()?,"from":sender,
        "type":row["type"],"subject":row["subject"]}),
            )
        })
        .collect()
}

pub(super) fn check(handle: &str, run: &str, wait: u64, receipt: &mut Value) -> Result<()> {
    let (code, reply) = orca(
        &[
            "orchestration",
            "check",
            "--terminal",
            handle,
            "--run",
            run,
            "--wait",
            "--timeout-ms",
            &wait.to_string(),
            "--json",
            "--full",
        ],
        "",
        Duration::from_millis(wait + 10_000),
    )
    .map_err(|_| "inbox check timed out or failed")?;
    receipt["check_request_id"] = request_id(&reply);
    if code != 0 || reply["ok"] != true {
        return Err("inbox check failed");
    }
    let result = &reply["result"];
    if !result.is_object() {
        return Err("malformed inbox result");
    }
    let batch =
        messages(result).ok_or("malformed inbox envelope; recover batch with --retry-request")?;
    receipt["timed_out"] = json!(batch.is_empty() && result["timedOut"] == true);
    receipt["received"] = batch.into();
    Ok(())
}
