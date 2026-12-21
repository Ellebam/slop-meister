use super::{Choice, Observation};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};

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

// The JSONL event stream omits the model and effort. Only the startup block
// on stderr precedes the echoed prompt, tool output and assistant messages.
fn codex(stderr: impl Read, selection: &Choice) -> ParseResult<()> {
    let mut prefix = Vec::new();
    stderr
        .take(16384)
        .read_to_end(&mut prefix)
        .map_err(|_| ParseError::new(MISSING, "missing_telemetry"))?;
    let mut lines = prefix.split(|b| *b == b'\n');
    let version = lines.find(|l| !l.starts_with(b"WARNING: ") && !l.starts_with(b"- "));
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
                if let Some(block) = open.block.take() {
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
    if matches!(current, Some(OpenFence { block: Some(_), .. })) {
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
    let mut parsed_objects = Vec::new();
    let mut saw_non_object = false;
    let mut saw_malformed_json_fence = false;
    let mut saw_ambiguous = false;
    for block in &blocks {
        let trimmed = block.body.trim();
        match serde_json::from_str::<Value>(trimmed) {
            Ok(value @ Value::Object(_)) => parsed_objects.push(value),
            Ok(_) => saw_non_object = true,
            Err(_) if block.explicit_json => saw_malformed_json_fence = true,
            Err(_) => match single_json_object(trimmed) {
                Ok(Some(value)) => parsed_objects.push(value),
                Err("ambiguous_json") => saw_ambiguous = true,
                Err("non_object_verdict") => saw_non_object = true,
                Ok(None) | Err(_) => {}
            },
        }
    }
    let outside_result = single_json_object(&outside);
    if saw_ambiguous
        || parsed_objects.len() > 1
        || (!parsed_objects.is_empty() && (saw_non_object || saw_malformed_json_fence))
        || (matches!(outside_result, Ok(Some(_)) | Err("ambiguous_json"))
            && (!parsed_objects.is_empty() || saw_non_object || saw_malformed_json_fence))
    {
        return Err(ParseError::with_response(
            "invalid reviewer result",
            "ambiguous_json",
            payload.into(),
        ));
    }
    if let Some(value) = parsed_objects.pop() {
        return match outside_result {
            Ok(None) => Ok(value),
            Err(cause) => Err(ParseError::with_response(
                "invalid reviewer result",
                cause,
                payload.into(),
            )),
            Ok(Some(_)) => unreachable!(),
        };
    }
    if saw_non_object {
        return Err(ParseError::with_response(
            "invalid reviewer result",
            "non_object_verdict",
            payload.into(),
        ));
    }
    if saw_malformed_json_fence {
        return Err(ParseError::with_response(
            "invalid reviewer result",
            "malformed_json",
            payload.into(),
        ));
    }
    match outside_result {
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
    for (bad, expected) in [
        (header.replace("gpt-6.2-sol", "other"), MODEL),
        (header.replace("high", "low"), EFFORT),
        (header.replace("reasoning effort: high\n", ""), MISSING),
        (String::new(), MISSING),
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
        model: "claude-opus-5-5".into(),
        effort: "high".into(),
        tier: "default".into(),
    };
    let settings = r#"{"type":"control_response","response":{"request_id":"settings","subtype":"success","response":{"applied":{"model":"claude-opus-5-5","effort":"high"}}}}"#;
    let result = r#"{"type":"result","subtype":"success","is_error":false,"modelUsage":{"claude-opus-5-5":{"outputTokens":42}},"structured_output":{"passed":true,"score":8}}"#;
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
        "Notes:\n```\nquoted code or notes\n```\n```json\n{\"passed\":true,\"score\":8}\n```",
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
            "```\n{\"passed\":false}\n```\n```json\n{\"passed\":true}\n```",
            "ambiguous_json",
        ),
        (
            "```json\n[1, 2]\n```\n```json\n{\"passed\":true}\n```",
            "ambiguous_json",
        ),
        (
            "```json\n{\"passed\":false\n```\n```json\n{\"passed\":true}\n```",
            "ambiguous_json",
        ),
        (
            "```\n\"not an object\"\n```\n```json\n{\"passed\":true}\n```",
            "ambiguous_json",
        ),
        (
            "```\n{\"passed\":false}\n{\"passed\":false}\n```\n```json\n{\"passed\":true}\n```",
            "ambiguous_json",
        ),
        (
            "Raw {\"passed\":true} beside\n```json\n[1, 2]\n```",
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
