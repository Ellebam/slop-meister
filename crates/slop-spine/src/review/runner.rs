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

fn review_settings(s: &crate::lock::Session) -> Result<String> {
    // Restricted mode ignores local policy. Use only the launcher-pinned bytes,
    // never settings, hooks or allow rules from the candidate.
    const FILE: &str = ".claude/access-settings.json";
    const INVALID: &str = "missing or invalid Claude review policy";
    use serde_json::Value;
    fn rules(value: &Value, nonempty: bool) -> Result<&Vec<Value>> {
        value
            .as_array()
            .filter(|list| !nonempty || !list.is_empty())
            .filter(|list| {
                list.iter()
                    .all(|r| r.as_str().is_some_and(|v| !v.trim().is_empty()))
            })
            .ok_or_else(|| INVALID.into())
    }
    let path = s.repo().join(FILE);
    let text = crate::read(&path, false).map_err(|_| INVALID)?;
    let launch: serde_json::Value = s.load("state.json")?;
    if launch["files"][FILE][0] != crate::digest(&text) {
        return Err("Claude review policy changed".into());
    }
    let policy: Value = serde_json::from_str(&text).map_err(|_| INVALID)?;
    let mut deny = rules(&policy["permissions"]["deny"], true)?.clone();
    let soft = rules(&policy["autoMode"]["soft_deny"], true)?;
    deny.extend(["Bash(op)", "Bash(op *)", "Bash(slop op *)"].map(Value::from));
    let mut permissions = json!({"deny":deny});
    if let Some(ask) = policy["permissions"].get("ask") {
        permissions["ask"] = json!(rules(ask, false)?);
    }
    Ok(json!({"permissions":permissions, "autoMode":{"soft_deny":soft}}).to_string())
}

pub fn execute(
    cwd: &Path,
    selection: &Choice,
    prompt: &str,
    council: bool,
    directories: &[std::path::PathBuf],
) -> Result<Observation> {
    run(cwd, selection, prompt, council, directories, None)
}

pub(super) fn run(
    cwd: &Path,
    selection: &Choice,
    prompt: &str,
    council: bool,
    directories: &[std::path::PathBuf],
    guided: Option<&crate::lock::Session>,
) -> Result<Observation> {
    let mut cmd = crate::ship::child(cwd, &selection.tool)?;
    let model = &selection.model;
    let effort = &selection.effort;
    let mut input = tempfile::tempfile().map_err(|e| e.to_string())?;
    let (tools, instruction) = if let Some(session) = guided {
        cmd.arg("--settings")
            .arg(review_settings(session)?)
            .env_clear()
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            // Keep the op wrapper active without a usable broker workspace.
            .env("SLOPMEISTER_SECRET_BROKER", "1")
            .env("SLOPMEISTER_SESSION_WORKSPACE", "/dev/null");
        for key in ["HOME", "PATH", "CLAUDE_CONFIG_DIR"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        (
            "Bash,Read,Grep,Glob",
            "Use Bash for safe foreground checks from the guide in the temporary checkouts only. Do not edit reviewed files, use op or access secrets. Report skipped checks as could_not_run.",
        )
    } else {
        ("Read,Grep,Glob", "Review read-only.")
    };
    let prompt = format!(
        "{instruction} Report only JSON with passed (boolean), score (1 to 10), a short reason, findings (severity, file, line, title, failure, suggested_action) and scenarios (id, status, reason). Do not reproduce secrets, logs or private inputs.\n{prompt}"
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
            "auto",
            "--tools",
            tools,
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
                r#"{"useG1Credits":false}"#,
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
