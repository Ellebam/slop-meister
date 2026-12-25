use super::{Choice, Observation};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    sync::LazyLock,
};

pub(super) const LIMIT: u64 = 1024 * 1024;
const MISSING: &str = "missing review telemetry";
const MODEL: &str = "observed review model mismatch";
const EFFORT: &str = "observed review effort mismatch";

#[derive(Debug)]
pub(super) struct ParseError {
    pub(super) message: &'static str,
    pub(super) cause: &'static str,
    pub(super) response: Option<String>,
}

impl ParseError {
    fn new(message: &'static str, cause: &'static str) -> Self {
        Self {
            message,
            cause,
            response: None,
        }
    }

    fn with_response(message: &'static str, cause: &'static str, response: String) -> Self {
        Self {
            message,
            cause,
            response: Some(response),
        }
    }
}

type ParseResult<T> = std::result::Result<T, ParseError>;

fn verify(selection: &Choice, model: &str, effort: &str) -> ParseResult<()> {
    if model != selection.model {
        return Err(ParseError::new(MODEL, "model_mismatch"));
    }
    if effort != selection.effort {
        return Err(ParseError::new(EFFORT, "effort_mismatch"));
    }
    Ok(())
}

// Codex ends its output with one total. The same words earlier come from the reviewer.
fn codex_total(stderr: &mut File) -> Option<u64> {
    static TOTAL: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?:^|\n)tokens used\n([\d,]+)\s*$").unwrap());
    let start = stderr.metadata().ok()?.len().saturating_sub(4096);
    stderr.seek(SeekFrom::Start(start)).ok()?;
    let mut end = Vec::new();
    stderr.read_to_end(&mut end).ok()?;
    let end = String::from_utf8_lossy(&end);
    TOTAL.captures(&end)?[1].replace(',', "").parse().ok()
}

/// The tokens a reviewer named, with null for each value that it did not name.
pub(super) fn tokens(tool: &str, stdout: &mut File, stderr: &mut File) -> Value {
    if tool == "codex" {
        return json!({"input":null,"cache_write":null,"cache_read":null,"output":null,"total":codex_total(stderr)});
    }
    let _ = stdout.rewind();
    let events = BufReader::new(stdout)
        .split(b'\n')
        .map_while(std::result::Result::ok);
    let last = events
        .filter_map(|line| serde_json::from_slice::<Value>(&line).ok())
        .filter(|event| event["type"] == "result" || event["event"] == "result")
        .last()
        .unwrap_or_default();
    let agy = &last["result"]["usage"];
    let models = last["modelUsage"].as_object();
    let sum = |claude: &str, key: &str| {
        let models = models
            .into_iter()
            .flatten()
            .map(|(_, usage)| &usage[claude]);
        let named = models.chain([&agy[key]]).filter_map(Value::as_u64);
        named.reduce(u64::saturating_add)
    };
    json!({
        "input": sum("inputTokens", "input_tokens"),
        "cache_write": sum("cacheCreationInputTokens", "cache_write_tokens"),
        "cache_read": sum("cacheReadInputTokens", "cache_read_tokens"),
        "output": sum("outputTokens", "output_tokens"),
        "total": sum("totalTokens", "total_tokens"),
    })
}

// The JSONL event stream omits the model and effort. Only the startup block
// on stderr precedes the echoed prompt, tool output and assistant messages.
fn codex(stderr: impl Read, selection: &Choice) -> ParseResult<()> {
    let mut prefix = Vec::new();
    stderr
        .take(16384)
        .read_to_end(&mut prefix)
        .map_err(|_| ParseError::new(MISSING, "missing_telemetry"))?;
    let mut lines = prefix.split(|b| *b == b'\n');
    let notices: [&[u8]; 4] = [b"WARNING: ", b"Warning: ", b"warning: ", b"- "];
    let version = lines.find(|l| !notices.iter().any(|n| l.starts_with(n)));
    if !version.is_some_and(|l| l.starts_with(b"OpenAI Codex v"))
        || lines.next() != Some(b"--------")
    {
        return Err(ParseError::new(MISSING, "missing_telemetry"));
    }
    let (mut model, mut effort) = (None, None);
    for line in lines {
        if line == b"--------" {
            return verify(
                selection,
                model.ok_or_else(|| ParseError::new(MISSING, "missing_telemetry"))?,
                effort.ok_or_else(|| ParseError::new(MISSING, "missing_telemetry"))?,
            );
        }
        let line =
            std::str::from_utf8(line).map_err(|_| ParseError::new(MISSING, "missing_telemetry"))?;
        if let Some(value) = line.strip_prefix("model: ") {
            if model.replace(value).is_some() {
                return Err(ParseError::new(MODEL, "model_mismatch"));
            }
        } else if let Some(value) = line.strip_prefix("reasoning effort: ")
            && effort.replace(value).is_some()
        {
            return Err(ParseError::new(EFFORT, "effort_mismatch"));
        }
    }
    Err(ParseError::new(MISSING, "missing_telemetry"))
}

fn parse_fence(trimmed: &str) -> Option<(u8, usize, &str)> {
    let ch = *trimmed.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = trimmed.bytes().take_while(|&b| b == ch).count();
    (len >= 3).then(|| (ch, len, trimmed[len..].trim()))
}

struct FencedBlock {
    explicit_json: bool,
    body: String,
}

struct OpenFence {
    ch: u8,
    len: usize,
    block: Option<FencedBlock>,
}

fn fenced_blocks(text: &str) -> std::result::Result<(Vec<FencedBlock>, String), &'static str> {
    let mut blocks = Vec::new();
    let mut outside = String::new();
    let mut current: Option<OpenFence> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(open) = current.as_mut() {
            if trimmed.len() >= open.len && trimmed.bytes().all(|b| b == open.ch) {
                if let Some(block) = open.block.take()
                    && (block.explicit_json || block.body.contains("\"passed\""))
                {
                    blocks.push(block);
                }
                current = None;
            } else if let Some(block) = open.block.as_mut() {
                if !block.body.is_empty() {
                    block.body.push('\n');
                }
                block.body.push_str(line);
            }
        } else if let Some((ch, len, info)) = parse_fence(trimmed) {
            let explicit_json = info.eq_ignore_ascii_case("json");
            let keep = info.is_empty() || explicit_json;
            current = Some(OpenFence {
                ch,
                len,
                block: keep.then(|| FencedBlock {
                    explicit_json,
                    body: String::new(),
                }),
            });
        } else {
            outside.push_str(line);
            outside.push('\n');
        }
    }
    if matches!(
        current,
        Some(OpenFence {
            block: Some(ref block),
            ..
        }) if block.explicit_json || block.body.contains("\"passed\"")
    ) {
        return Err("malformed_json");
    }
    Ok((blocks, outside))
}

fn looks_like_json_object_start(slice: &str) -> bool {
    let rest = slice.strip_prefix('{').unwrap_or("").trim_start();
    rest.starts_with('"') || rest.starts_with('}')
}

fn looks_like_json_array_start(slice: &str) -> bool {
    let rest = slice.strip_prefix('[').unwrap_or("").trim_start();
    matches!(
        rest.as_bytes().first(),
        Some(b'{' | b'[' | b'"' | b']' | b'-' | b'0'..=b'9')
    ) || rest.starts_with("true")
        || rest.starts_with("false")
        || rest.starts_with("null")
}

fn single_json_object(text: &str) -> std::result::Result<Option<Value>, &'static str> {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut found = None;
    let mut saw_array = false;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                let slice = &text[i..];
                let mut iter = serde_json::Deserializer::from_str(slice).into_iter::<Value>();
                match iter.next() {
                    Some(Ok(value @ Value::Object(_))) => {
                        if found.replace(value).is_some() {
                            return Err("ambiguous_json");
                        }
                        i += iter.byte_offset().max(1);
                    }
                    Some(Err(err)) if err.is_eof() || looks_like_json_object_start(slice) => {
                        return Err("malformed_json");
                    }
                    _ => i += 1,
                }
            }
            b'[' => {
                let slice = &text[i..];
                let mut iter = serde_json::Deserializer::from_str(slice).into_iter::<Value>();
                match iter.next() {
                    Some(Ok(Value::Array(_))) => {
                        saw_array = true;
                        i += iter.byte_offset().max(1);
                    }
                    Some(Err(err)) if err.is_eof() || looks_like_json_array_start(slice) => {
                        return Err("malformed_json");
                    }
                    _ => i += 1,
                }
            }
            _ => i += 1,
        }
    }
    if found.is_none() && saw_array {
        return Err("non_object_verdict");
    }
    Ok(found)
}

fn classify_unparsed(text: &str) -> &'static str {
    if text.trim().is_empty() {
        "empty_result"
    } else if text.contains('{')
        || text.contains('[')
        || text.contains("```")
        || text.contains("~~~")
    {
        "malformed_json"
    } else {
        "non_json_verdict"
    }
}

fn verdict(payload: &str) -> ParseResult<Value> {
    let text = payload.trim();
    if text.is_empty() {
        return Err(ParseError::with_response(
            "invalid reviewer result",
            "empty_result",
            payload.into(),
        ));
    }
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        return Ok(value);
    }
    let (blocks, outside) = fenced_blocks(text).map_err(|cause| {
        ParseError::with_response("invalid reviewer result", cause, payload.into())
    })?;
    if blocks.len() > 1 {
        return Err(ParseError::with_response(
            "invalid reviewer result",
            "ambiguous_json",
            payload.into(),
        ));
    }
    if let [block] = blocks.as_slice() {
        match single_json_object(&outside) {
            Ok(Some(_)) | Err("ambiguous_json") => {
                return Err(ParseError::with_response(
                    "invalid reviewer result",
                    "ambiguous_json",
                    payload.into(),
                ));
            }
            Err(cause) => {
                return Err(ParseError::with_response(
                    "invalid reviewer result",
                    cause,
                    payload.into(),
                ));
            }
            Ok(None) => {}
        }
        return match serde_json::from_str::<Value>(block.body.trim()) {
            Ok(value @ Value::Object(_)) => Ok(value),
            Ok(value) if block.explicit_json => Ok(value),
            Err(_) if block.explicit_json => Err(ParseError::with_response(
                "invalid reviewer result",
                "malformed_json",
                payload.into(),
            )),
            _ => Err(ParseError::with_response(
                "invalid reviewer result",
                "ambiguous_json",
                payload.into(),
            )),
        };
    }
    match single_json_object(&outside) {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err(ParseError::with_response(
            "invalid reviewer result",
            classify_unparsed(text),
            payload.into(),
        )),
        Err(cause) => Err(ParseError::with_response(
            "invalid reviewer result",
            cause,
            payload.into(),
        )),
    }
}

fn stream(stdout: impl Read, selection: &Choice) -> ParseResult<(Value, Option<String>)> {
    let claude = selection.tool == "claude";
    let mut verified = false;
    let mut result = None;
    for line in BufReader::new(stdout).split(b'\n') {
        let line = line.map_err(|_| ParseError::new("cannot read review", "read_error"))?;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let event: Value = serde_json::from_slice(&line)
            .map_err(|_| ParseError::new("invalid reviewer JSON", "invalid_stream_json"))?;
        let kind = if claude {
            &event["type"]
        } else {
            &event["event"]
        };
        match kind.as_str() {
            Some("control_response") if claude && event["response"]["request_id"] == "settings" => {
                let response = &event["response"];
                if verified || response["subtype"] != "success" {
                    return Err(ParseError::new(MISSING, "missing_telemetry"));
                }
                let applied = &response["response"]["applied"];
                verify(
                    selection,
                    applied["model"]
                        .as_str()
                        .ok_or_else(|| ParseError::new(MISSING, "missing_telemetry"))?,
                    applied["effort"]
                        .as_str()
                        .ok_or_else(|| ParseError::new(MISSING, "missing_telemetry"))?,
                )?;
                verified = true;
            }
            Some("system")
                if claude && event["subtype"] == "init" && event["model"] != selection.model =>
            {
                return Err(ParseError::new(MODEL, "model_mismatch"));
            }
            Some("assistant") if claude && event["message"]["model"] != selection.model => {
                return Err(ParseError::new(MODEL, "model_mismatch"));
            }
            Some("init") if !claude => {
                let model = event["init"]["model"]
                    .as_str()
                    .ok_or_else(|| ParseError::new(MISSING, "missing_telemetry"))?;
                // The agy model name includes its effort tier.
                verify(
                    selection,
                    model,
                    model
                        .rsplit('-')
                        .next()
                        .ok_or_else(|| ParseError::new(MISSING, "missing_telemetry"))?,
                )?;
                verified = true;
            }
            Some("result") => {
                if !verified || result.is_some() {
                    return Err(ParseError::new(MISSING, "missing_telemetry"));
                }
                if line.len() as u64 > LIMIT {
                    return Err(ParseError::new(
                        "reviewer output too large",
                        "limit_exceeded",
                    ));
                }
                if claude {
                    if event["subtype"] != "success" || event["is_error"] != false {
                        let detail = event["result"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| event.to_string());
                        return Err(ParseError::with_response(
                            "Claude review failed",
                            "reviewer_error_status",
                            detail,
                        ));
                    }
                    if event.get("model").is_some_and(|m| m != &selection.model) {
                        return Err(ParseError::new(MODEL, "model_mismatch"));
                    }
                    if event.get("effort").is_some_and(|e| e != &selection.effort) {
                        return Err(ParseError::new(EFFORT, "effort_mismatch"));
                    }
                    let usage = &event["modelUsage"][&selection.model];
                    if usage["outputTokens"].as_u64().unwrap_or_default() == 0
                        || usage
                            .get("canonicalModel")
                            .is_some_and(|m| m != &selection.model)
                    {
                        return Err(ParseError::new(MODEL, "model_mismatch"));
                    }
                    result = Some(match event.get("structured_output") {
                        Some(value) => (value.clone(), Some(value.to_string())),
                        None => {
                            let raw = event["result"].as_str().ok_or_else(|| {
                                ParseError::new("missing review result", "missing_result_event")
                            })?;
                            (verdict(raw)?, Some(raw.to_owned()))
                        }
                    });
                } else {
                    if event["result"]["status"] != "SUCCESS" {
                        let detail = event["result"]["response"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| {
                                event["result"]["error"]
                                    .as_str()
                                    .filter(|s| !s.trim().is_empty())
                            })
                            .map(str::to_owned)
                            .unwrap_or_else(|| event["result"].to_string());
                        return Err(ParseError::with_response(
                            "agy review failed",
                            "reviewer_error_status",
                            detail,
                        ));
                    }
                    let raw = event["result"]["response"].as_str().ok_or_else(|| {
                        ParseError::new("missing review result", "missing_result_event")
                    })?;
                    result = Some((verdict(raw)?, Some(raw.to_owned())));
                }
            }
            _ => {}
        }
    }
    result.ok_or_else(|| ParseError::new("missing review result", "missing_result_event"))
}

pub(super) fn parse(
    mut stdout: impl Read,
    stderr: impl Read,
    selection: &Choice,
    council: bool,
) -> ParseResult<Observation> {
    let (mut payload, raw_response) = if selection.tool == "codex" {
        codex(stderr, selection)?;
        let mut raw = String::new();
        stdout
            .read_to_string(&mut raw)
            .map_err(|_| ParseError::new("cannot read review", "read_error"))?;
        let value = serde_json::from_str(&raw).map_err(|_| {
            ParseError::with_response(
                "invalid reviewer JSON",
                classify_unparsed(&raw),
                raw.clone(),
            )
        })?;
        (value, Some(raw))
    } else {
        stream(stdout, selection)?
    };
    let Some(data) = payload.as_object_mut() else {
        return Err(ParseError::with_response(
            "invalid reviewer result",
            "non_object_verdict",
            raw_response.unwrap_or_else(|| payload.to_string()),
        ));
    };
    for (field, observed, error, cause) in [
        ("model", &selection.model, MODEL, "model_mismatch"),
        ("effort", &selection.effort, EFFORT, "effort_mismatch"),
    ] {
        if data
            .insert(field.into(), observed.clone().into())
            .is_some_and(|v| v != *observed)
        {
            return Err(ParseError {
                message: error,
                cause,
                response: raw_response,
            });
        }
    }
    // Validate before the bounded evidence projection drops non-text fields.
    let scenarios = payload["scenarios"].as_array().into_iter().flatten();
    let mut ids = std::collections::BTreeSet::new();
    for id in scenarios.clone().filter_map(|row| row["id"].as_str()) {
        let id = id.split_whitespace().collect::<Vec<_>>();
        if id.is_empty() || !ids.insert(id) {
            return Err(ParseError {
                message: "empty or duplicate scenario ID in review",
                cause: "invalid_evidence",
                response: raw_response,
            });
        }
    }
    if std::iter::once(&payload)
        .chain(scenarios)
        .chain(payload["findings"].as_array().into_iter().flatten())
        .any(|row| row.get("reason").is_some_and(|v| !v.is_string()))
        || payload.get("reasons").is_some_and(|v| {
            v.as_array()
                .is_none_or(|rows| rows.iter().any(|r| !r.is_string()))
        })
    {
        return Err(ParseError {
            message: "invalid review reason, expected text",
            cause: "invalid_evidence",
            response: raw_response,
        });
    }
    if payload["scenarios"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|row| row.get("status").is_some_and(|v| !v.is_string()))
    {
        return Err(ParseError {
            message: "invalid scenario status, expected text",
            cause: "invalid_evidence",
            response: raw_response,
        });
    }
    let response: Observation = serde_json::from_value(payload).map_err(|_| ParseError {
        message: "missing review verdict",
        cause: "missing_verdict_field",
        response: raw_response.clone(),
    })?;
    if council && !matches!(response.score, Some(1..=10)) {
        return Err(ParseError {
            message: "invalid council score",
            cause: "invalid_evidence",
            response: raw_response,
        });
    }
    Ok(response)
}

#[test]
fn codex_requires_the_startup_header_even_if_the_reply_claims_the_pin() {
    let choice = Choice {
        tool: "codex".into(),
        model: "gpt-6.2-sol".into(),
        effort: "high".into(),
        tier: "default".into(),
    };
    let reply = br#"{"model":"gpt-6.2-sol","effort":"high","passed":true}"#;
    let header = "OpenAI Codex v0.177.1\n--------\nworkdir: .\nmodel: gpt-6.2-sol\nprovider: openai\nsandbox: read-only\nreasoning effort: high\n--------\n";
    let check = |text: &str| parse(&reply[..], text.as_bytes(), &choice, false);
    assert!(check(header).unwrap().passed);
    // Codex 0.180.0 prints this line before its header.
    let notice =
        "Warning: -c/--config for model_reasoning_effort is deprecated. Use --effort <LEVEL>.\n";
    assert!(check(&format!("{notice}{header}")).unwrap().passed);
    // Codex 0.177.1 prints this line in a folder that it does not trust.
    let untrusted = "warning: Untrusted project-local configuration is disabled\n";
    assert!(check(&format!("{untrusted}{header}")).unwrap().passed);
    for (bad, expected) in [
        (header.replace("gpt-6.2-sol", "other"), MODEL),
        (format!("note: another first line\n{header}"), MISSING),
        (header.replace("high", "low"), EFFORT),
        (header.replace("reasoning effort: high\n", ""), MISSING),
        (String::new(), MISSING),
        (notice.into(), MISSING),
    ] {
        assert_eq!(
            check(&format!("{bad}user\n{header}")).unwrap_err().message,
            expected
        );
    }
}

#[test]
fn claude_requires_applied_settings_and_usage_for_the_selected_model() {
    let choice = Choice {
        tool: "claude".into(),
        model: "claude-opus-5-6".into(),
        effort: "high".into(),
        tier: "default".into(),
    };
    let settings = r#"{"type":"control_response","response":{"request_id":"settings","subtype":"success","response":{"applied":{"model":"claude-opus-5-6","effort":"high"}}}}"#;
    let result = r#"{"type":"result","subtype":"success","is_error":false,"modelUsage":{"claude-opus-5-6":{"outputTokens":42}},"structured_output":{"passed":true,"score":8}}"#;
    let check = |config: &str, output: &str| {
        parse(
            format!("{config}\n{output}").as_bytes(),
            std::io::empty(),
            &choice,
            true,
        )
    };
    assert_eq!(check(settings, result).unwrap().score, Some(8));
    assert_eq!(
        check(&settings.replace("high", "low"), result)
            .unwrap_err()
            .message,
        EFFORT
    );
    assert_eq!(
        check(&settings.replace("opus", "other"), result)
            .unwrap_err()
            .message,
        MODEL
    );
    assert_eq!(
        check(settings, &result.replace("opus", "other"))
            .unwrap_err()
            .message,
        MODEL
    );
    assert_eq!(check("{}", result).unwrap_err().message, MISSING);
    assert_eq!(
        check(settings, &result.replace("42", "0"))
            .unwrap_err()
            .message,
        MODEL
    );
}

#[test]
fn verdict_extracts_single_json_and_classifies_refusals() {
    let choice = Choice {
        tool: "agy".into(),
        model: "gemini-4-neon-high".into(),
        effort: "high".into(),
        tier: "default".into(),
    };
    let run = |response: &str| {
        let init = r#"{"event":"init","init":{"model":"gemini-4-neon-high"}}"#;
        let res =
            serde_json::json!({"event":"result","result":{"status":"SUCCESS","response":response}});
        parse(
            format!("{init}\n\n{res}\n").as_bytes(),
            std::io::empty(),
            &choice,
            false,
        )
    };
    for wrapped in [
        "Ran checks:\n```sh\ncargo test\n```\nVerdict:\n```JSON\n{\"passed\":true,\"score\":9}\n```\nDone.",
        "Notes:\n```\nlet pending = [];\n```\n{\"passed\":true,\"score\":8}",
        "Summary:\n~~~json\n{\"passed\":true,\"score\":8}\n~~~",
        "Checked fn f() { x(); } and verdict is {\"passed\":true,\"reason\":\"ok {brace}\"} thanks.",
    ] {
        assert!(run(wrapped).unwrap().passed, "{wrapped}");
    }
    for (bad, expected_cause) in [
        ("   ", "empty_result"),
        (
            "Completed simulator checks without JSON.",
            "non_json_verdict",
        ),
        ("{\"passed\":true", "malformed_json"),
        (
            "{\"passed\":false,\"nested\":{\"passed\":true},\"reason\":\"cut",
            "malformed_json",
        ),
        ("[{\"passed\":true}", "malformed_json"),
        ("Summary: [{\"passed\":true}]", "non_object_verdict"),
        ("```json\n{\"passed\":true}", "malformed_json"),
        ("[1, 2, 3]", "non_object_verdict"),
        (
            "```json\n{\"passed\":false}\n```\n```json\n{\"passed\":true}\n```",
            "ambiguous_json",
        ),
        (
            "````json\n{\"passed\":false}\n````\n```json\n{\"passed\":true}\n```",
            "ambiguous_json",
        ),
        (
            "```\n{\"passed\":false\n```\n{\"passed\":true,\"score\":8}",
            "ambiguous_json",
        ),
        (
            "```\n[1, 2]\n{\"passed\":true,\"score\":8}\n```",
            "ambiguous_json",
        ),
        (
            "Raw {\"passed\":false} and\n```json\n{\"passed\":true}\n```",
            "ambiguous_json",
        ),
        (
            "Quoted {\"passed\":false} then {\"passed\":true}",
            "ambiguous_json",
        ),
    ] {
        let err = run(bad).unwrap_err();
        assert_eq!(err.message, "invalid reviewer result", "{bad}");
        assert_eq!(err.cause, expected_cause, "{bad}");
        assert!(err.response.is_some(), "{bad}");
    }

    // Empty response on error status falls back to the error field.
    let init = r#"{"event":"init","init":{"model":"gemini-4-neon-high"}}"#;
    let err_event =
        r#"{"event":"result","result":{"status":"ERROR","response":"  ","error":"rate limited"}}"#;
    let err = parse(
        format!("{init}\n{err_event}\n").as_bytes(),
        std::io::empty(),
        &choice,
        false,
    )
    .unwrap_err();
    assert_eq!(err.cause, "reviewer_error_status");
    assert_eq!(err.response.as_deref(), Some("rate limited"));

    // Codex stdout parse errors classify empty, prose, and malformed JSON separately.
    let codex_choice = Choice {
        tool: "codex".into(),
        model: "gpt-6.2-sol".into(),
        effort: "high".into(),
        tier: "default".into(),
    };
    let header = "OpenAI Codex v0.177.1\n--------\nworkdir: .\nmodel: gpt-6.2-sol\nreasoning effort: high\n--------\n";
    for (stdout, expected_cause) in [
        ("", "empty_result"),
        ("No JSON here", "non_json_verdict"),
        ("{\"passed\":true", "malformed_json"),
    ] {
        let err = parse(stdout.as_bytes(), header.as_bytes(), &codex_choice, false).unwrap_err();
        assert_eq!(err.message, "invalid reviewer JSON", "{stdout}");
        assert_eq!(err.cause, expected_cause, "{stdout}");
    }
}

#[test]
fn agy_names_its_tokens_in_the_result() {
    use std::io::Write;
    let usage = json!({"input_tokens":168601,"output_tokens":53153,"thinking_tokens":29931,"cache_read_tokens":2873265,"total_tokens":221754});
    let [mut stdout, mut stderr] = [(); 2].map(|()| tempfile::tempfile().unwrap());
    let event = json!({"event":"result","result":{"status":"SUCCESS","usage":usage}});
    writeln!(stdout, "{event}").unwrap();
    assert_eq!(
        tokens("agy", &mut stdout, &mut stderr),
        json!({"input":168601,"cache_write":null,"cache_read":2873265,"output":53153,"total":221754})
    );
}
