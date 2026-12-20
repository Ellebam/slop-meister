use crate::{Result, optional, profile::Choice};
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
use serde::Deserialize;
use serde_json::json;
use std::{
    io::{Read, Seek, Write},
    os::unix::process::CommandExt,
    path::Path,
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
mod telemetry;
use telemetry::LIMIT;

fn schema() -> serde_json::Value {
    let rows = |fields: &[&str]| {
        let mut properties = serde_json::Map::new();
        for &name in fields {
            let kind = if name == "line" { "integer" } else { "string" };
            properties.insert(name.into(), json!({"type":kind}));
        }
        json!({"type":"array","items":{"type":"object","properties":properties,
            "required":fields,"additionalProperties":false}})
    };
    json!({"type":"object","additionalProperties":false,
    "required":["passed","score","reason","findings","scenarios"],
    "properties":{
        "passed":{"type":"boolean"},"score":{"type":"integer"},"reason":{"type":"string"},
        "findings":rows(&["severity","file","line","title","failure","suggested_action"]),
        "scenarios":rows(&["id","status","reason"])
    }})
}

pub fn execute(
    cwd: &Path,
    selection: &Choice,
    prompt: &str,
    plot: Option<&str>,
    directories: &[std::path::PathBuf],
) -> Result<Observation> {
    let council = plot.is_none();
    let full = plot
        .map(|name| crate::resolve::full_permission(&selection.tool, name))
        .transpose()?
        .unwrap_or(false);
    let mut cmd = crate::ship::child(cwd, &selection.tool)?;
    let model = &selection.model;
    let effort = &selection.effort;
    let mut input = tempfile::tempfile().map_err(|e| e.to_string())?;
    let prompt = format!(
        "Review read-only. Report only JSON with passed (boolean), score (1 to 10), a short reason, findings (severity, file, line, title, failure, suggested_action) and scenarios (id, status, reason). Do not reproduce secrets, logs or private inputs.\n{prompt}"
    );
    let message = json!({"role":"user","content":prompt});
    match selection.tool.as_str() {
        "claude" => {
            let settings = json!({"type":"control_request","request_id":"settings","request":{"subtype":"get_settings"}});
            let user = json!({"type":"user","message":message});
            writeln!(input, "{settings}\n{user}")
        }
        "agy" => writeln!(input, "{}", json!({"event":"user","message":message})),
        _ => writeln!(input, "{prompt}"),
    }.map_err(|e| e.to_string())?;
    input.rewind().map_err(|e| e.to_string())?;
    let schema_file;
    match selection.tool.as_str() {
        "claude" => cmd.args([
            "-p",
            "--model",
            model,
            "--effort",
            effort,
            "--permission-mode",
            if full {
                "bypassPermissions"
            } else if council {
                "auto"
            } else {
                "default"
            },
            "--tools",
            "Read,Grep,Glob",
            "--restricted",
            "--strict-mcp-config",
            "--no-session-persistence",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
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
                if full {
                    r#"{"useG1Credits":false,"toolPermission":"always-proceed"}"#
                } else {
                    r#"{"useG1Credits":false}"#
                },
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--print",
                "",
            ])
        }
        "codex" => {
            if cwd.as_os_str().as_encoded_bytes().contains(&b'\n') {
                return Err("invalid review directory".into());
            }
            schema_file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
            serde_json::to_writer(&schema_file, &schema())
                .map_err(|_| "cannot write verdict schema")?;
            if full {
                cmd.args(["--ask-for-approval", "never"]);
            }
            cmd.args([
                "exec",
                "--sandbox",
                "read-only",
                "--ephemeral",
                "--color",
                "never",
                "--model",
                model,
                "--config",
                &format!("model_reasoning_effort='{effort}'"),
                "--output-schema",
            ])
            .arg(schema_file.path())
            .arg("-")
        }
        _ => return Err("unsupported reviewer".into()),
    };
    for dir in directories {
        cmd.arg("--add-dir").arg(dir);
    }
    let mut output = tempfile::tempfile().map_err(|e| e.to_string())?;
    let mut diagnostics = tempfile::tempfile().map_err(|e| e.to_string())?;
    let codex = selection.tool == "codex";
    // Stream transcripts include tool results. Bound the raw data separately
    // from the verdict and never print or persist the diagnostic stream.
    const STREAM_LIMIT: u64 = 32 * LIMIT;
    let within_limits = || {
        output
            .metadata()
            .is_ok_and(|m| m.len() <= if codex { LIMIT } else { STREAM_LIMIT })
            && diagnostics
                .metadata()
                .is_ok_and(|m| m.len() <= STREAM_LIMIT)
    };
    let mut child = cmd
        .process_group(0)
        .stdin(input)
        .stdout(output.try_clone().map_err(|e| e.to_string())?)
        .stderr(if codex {
            std::process::Stdio::from(diagnostics.try_clone().map_err(|e| e.to_string())?)
        } else {
            std::process::Stdio::null()
        })
        .spawn()
        .map_err(|_| "reviewer unavailable")?;
    let group = Pid::from_child(&child);
    let start = Instant::now();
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
            Ok(None) if start.elapsed() < Duration::from_secs(1800) && within_limits() => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = kill_process_group(group, Signal::KILL);
                let _ = child.wait();
                return Err("reviewer exceeded time or output limit".into());
            }
        }
    }
    if !within_limits() {
        return Err("reviewer output too large".into());
    }
    output.rewind().map_err(|e| e.to_string())?;
    diagnostics.rewind().map_err(|e| e.to_string())?;
    telemetry::parse(output.take(STREAM_LIMIT), diagnostics, selection, council)
}
