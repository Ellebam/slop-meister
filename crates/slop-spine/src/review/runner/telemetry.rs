use super::{Choice, Observation, Result};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};

pub(super) const LIMIT: u64 = 1024 * 1024;
const MISSING: &str = "missing review telemetry";
const MODEL: &str = "observed review model mismatch";
const EFFORT: &str = "observed review effort mismatch";

fn verify(selection: &Choice, model: &str, effort: &str) -> Result<()> {
    if model != selection.model {
        return Err(MODEL.into());
    }
    if effort != selection.effort {
        return Err(EFFORT.into());
    }
    Ok(())
}

// The JSONL event stream omits the model and effort. Only the startup block
// on stderr precedes the echoed prompt, tool output and assistant messages.
fn codex(stderr: impl Read, selection: &Choice) -> Result<()> {
    let mut prefix = Vec::new();
    stderr
        .take(16384)
        .read_to_end(&mut prefix)
        .map_err(|_| MISSING)?;
    let mut lines = prefix.split(|b| *b == b'\n');
    let version = lines.find(|l| !l.starts_with(b"WARNING: ") && !l.starts_with(b"- "));
    if !version.is_some_and(|l| l.starts_with(b"OpenAI Codex v"))
        || lines.next() != Some(b"--------")
    {
        return Err(MISSING.into());
    }
    let (mut model, mut effort) = (None, None);
    for line in lines {
        if line == b"--------" {
            return verify(selection, model.ok_or(MISSING)?, effort.ok_or(MISSING)?);
        }
        let line = std::str::from_utf8(line).map_err(|_| MISSING)?;
        if let Some(value) = line.strip_prefix("model: ") {
            if model.replace(value).is_some() {
                return Err(MODEL.into());
            }
        } else if let Some(value) = line.strip_prefix("reasoning effort: ")
            && effort.replace(value).is_some()
        {
            return Err(EFFORT.into());
        }
    }
    Err(MISSING.into())
}

fn verdict(payload: &str) -> Result<Value> {
    let text = payload.trim();
    let json = text
        .strip_prefix("```json")
        .or_else(|| text.strip_prefix("```"))
        .and_then(|v| v.strip_suffix("```"))
        .unwrap_or(text);
    serde_json::from_str(json).map_err(|_| "invalid reviewer result".into())
}

fn stream(stdout: impl Read, selection: &Choice) -> Result<Value> {
    let claude = selection.tool == "claude";
    let mut verified = false;
    let mut result = None;
    for line in BufReader::new(stdout).split(b'\n') {
        let line = line.map_err(|_| "cannot read review")?;
        let event: Value = serde_json::from_slice(&line).map_err(|_| "invalid reviewer JSON")?;
        let kind = if claude {
            &event["type"]
        } else {
            &event["event"]
        };
        match kind.as_str() {
            Some("control_response") if claude && event["response"]["request_id"] == "settings" => {
                let response = &event["response"];
                if verified || response["subtype"] != "success" {
                    return Err(MISSING.into());
                }
                let applied = &response["response"]["applied"];
                verify(
                    selection,
                    applied["model"].as_str().ok_or(MISSING)?,
                    applied["effort"].as_str().ok_or(MISSING)?,
                )?;
                verified = true;
            }
            Some("system")
                if claude && event["subtype"] == "init" && event["model"] != selection.model =>
            {
                return Err(MODEL.into());
            }
            Some("assistant") if claude && event["message"]["model"] != selection.model => {
                return Err(MODEL.into());
            }
            Some("init") if !claude => {
                let model = event["init"]["model"].as_str().ok_or(MISSING)?;
                // The agy model name includes its effort tier.
                verify(selection, model, model.rsplit('-').next().ok_or(MISSING)?)?;
                verified = true;
            }
            Some("result") => {
                if !verified || result.is_some() {
                    return Err(MISSING.into());
                }
                if line.len() as u64 > LIMIT {
                    return Err("reviewer output too large".into());
                }
                if claude {
                    if event["subtype"] != "success" || event["is_error"] != false {
                        return Err("Claude review failed".into());
                    }
                    if event.get("model").is_some_and(|m| m != &selection.model) {
                        return Err(MODEL.into());
                    }
                    if event.get("effort").is_some_and(|e| e != &selection.effort) {
                        return Err(EFFORT.into());
                    }
                    let usage = &event["modelUsage"][&selection.model];
                    if usage["outputTokens"].as_u64().unwrap_or_default() == 0
                        || usage
                            .get("canonicalModel")
                            .is_some_and(|m| m != &selection.model)
                    {
                        return Err(MODEL.into());
                    }
                    result = Some(match event.get("structured_output") {
                        Some(value) => value.clone(),
                        None => verdict(event["result"].as_str().ok_or("missing review result")?)?,
                    });
                } else {
                    if event["result"]["status"] != "SUCCESS" {
                        return Err("agy review failed".into());
                    }
                    result = Some(verdict(
                        event["result"]["response"]
                            .as_str()
                            .ok_or("missing review result")?,
                    )?);
                }
            }
            _ => {}
        }
    }
    result.ok_or_else(|| "missing review result".into())
}

pub(super) fn parse(
    stdout: impl Read,
    stderr: impl Read,
    selection: &Choice,
    council: bool,
) -> Result<Observation> {
    let mut payload = if selection.tool == "codex" {
        codex(stderr, selection)?;
        serde_json::from_reader(BufReader::new(stdout)).map_err(|_| "invalid reviewer JSON")?
    } else {
        stream(stdout, selection)?
    };
    let data = payload.as_object_mut().ok_or("invalid reviewer result")?;
    for (field, observed, error) in [
        ("model", &selection.model, MODEL),
        ("effort", &selection.effort, EFFORT),
    ] {
        if data
            .insert(field.into(), observed.clone().into())
            .is_some_and(|v| v != *observed)
        {
            return Err(error.into());
        }
    }
    // Validate before the bounded evidence projection drops non-text fields.
    let scenarios = payload["scenarios"].as_array().into_iter().flatten();
    let mut ids = std::collections::BTreeSet::new();
    for id in scenarios.clone().filter_map(|row| row["id"].as_str()) {
        let id = id.split_whitespace().collect::<Vec<_>>();
        if id.is_empty() || !ids.insert(id) {
            return Err("empty or duplicate scenario ID in review".into());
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
        return Err("invalid review reason, expected text".into());
    }
    let response: Observation =
        serde_json::from_value(payload).map_err(|_| "missing review verdict")?;
    if council && !matches!(response.score, Some(1..=10)) {
        return Err("invalid council score".into());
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
            check(&format!("{bad}user\n{header}")).unwrap_err(),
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
        check(&settings.replace("high", "low"), result).unwrap_err(),
        EFFORT
    );
    assert_eq!(
        check(&settings.replace("opus", "other"), result).unwrap_err(),
        MODEL
    );
    assert_eq!(
        check(settings, &result.replace("opus", "other")).unwrap_err(),
        MODEL
    );
    assert_eq!(check("{}", result).unwrap_err(), MISSING);
    assert_eq!(
        check(settings, &result.replace("42", "0")).unwrap_err(),
        MODEL
    );
}
