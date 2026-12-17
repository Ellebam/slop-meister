use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::sync::LazyLock;

const ROWS: usize = 8;
const BYTES: usize = 256;

// Check the entire decoded field before truncation. A partial credential is still sensitive.
fn text(value: &Value) -> Option<Value> {
    static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r#"(?x) (?i:(?:password|passwd|passphrase|token|secret|credential|api[\s_-]?key|"#,
            r#"(?:access|auth|signing)[\s_-]*key)(?:["']?\s*[:=]|\s+\S)|"#,
            r#"(?:authorization|cookie|credentials)["']?\s*[:=]|private[\s_-]*key|"#,
            r"bearer\s|--(?:user|auth)(?:=|\s)|\bsk-|gh[pousr]_|github_pat_|glpat-|",
            r"xox[abprs]-|AKIA|AIza|notion_|secret_|eyJ[\w-]+\.|://)|",
            r"[A-Za-z0-9+=]{32,}|\b[A-Z_]{3,}\s*=[^=]|[{}\\]|",
            r"\p{Cf}|[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]"
        ))
        .unwrap()
    });
    let s = value.as_str()?;
    if PRIVATE.is_match(s) {
        return Some("[REDACTED]".into());
    }
    let line = s[..s.floor_char_boundary(BYTES)]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Some(line.into())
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

// Use the same projection on fresh output and saved history. Never flatten arbitrary reviewer keys.
#[derive(Clone, Debug, Serialize)]
pub(super) struct Evidence(Map<String, Value>);

impl<'de> Deserialize<'de> for Evidence {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let input = Value::deserialize(d)?;
        let mut clean = Map::new();
        if let Some(reason) = text(&input["reason"]) {
            clean.insert("reason".into(), reason);
        }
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
            ("reasons", &[][..]),
            ("findings", findings),
            ("scenarios", scenarios),
            ("guide_findings", &["scenario", "problem"][..]),
        ] {
            if let Some(items) = input[key].as_array() {
                let rows = items
                    .iter()
                    .take(ROWS)
                    .filter_map(|v| row(v, fields))
                    .collect();
                clean.insert(key.into(), Value::Array(rows));
            }
        }
        Ok(Self(clean))
    }
}

#[test]
fn bounded_fields_mask_before_cutting_and_ignore_raw_payloads() {
    let details = serde_json::json!({
        "reason": format!("{} api key: hidden", "ok ".repeat(84)),
        "reasons": ["\u{1b}[2Jhidden", "https://user:hidden@example.invalid", "op://hidden", "-----BEGIN PRIVATE KEY-----\nhidden", "ghp_hidden", "a\nb"],
        "findings": vec![serde_json::json!({"title":"界 ".repeat(100),"extra":"hidden"}); 100],
        "scenarios": [{"id":"task-one","status":"pass","evidence":[{"quote":"hidden"}]}],
        "raw":"hidden"
    });
    let safe = serde_json::json!(serde_json::from_value::<Evidence>(details).unwrap());
    assert_eq!(safe["reason"], "[REDACTED]");
    assert_eq!(safe["reasons"][5], "a b");
    assert_eq!(safe["scenarios"][0]["id"], "task-one");
    assert_eq!(safe["findings"].as_array().unwrap().len(), ROWS);
    assert!(safe["findings"][0]["title"].as_str().unwrap().len() <= BYTES);
    assert!(!safe.to_string().contains("hidden"));
}

#[test]
fn keep_review_locations_and_comparisons() {
    for s in [
        "crates/slop-spine/src/review/pickup.rs",
        "Missing authorization check",
        "mode=diff and round == 2",
        "count = 0 is accepted",
        "refusal_does_not_authorize_or_take_an_unusable_answer",
    ] {
        assert_eq!(text(&Value::from(s)), Some(s.into()));
    }
}
