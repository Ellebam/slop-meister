use crate::profile::Choice;
use regex::Regex;
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    os::unix::process::CommandExt,
    path::Path,
    sync::LazyLock,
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

pub struct RunOutcome {
    pub observation: Observation,
    pub duration: Duration,
}

#[derive(Debug)]
pub struct RunFailure {
    pub message: String,
    pub cause: &'static str,
    pub spawned: bool,
    pub duration: Duration,
    pub exit_code: Option<i32>,
    pub response: Option<String>,
    pub stdout_tail: Option<String>,
    pub stderr_tail: Option<String>,
}

impl RunFailure {
    fn pre_spawn(message: impl Into<String>) -> Box<Self> {
        Box::new(Self {
            message: message.into(),
            cause: "pre_spawn",
            spawned: false,
            duration: Duration::ZERO,
            exit_code: None,
            response: None,
            stdout_tail: None,
            stderr_tail: None,
        })
    }
}

const LOG_TAIL_BYTES: usize = 4096;
const LOG_READ_BYTES: u64 = 64 * 1024;

pub(super) fn redact_tail(text: &str) -> String {
    static CONTROLS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]|[\p{Cc}\p{Cf}&&[^\n\t]]").unwrap());
    static PRIVATE_KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)-----BEGIN [^-]*PRIVATE KEY-----(?:.*?-----END [^-]*PRIVATE KEY-----|.*)")
            .unwrap()
    });
    static CRED_URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"[A-Za-z][A-Za-z0-9+.-]*://[^/\s:@]+:[^/\s@]+@[^\s"'<>]*|op://[^\s"'<>]+"#)
            .unwrap()
    });
    static TOKEN_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"\b(?:sk-[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9_]+|github_pat_[A-Za-z0-9_]+|",
            r"glpat-[A-Za-z0-9_-]+|xox[abprs]-[A-Za-z0-9-]+|AKIA[0-9A-Z]{16}|",
            r"AIza[0-9A-Za-z_-]{20,}|notion_[A-Za-z0-9_-]+|secret_[A-Za-z0-9_-]+|",
            r"eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)?)"
        ))
        .unwrap()
    });
    static BEARER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bbearer\s+\S+").unwrap());
    static AUTH_FLAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"--(?:user|auth)(?:=|\s)(?:"(?:\\.|[^"\n])*"|'(?:\\.|[^'\n])*'|\S+)"#).unwrap()
    });
    static JSON_HEADER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?i)("(?:authorization|cookie|set-cookie|x-api-key|x-auth-token)"\s*:\s*)"(?:\\.|[^"\n])*""#,
        )
        .unwrap()
    });
    static HEADER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?im)(^[ \t]*(?:authorization|cookie|set-cookie|x-api-key|x-auth-token)\s*:\s*)[^\n\r]*"#,
        )
        .unwrap()
    });
    static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r#"(?i)(\b(?:password|passwd|passphrase|secret|credential|api[\s_-]?key|"#,
            r#"(?:access|auth|signing|private)[\s_-]*key|token|authorization|cookie|set-cookie)\b["']?\s*[:=]\s*)"#,
            r#"(?:"(?:\\.|[^"\n])*"|'(?:\\.|[^'\n])*'|\S+)"#
        ))
        .unwrap()
    });
    let clean = CONTROLS.replace_all(text, "");
    let clean = PRIVATE_KEY.replace_all(&clean, "[REDACTED]");
    let clean = CRED_URL.replace_all(&clean, "[REDACTED]");
    let clean = TOKEN_PREFIX.replace_all(&clean, "[REDACTED]");
    let clean = BEARER.replace_all(&clean, "Bearer [REDACTED]");
    let clean = AUTH_FLAG.replace_all(&clean, "[REDACTED]");
    let clean = JSON_HEADER.replace_all(&clean, "${1}\"[REDACTED]\"");
    let clean = HEADER.replace_all(&clean, "${1}[REDACTED]");
    let clean = ASSIGNMENT.replace_all(&clean, "${1}[REDACTED]");
    let start = clean.ceil_char_boundary(clean.len().saturating_sub(LOG_TAIL_BYTES));
    let tail = if start > 0 {
        clean[start..]
            .find('\n')
            .map_or(&clean[start..], |nl| &clean[start + nl + 1..])
    } else {
        &clean
    };
    tail.to_owned()
}

fn read_tail(file: &mut File, jsonl: bool) -> Option<String> {
    let len = file.metadata().ok()?.len();
    if len == 0 {
        return None;
    }
    let start = len.saturating_sub(LOG_READ_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(LOG_READ_BYTES).read_to_end(&mut bytes).ok()?;
    let raw = String::from_utf8_lossy(&bytes);
    // Drop a partial first line when seeking mid-file so a clipped header cannot lose its label.
    let aligned = if start > 0 {
        raw.find('\n').map_or("", |nl| &raw[nl + 1..])
    } else {
        raw.as_ref()
    };
    if aligned.trim().is_empty() {
        return None;
    }
    if jsonl {
        // Keep only non-tool diagnostic summaries from NDJSON streams, never raw tool output.
        let mut lines = Vec::new();
        for line in aligned.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
                let kind = val["type"].as_str().or_else(|| val["event"].as_str());
                if matches!(kind, Some("result" | "error" | "init" | "system")) {
                    if let Some(resp) = val["result"]["response"]
                        .as_str()
                        .or_else(|| val["result"]["error"].as_str())
                        .or_else(|| val["result"].as_str())
                        .or_else(|| val["error"].as_str())
                    {
                        lines.push(redact_tail(resp));
                    } else if let Some(k) = kind {
                        lines.push(format!("event:{k}"));
                    }
                }
            } else {
                lines.push(redact_tail(trimmed));
            }
        }
        let joined = lines.join("\n");
        let redacted = redact_tail(&joined);
        return (!redacted.trim().is_empty()).then_some(redacted);
    }
    let redacted = redact_tail(aligned);
    (!redacted.trim().is_empty()).then_some(redacted)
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
    "required":["passed","score","reason","findings","scenarios","guide_findings"],
    "properties":{
        "passed":{"type":"boolean"},"score":{"type":"integer"},"reason":{"type":"string"},
        "findings":rows(&["severity","file","line","title","failure","suggested_action"]),
        "scenarios":rows(&["id","status","reason"]),
        "guide_findings":rows(&["scenario","problem"])
    }})
}

pub fn execute(
    cwd: &Path,
    selection: &Choice,
    prompt: &str,
    session: Option<&crate::lock::Session>,
    directories: &[std::path::PathBuf],
) -> std::result::Result<RunOutcome, Box<RunFailure>> {
    let council = session.is_none();
    let full = session
        .map(|s| crate::resolve::full_permission(&selection.tool, &s.settings.plot))
        .transpose()
        .map_err(RunFailure::pre_spawn)?
        .unwrap_or(false);
    let mut cmd = crate::ship::child(cwd, &selection.tool).map_err(RunFailure::pre_spawn)?;
    let model = &selection.model;
    let effort = &selection.effort;
    let mut input = tempfile::tempfile().map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
    let role = if full {
        "You may run tests and builds. Do not edit the reviewed files, publish or contact anyone."
    } else {
        "Review read-only."
    };
    let prompt = format!(
        "{role} Report only JSON with passed (boolean), score (1 to 10), a short reason, findings (severity, file, line, title, failure, suggested_action), scenarios (unique id, status, reason) and guide_findings (scenario, problem). Put scratch guide wording and path notes in guide_findings, separate from product findings. Use pass only for tests you ran successfully, fail for failures including setup errors, and could_not_run for unrun tests. Do not reproduce secrets, logs or private inputs.\n{prompt}"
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
    }
    .map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
    input
        .rewind()
        .map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
    let schema_file;
    match selection.tool.as_str() {
        "claude" => {
            if let Some(s) = session {
                // A frozen review checkout has no launcher files. Use the verified
                // session denies without accepting settings from the reviewed tree.
                crate::ship::workspace(s).map_err(RunFailure::pre_spawn)?;
                let text = crate::read(&s.repo().join(".claude/access-settings.json"), false)
                    .map_err(RunFailure::pre_spawn)?;
                let access: serde_json::Value = serde_json::from_str(&text)
                    .map_err(|_| RunFailure::pre_spawn("invalid Claude reviewer permissions"))?;
                let deny = access["permissions"]["deny"]
                    .as_array()
                    .filter(|a| {
                        !a.is_empty() && a.iter().all(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                    })
                    .ok_or_else(|| RunFailure::pre_spawn("missing Claude reviewer denies"))?;
                cmd.args([
                    "--setting-sources",
                    "",
                    "--disable-slash-commands",
                    "--settings",
                ])
                .arg(json!({"permissions":{"deny":deny}}).to_string());
            }
            if full {
                cmd.args([
                    "--permission-mode",
                    "bypassPermissions",
                    "--tools",
                    "Bash,Read,Grep,Glob",
                ]);
            } else {
                cmd.args([
                    "--permission-mode",
                    if council { "auto" } else { "dontAsk" },
                    "--tools",
                    "Read,Grep,Glob",
                    "--restricted",
                ]);
            }
            cmd.args([
                "-p",
                "--model",
                model,
                "--effort",
                effort,
                "--strict-mcp-config",
                "--no-session-persistence",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
            ])
        }
        "agy" => {
            let path = Path::new(
                &std::env::var_os("HOME").ok_or_else(|| RunFailure::pre_spawn("missing HOME"))?,
            )
            .join(".gemini/antigravity-cli/settings.json");
            let absent = |e: std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
            if !path.symlink_metadata().is_err_and(absent) {
                let text = crate::read_mode(&path, slop_core::api::paths::OWN_GROUP)
                    .map_err(RunFailure::pre_spawn)?;
                let settings: serde_json::Map<String, serde_json::Value> =
                    serde_json::from_str(&text)
                        .map_err(|_| RunFailure::pre_spawn("invalid agy settings"))?;
                if settings.get("useG1Credits").is_some_and(|v| v != false) {
                    return Err(RunFailure::pre_spawn("agy paid credits enabled"));
                }
            }
            if full {
                cmd.args(["--settings",r#"{"useG1Credits":false,"toolPermission":"always-proceed","enableTerminalSandbox":false}"#]);
            } else {
                cmd.args([
                    "--mode",
                    "plan",
                    "--sandbox",
                    "--settings",
                    r#"{"useG1Credits":false}"#,
                ]);
            }
            cmd.args([
                "--model",
                model,
                "--effort",
                effort,
                "--disable-slash-commands",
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
                return Err(RunFailure::pre_spawn("invalid review directory"));
            }
            schema_file =
                tempfile::NamedTempFile::new().map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
            serde_json::to_writer(&schema_file, &schema())
                .map_err(|_| RunFailure::pre_spawn("cannot write verdict schema"))?;
            cmd.arg("exec");
            if full {
                cmd.arg("--dangerously-bypass-approvals-and-sandbox");
            } else {
                cmd.args(["--sandbox", "read-only"]);
                if session.is_some_and(|s| s.launch.directory) {
                    cmd.arg("--skip-git-repo-check");
                }
            }
            cmd.args([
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
        _ => return Err(RunFailure::pre_spawn("unsupported reviewer")),
    };
    for dir in directories {
        cmd.arg("--add-dir").arg(dir);
    }
    let mut output = tempfile::tempfile().map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
    let mut diagnostics = tempfile::tempfile().map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
    let codex = selection.tool == "codex";
    // Stream transcripts and stderr include tool results. Bound the raw data
    // separately from the verdict, never print raw streams, and persist only a
    // bounded, redacted failure record per mode in the private session folder on error.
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
        .stdout(
            output
                .try_clone()
                .map_err(|e| RunFailure::pre_spawn(e.to_string()))?,
        )
        .stderr(
            diagnostics
                .try_clone()
                .map_err(|e| RunFailure::pre_spawn(e.to_string()))?,
        )
        .spawn()
        .map_err(|_| RunFailure::pre_spawn("reviewer unavailable"))?;
    let group = Pid::from_child(&child);
    let start = Instant::now();
    let fail = |message: &str,
                cause: &'static str,
                exit_code: Option<i32>,
                response: Option<String>,
                output: &mut File,
                diagnostics: &mut File| {
        let redacted_response = response
            .map(|r| redact_tail(&r))
            .filter(|r| !r.trim().is_empty());
        let stdout_tail = if redacted_response.is_some() {
            None
        } else {
            read_tail(output, !codex)
        };
        Box::new(RunFailure {
            message: message.into(),
            cause,
            spawned: true,
            duration: start.elapsed(),
            exit_code,
            response: redacted_response,
            stdout_tail,
            stderr_tail: read_tail(diagnostics, false),
        })
    };
    let exit_code;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if test_kill_process_group(group).is_ok() {
                    let _ = kill_process_group(group, Signal::KILL);
                    return Err(fail(
                        "reviewer left running processes",
                        "leftover_processes",
                        status.code(),
                        None,
                        &mut output,
                        &mut diagnostics,
                    ));
                }
                if !status.success() {
                    return Err(fail(
                        "reviewer command failed",
                        "command_failed",
                        status.code(),
                        None,
                        &mut output,
                        &mut diagnostics,
                    ));
                }
                exit_code = status.code();
                break;
            }
            Ok(None) if start.elapsed() < Duration::from_secs(1800) && within_limits() => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = kill_process_group(group, Signal::KILL);
                let _ = child.wait();
                return Err(fail(
                    "reviewer exceeded time or output limit",
                    "limit_exceeded",
                    None,
                    None,
                    &mut output,
                    &mut diagnostics,
                ));
            }
        }
    }
    if !within_limits() {
        return Err(fail(
            "reviewer output too large",
            "limit_exceeded",
            exit_code,
            None,
            &mut output,
            &mut diagnostics,
        ));
    }
    output.rewind().map_err(|e| {
        fail(
            &e.to_string(),
            "read_error",
            exit_code,
            None,
            &mut output,
            &mut diagnostics,
        )
    })?;
    diagnostics.rewind().map_err(|e| {
        fail(
            &e.to_string(),
            "read_error",
            exit_code,
            None,
            &mut output,
            &mut diagnostics,
        )
    })?;
    let parsed = {
        let stdout_reader = output.try_clone().map_err(|e| {
            fail(
                &e.to_string(),
                "read_error",
                exit_code,
                None,
                &mut output,
                &mut diagnostics,
            )
        })?;
        let stderr_reader = diagnostics.try_clone().map_err(|e| {
            fail(
                &e.to_string(),
                "read_error",
                exit_code,
                None,
                &mut output,
                &mut diagnostics,
            )
        })?;
        telemetry::parse(
            stdout_reader.take(STREAM_LIMIT),
            stderr_reader,
            selection,
            council,
        )
    };
    match parsed {
        Ok(observation) => Ok(RunOutcome {
            observation,
            duration: start.elapsed(),
        }),
        Err(err) => Err(fail(
            err.message,
            err.cause,
            exit_code,
            err.response,
            &mut output,
            &mut diagnostics,
        )),
    }
}

#[test]
fn redact_tail_masks_multi_value_headers_and_keeps_ordinary_text() {
    let input = concat!(
        "\x1b[31moutputTokens=42\x1b[0m https://example.invalid/run\n",
        "Cookie: a=1; session=secret-cookie-2\n",
        "Authorization: Basic dXNlcjpwYXNz extra\n",
        "{\"authorization\":\"Basic json-secret\",\"outputTokens\":99,\"url\":\"https://example.invalid/ok\"}\n",
        "Bearer tok-123 and api_key: \"secret\\\"part2\" and private_key=pk-888 and ghp_secret999\n",
        "--user \"alice:space pass\" https://alice:pw99@example.invalid/path op://vault/item/pw\n",
        "-----BEGIN PRIVATE KEY-----\nabc123\n-----END PRIVATE KEY-----\n"
    );
    let clean = redact_tail(input);
    assert!(clean.contains("outputTokens=42"), "{clean}");
    assert!(clean.contains("https://example.invalid/run"), "{clean}");
    assert!(clean.contains("\"outputTokens\":99"), "{clean}");
    assert!(clean.contains("https://example.invalid/ok"), "{clean}");
    for leaked in [
        "\x1b",
        "secret-cookie-2",
        "dXNlcjpwYXNz",
        "extra",
        "json-secret",
        "tok-123",
        "part2",
        "pk-888",
        "space pass",
        "ghp_secret999",
        "pw99",
        "vault/item",
        "abc123",
    ] {
        assert!(!clean.contains(leaked), "leaked {leaked} in {clean}");
    }

    // Seeking mid-file drops the partial first line so a clipped header cannot leak its tail.
    let mut big = tempfile::tempfile().unwrap();
    let pad = "a".repeat((LOG_READ_BYTES as usize) + 128);
    writeln!(big, "{pad}Authorization: Basic clipped-secret-xyz").unwrap();
    writeln!(big, "safe trailing line").unwrap();
    let tail = read_tail(&mut big, false).unwrap();
    assert!(!tail.contains("clipped-secret-xyz"), "{tail}");
    assert!(tail.contains("safe trailing line"), "{tail}");
}
