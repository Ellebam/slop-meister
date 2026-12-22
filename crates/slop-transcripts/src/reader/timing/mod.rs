//! Only stage times and local identities leave the native log reader.
mod events;
use super::{PASS, Unavailable, regular};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Instant,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub const STAGES: [&str; 13] = [
    "resume",
    "frame",
    "answer",
    "plan-review",
    "implement",
    "proof",
    "test-guide",
    "tester",
    "ship",
    "diff-review",
    "fix-pass",
    "accept",
    "finalize",
];

#[derive(Default)]
pub struct Timing {
    pub workspace: PathBuf,
    pub start: i64,
    pub end: i64,
    pub entered: BTreeMap<&'static str, i64>,
    pub working: BTreeMap<&'static str, u64>,
    pub resumed: bool,
    pub spine: bool,
    pub rounds: u32,
}

impl Timing {
    pub fn stage(&self) -> &'static str {
        STAGES
            .into_iter()
            .rev()
            .find(|k| self.entered.contains_key(k))
            .unwrap_or("resume")
    }

    pub fn append(&mut self, next: Self) {
        let old = self.stage();
        self.end = self.end.max(next.end);
        self.spine |= next.spine;
        self.rounds += next.rounds;
        let mut current = old;
        for stage in STAGES {
            if let Some(at) = next.entered.get(stage)
                && rank(stage) > rank(current)
            {
                self.entered.insert(stage, *at);
                current = stage;
            }
            if let Some(seconds) = next.working.get(stage) {
                *self.working.entry(current).or_default() += seconds;
            }
        }
    }
}

fn rank(stage: &str) -> usize {
    STAGES.iter().position(|s| *s == stage).unwrap()
}

#[derive(Default)]
struct Reader {
    result: Timing,
    working: bool,
    kickoff: bool,
    report: bool,
}

impl Reader {
    fn enter(&mut self, stage: &'static str) {
        let current = self.result.stage();
        if self.result.entered.is_empty() || rank(stage) > rank(current) {
            self.result.entered.insert(stage, self.result.end);
        } else if matches!(stage, "plan-review" | "diff-review" | "ship") {
            self.result.rounds += 1;
        }
    }

    fn user(&mut self, input: &str) {
        let body = input.trim();
        if body.is_empty()
            || [
                "<environment_context",
                "# AGENTS.md",
                "<user_instructions",
                "<turn_aborted",
            ]
            .iter()
            .any(|prefix| body.starts_with(prefix))
        {
            return;
        }
        if !self.kickoff {
            self.kickoff = true;
            self.result.spine = body
                .lines()
                .take(32)
                .any(|line| line.trim() == "Mode: spine");
            self.result.resumed = !self.result.spine;
            self.result.start = self.result.end;
            self.enter(if self.result.spine { "frame" } else { "resume" });
        } else if events::harvest(body) {
            self.enter("finalize");
        }
        self.working = true;
    }

    fn finish_turn(&mut self) {
        if self.report && rank(self.result.stage()) >= rank("tester") {
            self.enter("accept");
        } else if self.result.stage() == "frame" {
            self.enter("answer");
        }
        self.report = false;
        self.working = false;
    }

    fn tick(&mut self, stamp: i64) {
        let last = self.result.end;
        if self.working && stamp > last {
            *self.result.working.entry(self.result.stage()).or_default() += (stamp - last) as u64;
        }
        self.result.end = stamp.max(last);
    }
}

/// Reads one session. `head` stops at the first user message, which tells a worker launch.
/// A session that does not count is `None`. One that cannot be read to its end is an error.
pub fn read(
    path: &Path,
    bound: Option<&Path>,
    deadline: Instant,
    head: bool,
) -> Result<Option<Timing>, Unavailable> {
    let file = regular(path).map_err(|_| Unavailable)?;
    let meta = file.metadata().map_err(|_| Unavailable)?;
    if meta.nlink() != 1 {
        return Err(Unavailable);
    }
    let mut input = BufReader::new(file.take(meta.len()));
    let mut reader = Reader::default();
    if let Some(workspace) = bound {
        reader.result.workspace = workspace.into();
    }
    let mut line = Vec::new();
    while !(head && reader.kickoff) {
        if Instant::now() >= deadline {
            return Err(Unavailable);
        }
        line.clear();
        let size = (&mut input)
            .take(PASS as u64 + 1)
            .read_until(b'\n', &mut line)
            .map_err(|_| Unavailable)?;
        if size > PASS {
            return Err(Unavailable);
        }
        if size == 0 {
            break;
        }
        let row: Value = match serde_json::from_slice(&line) {
            Ok(row) => row,
            // A live session can be in the middle of its last line.
            Err(_) if !line.ends_with(b"\n") => break,
            Err(_) => return Err(Unavailable),
        };
        let kind = row["type"].as_str().ok_or(Unavailable)?;
        if kind == "session_meta" {
            let p = &row["payload"];
            if p["source"].get("subagent").is_some()
                || p["source"] == "exec"
                || p["thread_source"] == "guardian_review"
                || p["originator"] == "codex_exec"
                || p["parent_thread_id"].is_string()
            {
                return Ok(None);
            }
            reader.result.workspace = p["cwd"].as_str().ok_or(Unavailable)?.into();
        }
        if row["isSidechain"] == true || row["entrypoint"] == "sdk-cli" {
            return Ok(None);
        }
        if reader.result.workspace.as_os_str().is_empty()
            && let Some(path) = row["cwd"].as_str()
        {
            reader.result.workspace = path.into();
        }
        let Some(stamp) = row
            .get("timestamp")
            .or_else(|| row.get("created_at"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let stamp = OffsetDateTime::parse(stamp, &Rfc3339)
            .map_err(|_| Unavailable)?
            .unix_timestamp();
        if !(1..100_000_000_000).contains(&stamp) {
            return Err(Unavailable);
        }
        reader.tick(stamp);
        reader.observe(kind, &row);
    }
    let result = reader.result;
    Ok((reader.kickoff
        && result.workspace.is_absolute()
        && result.workspace.as_os_str().len() <= 4096)
        .then_some(result))
}
