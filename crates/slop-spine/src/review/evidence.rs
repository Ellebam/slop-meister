use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::sync::LazyLock;

const BUDGET: usize = 32 * 1024;
// Reserve keys, array delimiters and the five numeric omission counters.
const METADATA: usize = 512;

pub(super) fn available(history: &super::History) -> super::Result<usize> {
    // Leave room for the verdict envelope and the next replacement before paying for a run.
    let used = serde_json::to_vec(history)
        .map_err(|e| e.to_string())?
        .len();
    let remaining = (1024 * 1024usize).saturating_sub(used + 4096);
    if remaining < METADATA {
        return Err(
            "review history full, preserve the results and start a new task before reviewing"
                .into(),
        );
    }
    Ok(remaining.min(BUDGET))
}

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
    let line = s.split_whitespace().collect::<Vec<_>>().join(" ");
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
        Ok(Self::project(&Value::deserialize(d)?, BUDGET, false))
    }
}

pub(super) fn replay<'de, D: Deserializer<'de>>(d: D) -> Result<Evidence, D::Error> {
    Ok(Evidence::project(&Value::deserialize(d)?, BUDGET, true))
}

impl Evidence {
    pub(super) fn incomplete(&self) -> bool {
        self.0.contains_key("incomplete_evidence")
    }

    pub(super) fn fit(self, budget: usize) -> Self {
        if budget == BUDGET {
            self
        } else {
            Self::project(&Value::Object(self.0), budget, true)
        }
    }

    fn project(input: &Value, budget: usize, replay: bool) -> Self {
        let mut clean = Map::new();
        if let Some(lens @ ("clean" | "findings")) = input["security_lens"].as_str() {
            clean.insert("security_lens".into(), lens.into());
        }
        if let Some(proof @ ("proved" | "unverified")) = input["acceptance"].as_str() {
            clean.insert("acceptance".into(), proof.into());
        }
        let mut omitted = Map::new();
        let mut left = budget - METADATA;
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
        let scenarios = &["id", "status", "reason", "result", "blocker"][..];
        for (key, fields) in [
            ("reason", &[][..]),
            ("reasons", &[][..]),
            ("findings", findings),
            ("scenarios", scenarios),
            (
                "guide_findings",
                &["scenario", "problem", "kind", "file"][..],
            ),
        ] {
            let mut lost = if replay {
                input["omitted"][key].as_u64().unwrap_or(0)
            } else {
                0
            };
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
                lost = lost.saturating_add((items.len() - rows.len()) as u64);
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
        Self(clean)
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
        "crates/slop-spine/src/review/pickup.rs",
        "Missing authorization check",
        "mode=diff and round == 2",
        "count = 0 is accepted",
        "refusal_does_not_authorize_or_take_an_unusable_answer",
    ] {
        assert_eq!(text(&Value::from(s)), Some(s.into()));
    }
}

#[test]
fn repeated_large_reviews_still_fit_session_state() {
    use slop_core::api::state;
    let mut history = super::History::default();
    let mut verdict: super::Verdict = serde_json::from_value(serde_json::json!({
        "subject":"subject","code":0,"model":"model","effort":"high","tool":"test",
        "round":1,"at":1,"head":"","mode":"plan","owner":"owner",
        "findings":["ok ".repeat(10400)]
    }))
    .unwrap();
    for round in 1..=100 {
        let Ok(budget) = available(&history) else {
            break;
        };
        verdict.round = round;
        let mut next = verdict.clone();
        next.evidence = next.evidence.fit(budget);
        history.rounds.entry("plan".into()).or_default().push(next);
    }
    assert!(available(&history).is_err());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reviews.json");
    state::save(&path, &history).unwrap();
    let replay: super::History = state::load(&path).unwrap();
    let rows = &replay.rounds["plan"];
    assert!(rows.len() > 32);
    assert_eq!(rows.last().unwrap().evidence.0["omitted"]["findings"], 1);
}
