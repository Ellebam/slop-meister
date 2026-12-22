use super::{Report, Unavailable, records::MAX_IDENTITIES, regular};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct Attachment {
    pub turn: u64,
    pub kind: String,
    pub names: Vec<String>,
    pub bytes: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Request,
    Compaction,
    Limit,
}
pub struct Event {
    pub kind: Kind,
    pub timestamp: Option<String>,
    pub model: Option<String>,
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub known: bool,
}

/// Extra measurements are opt-in. Neither the session cursor nor the batch carries them.
#[derive(Default)]
pub struct Details {
    pub events: Vec<Event>,
    pub kickoff: Option<usize>,
    pub attachments: Vec<Attachment>,
    /// A long log passed the limit, so later attachments are missing.
    pub attachments_cut: bool,
    pub cwd: Option<PathBuf>,
    pub session: Option<String>,
    pub role: Option<&'static str>,
    pub model: Option<String>,
    pub startup: Option<[Option<u64>; 3]>,
    turn: u64,
    last: Option<[u8; 32]>,
    positions: BTreeMap<[u8; 32], usize>,
    names: usize,
    header: bool,
    pub(super) incomplete: bool,
}

fn label(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.:/+".contains(&c))
        })
        .map(String::from)
}

fn size(value: &Value) -> usize {
    if let Some(s) = value.as_str() {
        return s.len();
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            if v["type"] == "text" {
                v["text"].as_str()
            } else {
                v.as_str()
            }
        })
        .map(str::len)
        .sum()
}

impl Details {
    fn attachment(&mut self, a: &Value) -> Result<(), Unavailable> {
        if self.attachments_cut {
            return Ok(());
        }
        let kind = label(&a["type"]).ok_or(Unavailable)?;
        let bytes = ["content", "addedLines", "addedBlocks", "text"]
            .iter()
            .map(|k| size(&a[*k]))
            .find(|n| *n > 0)
            .unwrap_or(0);
        let mut names = vec![];
        if let Some(values) = ["names", "addedNames", "addedTypes"]
            .iter()
            .find_map(|k| a[*k].as_array().filter(|v| !v.is_empty()))
        {
            self.names += values.len();
            if self.names <= 4096 {
                names.extend(values.iter().filter_map(label))
            }
        }
        if self.names > 4096 || self.attachments.len() >= 4096 {
            self.attachments_cut = true;
            return Ok(());
        }
        self.attachments.push(Attachment {
            turn: self.turn,
            kind,
            names,
            bytes,
        });
        Ok(())
    }

    pub(super) fn observe(
        &mut self,
        row: &Value,
        request: bool,
        compact: bool,
        sub: bool,
    ) -> Result<(), Unavailable> {
        let msg = &row["message"];
        let payload = &row["payload"];
        let tag = row["type"].as_str().unwrap_or("");
        let mut input = None;
        let mut output = None;
        let mut known = true;
        let mut update = None;
        let mut event = request;
        let mut limit = false;
        if sub {
            self.role = Some("subagent")
        }
        // Claude can change folder before its first answer. The first row keeps the start folder.
        if self.cwd.is_none() {
            self.cwd = row["cwd"]
                .as_str()
                .filter(|s| s.len() <= 4096)
                .map(PathBuf::from)
        }
        match tag {
            "session_meta" if !self.header => {
                self.header = true;
                self.cwd = payload["cwd"]
                    .as_str()
                    .filter(|s| s.len() <= 4096)
                    .map(PathBuf::from);
                self.session = label(&payload["id"]);
                let source = &payload["source"];
                if source["subagent"]["other"] == "guardian" {
                    self.role = Some("review")
                } else if source.get("subagent").is_some() {
                    self.role = Some("subagent")
                } else if source == "exec" {
                    self.role = Some("exec")
                }
            }
            "turn_context" => {
                if let Some(model) = label(&payload["model"]) {
                    self.model = Some(model)
                }
            }
            "user" if self.turn == 0 && self.kickoff.is_none() => {
                self.kickoff = Some(size(&msg["content"]))
            }
            "attachment" => self.attachment(&row["attachment"])?,
            "assistant" if (sub || row["isSidechain"] != true) && msg["model"] != "<synthetic>" => {
                let key = msg["id"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .or_else(|| row["uuid"].as_str().filter(|s| !s.is_empty()))
                    .map(|s| <[u8; 32]>::from(Sha256::digest(s)));
                if self.last != key || key.is_none() {
                    self.turn += 1;
                    self.last = key
                }
                if self.session.is_none() {
                    self.session = label(&row["sessionId"])
                }
                if row["entrypoint"] == "sdk-cli" && self.role.is_none() {
                    self.role = Some("exec")
                }
                if let Some(model) = label(&msg["model"]) {
                    self.model = Some(model)
                }
                limit = row["error"] == "rate_limit";
                let u = &msg["usage"];
                if u.is_object() {
                    let counts = [
                        u["input_tokens"].as_u64(),
                        u["cache_creation_input_tokens"].as_u64(),
                        u["cache_read_input_tokens"].as_u64(),
                    ];
                    if self.turn == 1 && self.startup.is_none() {
                        self.startup = Some(counts)
                    }
                    input = counts.into_iter().try_fold(0u64, |n, v| n.checked_add(v?));
                    output = u["output_tokens"].as_u64();
                    known = key.is_some();
                    if let Some(id) = key {
                        update = self.positions.get(&id).copied();
                        if request {
                            self.positions.insert(id, self.events.len());
                        }
                    }
                }
            }
            "event_msg" if payload["type"] == "token_count" => {
                let info = &payload["info"];
                let u = &info["last_token_usage"];
                input = u["input_tokens"].as_u64();
                output = u["output_tokens"].as_u64();
                known = info["total_token_usage"]["input_tokens"].is_u64();
                event &= input != Some(0);
                limit = ["primary", "secondary"].iter().any(|k| {
                    payload["rate_limits"][*k]["used_percent"]
                        .as_f64()
                        .is_some_and(|p| p >= 100.)
                });
            }
            "PLANNER_RESPONSE" => {
                self.model = label(&row["model"]);
                input = row["input_tokens"].as_u64().and_then(|n| {
                    n.checked_add(
                        row.get("cache_read_tokens")
                            .map_or(Some(0), Value::as_u64)?,
                    )
                });
                output = row["output_tokens"].as_u64();
            }
            _ => (),
        }
        if let Some(index) = update {
            let previous = &mut self.events[index];
            previous.input = input;
            previous.output = output;
            previous.model = self.model.clone();
        }
        for (record, kind) in [
            (event, Kind::Request),
            (compact, Kind::Compaction),
            (limit, Kind::Limit),
        ] {
            if record {
                if self.events.len() >= MAX_IDENTITIES {
                    return Err(Unavailable);
                }
                let timestamp = label(if tag == "PLANNER_RESPONSE" {
                    &row["created_at"]
                } else {
                    &row["timestamp"]
                });
                self.events.push(Event {
                    kind,
                    timestamp,
                    model: self.model.clone(),
                    input,
                    output,
                    known,
                })
            }
        }
        Ok(())
    }
}

pub(super) type Each<'a> = &'a mut dyn FnMut(&Value, &Details);

/// Process a bounded number of passes on one open file, retaining no message bodies.
pub fn measure(store: &Path) -> Result<(Report, Details), Unavailable> {
    measure_rows(store, &mut |_, _| ())
}

/// `measure`, and hand each row to the caller once after `Details` has read it.
pub fn measure_rows(store: &Path, each: Each) -> Result<(Report, Details), Unavailable> {
    let file = regular(store).map_err(|_| Unavailable)?;
    let subagent = store.parent().is_some_and(|p| p.ends_with("subagents"));
    let mut details = Details::default();
    let mut cursor = vec![];
    for _ in 0..4 {
        let mut budget = 8 * super::LARGE;
        let (state, truncated) = super::scan(
            file.try_clone().map_err(|_| Unavailable)?,
            subagent,
            &cursor,
            &mut budget,
            None,
            Some((&mut details, &mut *each)),
        )?;
        let report = state.report(truncated || details.incomplete)?;
        if !truncated
            || details.incomplete
            || report.batch.cursor == cursor
            || budget >= super::LARGE
        {
            return Ok((report, details));
        }
        cursor = report.batch.cursor;
    }
    Err(Unavailable)
}
