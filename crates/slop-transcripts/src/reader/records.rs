use super::{Unavailable, Usage};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) type Counts = [Option<u64>; 4];
pub(super) const MAX_IDENTITIES: usize = 65536;

pub(super) fn usage([input, output, cache_read, cache_write]: Counts) -> Usage {
    Usage {
        input,
        output,
        cache_read,
        cache_write,
    }
}

pub(super) fn add(totals: &mut Counts, counts: Counts) -> Result<(), Unavailable> {
    for (total, count) in totals.iter_mut().zip(counts) {
        if let Some(n) = count {
            *total = Some(total.unwrap_or(0).checked_add(n).ok_or(Unavailable)?);
        }
    }
    Ok(())
}

pub(super) fn codex(row: &Value) -> Result<Option<Counts>, Unavailable> {
    let payload = &row["payload"];
    if row["type"] != "event_msg" || payload["type"] != "token_count" {
        return Ok(None);
    }
    let u = &payload["info"]["total_token_usage"];
    if !u.is_object() {
        return Ok(None);
    }
    let cache = u["cached_input_tokens"].as_u64();
    let fresh = u["input_tokens"]
        .as_u64()
        .map(|n| n.checked_sub(cache.unwrap_or(0)).ok_or(Unavailable))
        .transpose()?;
    Ok(Some([fresh, u["output_tokens"].as_u64(), cache, None]))
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Summary {
    pub requests: u64,
    pub startup: Option<u64>,
    pub current: Option<u64>,
    pub peak: Option<u64>,
    pub window: Option<u64>,
    pub compactions: u64,
    pub totals: Counts,
    entries: BTreeMap<String, Counts>,
}

impl Summary {
    pub fn usage(&self) -> Result<Usage, Unavailable> {
        let mut totals = self.totals;
        for counts in self.entries.values() {
            add(&mut totals, *counts)?;
        }
        Ok(usage(totals))
    }

    fn context(&mut self, n: Option<u64>) {
        self.current = n;
        self.peak = self.peak.max(n);
    }

    fn request(&mut self, n: Option<u64>) -> Result<(), Unavailable> {
        if self.requests == 0 {
            self.startup = n;
        }
        self.requests = self.requests.checked_add(1).ok_or(Unavailable)?;
        self.context(n);
        Ok(())
    }

    fn keyed(&mut self, key: String, counts: Counts) -> Result<bool, Unavailable> {
        let fresh = self.entries.insert(key, counts).is_none();
        if self.entries.len() > MAX_IDENTITIES {
            return Err(Unavailable);
        }
        Ok(fresh)
    }

    pub fn observe(&mut self, row: &Value, subagent: bool) -> Result<(), Unavailable> {
        let msg = &row["message"];
        match row["type"].as_str() {
            Some("assistant")
                if msg["usage"].is_object()
                    && msg["model"] != "<synthetic>"
                    && (subagent || row["isSidechain"] != true) =>
            {
                let u = &msg["usage"];
                let counts = [
                    u["input_tokens"].as_u64(),
                    u["output_tokens"].as_u64(),
                    u["cache_read_input_tokens"].as_u64(),
                    u["cache_creation_input_tokens"].as_u64(),
                ];
                let id = msg["id"].as_str().filter(|s| !s.is_empty());
                if id.is_none() && row["apiBlockIndex"].as_u64().unwrap_or(0) > 0 {
                    return Ok(());
                }
                if let Some(id) = id.or_else(|| row["uuid"].as_str().filter(|s| !s.is_empty())) {
                    // A streamed update replaces the earlier count without keeping the original id.
                    let key = Sha256::digest(id.as_bytes());
                    let key = String::from_iter(key.iter().map(|b| format!("{b:02x}")));
                    if !self.keyed(key, counts)? {
                        return Ok(());
                    }
                } else {
                    add(&mut self.totals, counts)?;
                }
                let context = counts[0]
                    .and_then(|n| n.checked_add(counts[2].unwrap_or(0)))
                    .and_then(|n| n.checked_add(counts[3].unwrap_or(0)));
                self.request(context)?;
            }
            Some("PLANNER_RESPONSE") => {
                let counts = [
                    row["input_tokens"].as_u64(),
                    row["output_tokens"].as_u64(),
                    row["cache_read_tokens"].as_u64(),
                    None,
                ];
                if let Some(i) = row["step_index"].as_u64() {
                    let key = format!("step-{i}");
                    if self.entries.contains_key(&key) {
                        return Ok(());
                    }
                    self.keyed(key, counts)?;
                } else {
                    add(&mut self.totals, counts)?;
                }
                self.request(counts[0].and_then(|n| n.checked_add(counts[2].unwrap_or(0))))?;
            }
            Some("event_msg") if row["payload"]["type"] == "token_count" => {
                let info = &row["payload"]["info"];
                self.window = info["model_context_window"].as_u64().or(self.window);
                if let Some(counts) = codex(row)? {
                    if self.totals == counts {
                        return Ok(());
                    }
                    self.totals = counts;
                } else if info["last_token_usage"].is_object() {
                    let last = &info["last_token_usage"];
                    let cache = last["cached_input_tokens"].as_u64();
                    add(
                        &mut self.totals,
                        [
                            last["input_tokens"]
                                .as_u64()
                                .and_then(|n| n.checked_sub(cache.unwrap_or(0))),
                            last["output_tokens"].as_u64(),
                            cache,
                            None,
                        ],
                    )?;
                } else {
                    return Ok(());
                }
                self.request(info["last_token_usage"]["total_tokens"].as_u64())?;
            }
            Some("system") if row["subtype"] == "compact_boundary" => {
                self.peak = self.peak.max(row["compactMetadata"]["preTokens"].as_u64());
                self.compact(row["compactMetadata"]["postTokens"].as_u64())?;
            }
            Some("compacted") => self.compact(None)?,
            Some("CHECKPOINT")
                if row["source"] == "SYSTEM"
                    && row["status"] == "DONE"
                    && row["content"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("# Resuming from a compaction")) =>
            {
                self.compact(None)?
            }
            _ => (),
        }
        Ok(())
    }

    fn compact(&mut self, n: Option<u64>) -> Result<(), Unavailable> {
        self.compactions = self.compactions.checked_add(1).ok_or(Unavailable)?;
        self.context(n);
        Ok(())
    }
}
