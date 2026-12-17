use crate::{Result, optional, profile::Choice};
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
use serde::Deserialize;
use std::{
    io::{Read, Seek, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

#[derive(Debug, Deserialize, serde::Serialize)]
pub struct Observation {
    pub model: String,
    pub effort: String,
    pub passed: bool,
    pub score: Option<u8>,
    #[serde(flatten)]
    pub(super) evidence: super::evidence::Evidence,
}
fn parse(bytes: &[u8], selection: &Choice, council: bool) -> Result<Observation> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| "invalid reviewer JSON")?;
    let result = if let Some(inner) = value.get("structured_output") {
        if value.get("model").is_none() || value.get("effort").is_none() {
            return Err("missing reviewer telemetry".into());
        }
        let mut inner = inner.clone();
        let data = inner.as_object_mut().ok_or("invalid structured verdict")?;
        data.entry("model")
            .or_insert_with(|| value["model"].clone());
        data.entry("effort")
            .or_insert_with(|| value["effort"].clone());
        inner
    } else if let Some(payload) = value.get("result").and_then(|v| v.as_str()) {
        let mut result: serde_json::Value =
            serde_json::from_str(payload).map_err(|_| "invalid reviewer result")?;
        let data = result.as_object_mut().ok_or("invalid reviewer result")?;
        data.insert("model".into(), value["model"].clone());
        data.insert("effort".into(), value["effort"].clone());
        result
    } else {
        value.clone()
    };
    let response: Observation =
        serde_json::from_value(result).map_err(|_| "missing review verdict or telemetry")?;
    if response.model != selection.model
        || response.effort != selection.effort
        || value.get("model").is_some_and(|v| v != &response.model)
        || value.get("effort").is_some_and(|v| v != &response.effort)
    {
        return Err("observed review model or effort mismatch".into());
    }
    if council && !matches!(response.score, Some(1..=10)) {
        return Err("invalid council score".into());
    }
    Ok(response)
}
pub fn execute(
    cwd: &Path,
    selection: &Choice,
    prompt: &str,
    council: bool,
    directories: &[std::path::PathBuf],
) -> Result<Observation> {
    let mut cmd = crate::ship::child(cwd, &selection.tool)?;
    let model = &selection.model;
    let effort = &selection.effort;
    let mut input = tempfile::tempfile().map_err(|e| e.to_string())?;
    writeln!(input,"Review read-only. Report JSON with model, effort, passed (boolean), score (1 to 10), a short reason, findings (severity, file, line, title, failure, suggested_action) and guide scenarios (id, status, reason). Do not reproduce secrets, logs or private inputs.\n{prompt}").map_err(|e|e.to_string())?;
    input.rewind().map_err(|e| e.to_string())?;
    match selection.tool.as_str() {
        "claude" => cmd.args([
            "-p",
            "--model",
            model,
            "--effort",
            effort,
            "--permission-mode",
            "auto",
            "--tools",
            "Read,Grep,Glob",
            "--restricted",
            "--strict-mcp-config",
            "--no-session-persistence",
            "--output-format",
            "json",
        ]),
        "agy" => {
            let path = Path::new(&std::env::var_os("HOME").ok_or("missing HOME")?)
                .join(".gemini/antigravity-cli/settings.json");
            if let Some(text) = optional(&path)? {
                let settings: serde_json::Map<String, serde_json::Value> =
                    serde_json::from_str(&text).map_err(|_| "invalid agy settings")?;
                if settings.get("useG1Credits").is_some_and(|v| v != false) {
                    return Err("agy paid credits enabled".into());
                }
            }
            cmd.args([
                "--model",
                model,
                "--effort",
                effort,
                "--mode",
                "plan",
                "--sandbox",
                "--disable-slash-commands",
                "--settings",
                r#"{"useG1Credits":false}"#,
                "--output-format",
                "json",
                "--print",
                "-",
            ])
        }
        "codex" => cmd.args([
            "exec",
            "--sandbox",
            "read-only",
            "--ephemeral",
            "--model",
            model,
            "--config",
            &format!("model_reasoning_effort='{effort}'"),
            "-",
        ]),
        _ => return Err("unsupported reviewer".into()),
    };
    for dir in directories {
        cmd.arg("--add-dir").arg(dir);
    }
    let mut output = tempfile::tempfile().map_err(|e| e.to_string())?;
    let mut child = cmd
        .process_group(0)
        .stdin(input)
        .stdout(output.try_clone().map_err(|e| e.to_string())?)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "reviewer unavailable")?;
    let group = Pid::from_child(&child);
    let start = Instant::now();
    const LIMIT: u64 = 1024 * 1024;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if test_kill_process_group(group).is_ok() {
                    let _ = kill_process_group(group, Signal::KILL);
                    return Err("reviewer left running processes".into());
                }
                if !status.success() {
                    return Err("reviewer command failed".into());
                }
                break;
            }
            Ok(None)
                if start.elapsed() < Duration::from_secs(1800)
                    && output.metadata().is_ok_and(|m| m.len() <= LIMIT) =>
            {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = kill_process_group(group, Signal::KILL);
                let _ = child.wait();
                return Err("reviewer exceeded time or output limit".into());
            }
        }
    }
    output.rewind().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    output
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("reviewer output too large".into());
    }
    parse(&bytes, selection, council)
}
