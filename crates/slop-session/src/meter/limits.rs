use crate::clients;
use serde_json::{Value, json};
use slop_core::api::ledger;
use std::{path::Path, time::Duration};

const WEEK_MINUTES: u64 = 7 * 24 * 60;

/// Keeps the current percent of each weekly limit. The answer also holds account data, so copy only these fields.
pub(super) fn record(state: &Path) -> Result<(), String> {
    let answer = clients::orca_raw(&["account", "list"], Duration::from_secs(10))
        .map_err(|e| e.code().to_owned())?;
    let mut rows = vec![];
    for (name, tool) in [
        ("claude", "claude"),
        ("codex", "codex"),
        ("antigravity", "agy"),
    ] {
        let source = &answer["rateLimits"][name];
        let Some(at) = source["updatedAt"]
            .as_i64()
            .filter(|_| source["status"] == "ok")
        else {
            continue;
        };
        // agy names one limit for each group of models and repeats the first one as its own.
        let limits: Vec<(&str, &Value)> = match source["buckets"].as_array() {
            Some(groups) => groups
                .iter()
                .filter_map(|v| Some((v["group"].as_str()?, v)))
                .collect(),
            None => source
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.as_str(), v))
                .collect(),
        };
        for (limit, v) in limits {
            // A limit that nobody used yet has no reset time.
            if v["windowMinutes"] == WEEK_MINUTES
                && v["usedPercent"].is_number()
                && let Some(reset) = v["resetsAt"].as_i64()
            {
                rows.push(
                    json!({"kind":"limit","tool":tool,"limit":limit,"plan":source["planType"].as_str(),
                    "percent":v["usedPercent"],"reset":reset / 1000,"at":at / 1000}),
                );
            }
        }
    }
    ledger::record(state, &rows).map_err(|e| e.to_string())
}
