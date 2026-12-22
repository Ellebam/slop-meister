use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

const BUDGET: usize = 32 * 1024;
// Reserve keys, array delimiters and the five numeric omission counters.
const METADATA: usize = 512;

fn text(value: &Value) -> Option<Value> {
    let safe = super::runner::redact(value.as_str()?);
    Some(safe.split_whitespace().collect::<Vec<_>>().join(" ").into())
}

fn row(item: &Value, fields: &[&str]) -> Option<Value> {
    if item.is_string() {
        return text(item);
    }
    let mut clean = Map::new();
    for &key in fields {
        if let Some(value) = text(&item[key]) {
            clean.insert(key.into(), value);
        }
    }
    if clean.is_empty() {
        return None;
    }
    if let Some(line) = item["line"].as_u64() {
        clean.insert("line".into(), line.into());
    }
    Some(clean.into())
}

fn unrun(row: &Value) -> bool {
    matches!(
        row["status"].as_str(),
        Some("could_not_run" | "skipped" | "not_run")
    )
}

// Never flatten arbitrary reviewer keys.
#[derive(Clone, Debug, Serialize)]
pub(super) struct Evidence {
    #[serde(flatten)]
    shown: Map<String, Value>,
    // The IDs before masking, only to compare them with the guide.
    #[serde(skip)]
    ids: BTreeSet<String>,
}

impl<'de> Deserialize<'de> for Evidence {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self::project(&Value::deserialize(d)?))
    }
}

impl Evidence {
    pub(super) fn ran(&self, id: &str) -> bool {
        let rows = self.shown.get("scenarios").and_then(Value::as_array);
        rows.into_iter()
            .flatten()
            .any(|r| r["id"] == id && !unrun(r) && r["status"] != "setup_failed")
    }
    pub(super) fn tests(&self, required: &BTreeSet<String>) -> &'static str {
        let scenarios = self.shown.get("scenarios").and_then(Value::as_array);
        let rows = scenarios.map(Vec::as_slice).unwrap_or_default();
        if rows.iter().any(|r| {
            matches!(
                r["status"].as_str(),
                Some("fail" | "failed" | "setup_failed")
            )
        }) {
            "failed"
        } else if self
            .shown
            .get("omitted")
            .is_some_and(|o| o.get("scenarios").is_some())
        {
            "incomplete"
        } else if rows.iter().all(unrun) {
            "not run"
        } else if rows
            .iter()
            .all(|r| r["id"].is_string() && matches!(r["status"].as_str(), Some("pass" | "passed")))
            && required.is_subset(&self.ids)
        {
            "passed"
        } else {
            "incomplete"
        }
    }

    fn project(input: &Value) -> Self {
        let mut clean = Map::new();
        let mut omitted = Map::new();
        let mut left = BUDGET - METADATA;
        let mut keep = |value: &Value| {
            let cost = value.to_string().len() + 1;
            if cost > left {
                return false;
            }
            left -= cost;
            true
        };
        let findings = &[
            "severity",
            "file",
            "title",
            "message",
            "failure",
            "suggested_action",
            "reason",
        ][..];
        let scenarios = &["id", "status", "reason", "result"][..];
        for (key, fields) in [
            ("reason", &[][..]),
            ("reasons", &[][..]),
            ("findings", findings),
            ("scenarios", scenarios),
            ("guide_findings", &["scenario", "problem"][..]),
        ] {
            let mut lost = 0;
            if key == "reason" {
                if let Some(reason) = text(&input[key]) {
                    if keep(&reason) {
                        clean.insert(key.into(), reason);
                    } else {
                        lost = 1;
                    }
                }
            } else if let Some(items) = input[key].as_array() {
                let rows: Vec<_> = items
                    .iter()
                    .filter_map(|v| row(v, fields))
                    .filter(&mut keep)
                    .collect();
                lost = items.len() - rows.len();
                clean.insert(key.into(), Value::Array(rows));
            }
            if lost > 0 {
                omitted.insert(key.into(), lost.into());
            }
        }
        if !omitted.is_empty() {
            clean.insert("incomplete_evidence".into(), true.into());
            clean.insert("omitted".into(), Value::Object(omitted));
        }
        let rows = input["scenarios"].as_array().into_iter().flatten();
        let ids = rows.filter_map(|row| row["id"].as_str());
        let ids = ids.map(|id| id.split_whitespace().collect::<Vec<_>>().join(" "));
        Self {
            shown: clean,
            ids: ids.collect(),
        }
    }
}

#[test]
fn bounded_fields_mask_before_cutting_and_ignore_raw_payloads() {
    let details = serde_json::json!({
        "reason": format!("{} api key: hidden", "ok ".repeat(84)),
        "reasons": ["\u{1b}[2Jshown", "https://user:hidden@example.invalid", "op://hidden", "-----BEGIN PRIVATE KEY-----\nhidden", "ghp_hidden", "a\nb"],
        "findings": vec![serde_json::json!({"title":"界 ".repeat(100),"extra":"hidden"}); 100],
        "scenarios": [{"id":"task-one","status":"pass","evidence":[{"quote":"hidden"}]}],
        "raw":"hidden"
    });
    let safe = serde_json::json!(serde_json::from_value::<Evidence>(details).unwrap());
    assert_eq!(
        safe["reason"],
        format!("{}api key: [REDACTED]", "ok ".repeat(84))
    );
    assert_eq!(safe["reasons"][0], "shown");
    assert_eq!(safe["reasons"][5], "a b");
    assert_eq!(safe["scenarios"][0]["id"], "task-one");
    let kept = safe["findings"].as_array().unwrap().len();
    assert!(kept > 8 && kept < 100);
    assert_eq!(safe["omitted"]["findings"], 100 - kept);
    assert_eq!(safe["incomplete_evidence"], true);
    assert!(safe.to_string().len() <= 32 * 1024);
    assert!(safe["findings"][0]["title"].as_str().unwrap().len() > 256);
    assert!(!safe.to_string().contains("hidden"));
}

#[test]
fn keep_review_locations_and_comparisons() {
    for s in [
        "crates/slop-spine/src/review/mod.rs",
        "Missing authorization check",
        "mode=diff and line == 2",
        "count = 0 is accepted",
        "refusal_does_not_authorize_or_take_an_unusable_answer",
        r"`${HOME}` in { braces } and a \ backslash",
        "See https://example.invalid/a/hooks/pre.rs?tab=2 and http://127.0.0.1:8080/x@1",
        "commit 0e7df8981234567890abcdef1234567890abcdef",
        "aVeryLongCamelCaseFunctionNameThatKeepsGoingOnAndOn",
        "The token budget, the secret rule and the password field stay",
        // Normal words with digits after a name or an option.
        "at: src/x1/runner2.rs:118, after: 1500ms, tag: v1.2.3-rc.1, --since 2026-12-22T00:46:45Z",
        "let text = std::str::from_utf8(b); let n = 4096usize; digest: sha256:0e7df8981234",
        r#"`tag="v1.2.3"`, {"a":"","b":"plain","c":[1,2]} and {\"id\":\"0e7df898\",\"tool\":\"codex\"}"#,
        "page: https://example.invalid/x1?page=2&per_page=100 and link=//cdn.example.invalid/v2/a",
    ] {
        assert_eq!(text(&Value::from(s)), Some(s.into()));
    }
    // The border next to "token budget".
    for (s, shown) in [
        ("password is Ab3x here", "password is [REDACTED] here"),
        ("password is aBcd here", "password is [REDACTED] here"),
        ("password is ab#cd here", "password is [REDACTED] here"),
        (
            r#"The build has {"pin": "ab12", "tool": "codex"}, so the pin is old"#,
            r#"The build has {"pin": [REDACTED], "tool": "codex"}, so the pin is old"#,
        ),
    ] {
        assert_eq!(text(&Value::from(s)), Some(shown.into()));
    }
}
