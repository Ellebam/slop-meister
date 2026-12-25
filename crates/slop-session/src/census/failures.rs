//! Known failures of agents, by the exact error text of a tool result. The text never leaves this
//! module.

use super::prompts::pattern;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// Every tool result is searched for these plain words before the costly patterns.
static MARKS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        "no matches found|function based on alias|unrecognized subcommand|unexpected argument|required arguments|unsupported --to",
    )
});
/// An error stands at the start of its own line. A quote in a log, a note or a source file does not.
static KINDS: LazyLock<[(Regex, &str); 4]> = LazyLock::new(|| {
    [
        (
            r"(?m)^(?:zsh|\(eval\)):\d+: no matches found: ",
            "file-pattern",
        ),
        (
            r"(?m)^(?:zsh|\(eval\)):\d+: defining function based on alias",
            "shell-alias",
        ),
        // Other programs use the same words, so the usage below them must name our command.
        (
            r"(?m)^error: (?:unrecognized subcommand|unexpected argument|the following required arguments).*(?:\n(?:[^U\n].*)?){0,20}?\nUsage: (?:ikarus|slop) ",
            "ikarus-command",
        ),
        (
            r#"(?m)^(?:\{.*|\s*)"error":\s*"unsupported --to target format"#,
            "mail-address",
        ),
    ]
    .map(|(text, kind)| (pattern(text), kind))
});

/// Codex can pack command output into JSON.
static PACKED: LazyLock<Regex> = LazyLock::new(|| pattern(r#""output":\s*("(?:[^"\\]|\\.)*")"#));

/// A resumed session repeats old results with their call and time in its new log.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Failure {
    pub(super) call: String,
    pub(super) time: Option<i128>,
    pub(super) kind: &'static str,
}

/// The known failures of one log, each kind once per tool call.
#[derive(Default)]
pub(super) struct Failures(pub(super) Vec<Failure>);

impl Failures {
    pub(super) fn observe(&mut self, client: &str, row: &Value) {
        let payload = &row["payload"];
        let output = matches!(
            payload["type"].as_str(),
            Some("custom_tool_call_output" | "function_call_output")
        );
        match client {
            "claude" if row["type"] == "user" => {
                let parts = row["message"]["content"].as_array().into_iter().flatten();
                for part in parts.filter(|part| part["type"] == "tool_result") {
                    self.result(&part["tool_use_id"], row, &part["content"]);
                }
            }
            "codex" if row["type"] == "response_item" && output => {
                self.result(&payload["call_id"], row, &payload["output"])
            }
            _ => (),
        }
    }

    fn result(&mut self, id: &Value, row: &Value, content: &Value) {
        let parts = content.as_array().into_iter().flatten();
        let texts = parts.filter_map(|part| part["text"].as_str());
        let texts = content.as_str().into_iter().chain(texts);
        let mut texts: Vec<_> = texts
            .filter(|text| MARKS.is_match(text))
            .map(str::to_owned)
            .collect();
        if row["type"] == "response_item" {
            let packed = |text: &String| -> Vec<String> {
                let found = PACKED.captures_iter(text);
                found
                    .filter_map(|output| serde_json::from_str(&output[1]).ok())
                    .collect()
            };
            let inner: Vec<_> = texts.iter().flat_map(packed).collect();
            texts.extend(inner);
        }
        for (pattern, kind) in KINDS.iter() {
            if texts.iter().any(|text| pattern.is_match(text)) {
                self.0.push(Failure {
                    call: id.as_str().unwrap_or_default().to_owned(),
                    time: row["timestamp"]
                        .as_str()
                        .and_then(|t| super::stamp(t, false)),
                    kind,
                });
            }
        }
    }
}
