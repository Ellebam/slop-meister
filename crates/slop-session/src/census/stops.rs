//! Actions that Claude refused, by a fixed cause. The text of a result never leaves this module.

use super::prompts::{joined, pattern};
use regex::Regex;
use serde_json::Value;
use slop_transcripts::reader::Details;
use std::sync::LazyLock;

/// Every other category counts as `other`, because its words come from the log.
const CATEGORIES: [&str; 7] = [
    "Auto-Mode Bypass",
    "Destructive or Unwanted Actions",
    "External System Writes",
    "Merge Without Review",
    "Unauthorized Access",
    "Undermining Oversight",
    "Unsanctioned Communication",
];
/// The client's own wording in a failed result. The first match counts.
static CAUSES: LazyLock<[(Regex, &str); 9]> = LazyLock::new(|| {
    [
        (r"auto mode classifier\. Reason: \[([^\]]{1,60})\]", "auto:"),
        (
            r"auto mode classifier\. Reason: The server-side",
            "auto:unexplained",
        ),
        (
            r"no verdict for \w+: auto mode reviewed this call without its leading cd",
            "auto:no-verdict-leading-cd",
        ),
        (r"gave no verdict \(error\)", "auto:no-verdict-error"),
        (r"built-in Claude Code safety check", "builtin-safety"),
        (
            r"(?s)^(?:Error: )?Permission to use \w+ (?:with command .*)?has been denied",
            DENIED,
        ),
        (
            r"User rejected tool use|The user doesn.t want to proceed",
            "user-rejected",
        ),
        (r"Blocked: sleep", "harness-sleep-block"),
        (r"CERTIFICATE_ACCESS_FAILED", "route:service-cert"),
    ]
    .map(|(text, cause)| (pattern(text), cause))
});
const DENIED: &str = "settings-deny";
/// The causes stand in the first lines of a result.
const HEAD: usize = 600;

fn cause(text: &str) -> Option<String> {
    let head = text
        .char_indices()
        .nth(HEAD)
        .map_or(text, |(n, _)| &text[..n]);
    CAUSES.iter().find_map(|(pattern, cause)| {
        // This refusal repeats the whole command before its verdict.
        let found = pattern.captures(if *cause == DENIED { text } else { head })?;
        let category = found.get(1).map_or("", |name| {
            let known = CATEGORIES.iter().find(|known| **known == name.as_str());
            known.unwrap_or(&"other")
        });
        Some(format!("{cause}{category}"))
    })
}

/// The refused actions of one log.
#[derive(Default)]
pub(super) struct Stops(pub(super) Vec<(Option<i128>, String)>);

impl Stops {
    pub(super) fn observe(&mut self, client: &str, row: &Value, d: &Details) {
        let own = d.role == Some("subagent") || row["isSidechain"] != true;
        if client != "claude" || row["type"] != "user" || !own {
            return;
        }
        let parts = row["message"]["content"].as_array().into_iter().flatten();
        for part in parts.filter(|p| p["type"] == "tool_result" && p["is_error"] == true) {
            let content = &part["content"];
            let text = content
                .as_str()
                .map_or_else(|| joined(content, false), str::to_owned);
            let time = row["timestamp"]
                .as_str()
                .and_then(|t| super::stamp(t, false));
            self.0.extend(cause(&text).map(|cause| (time, cause)));
        }
    }
}
