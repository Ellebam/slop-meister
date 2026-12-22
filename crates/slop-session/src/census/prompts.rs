//! Prompt kinds, the requests they trigger and task rows. Prompt text never leaves this module.

use super::Interval;
use regex::Regex;
use serde_json::{Value, json};
use slop_transcripts::reader::{Details, Kind};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// Only this plot's workspace names leave the census. Another plot's name can be a field fact.
const TASK_PLOT: &str = "slopmeister";
const EDITS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
const INJECTED: [&str; 6] = [
    "<bash-",
    "<local-command",
    "[Request interrupted",
    "<task-notification",
    "<system-reminder",
    "This session is being continued",
];

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("static census pattern")
}
static PASTED: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*<pasted_content[^>]*>\s*"));
static REVIEW: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^(The following is the Codex agent h|\[\d+\] (assistant|tool))"));
static NOTICE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^You have \d+ orchestration message"));
static RELAY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^(\[relay|Manager decision|Dispatcher relay|Operator order, rel)"));
static LIGHT: LazyLock<Vec<String>> = LazyLock::new(|| {
    let table: toml::Table =
        toml::from_str(slop_spine::profile::BUILTIN).expect("built-in model table");
    let tools = table["tier"]["light"].as_table().expect("light tier");
    tools
        .values()
        .filter_map(|entry| Some(entry.get("model")?.as_str()?.to_owned()))
        .collect()
});

fn joined(content: &Value, only_text: bool) -> String {
    let parts = content.as_array().into_iter().flatten();
    parts
        .filter(|part| !only_text || part["type"] == "text")
        .map(|part| part["text"].as_str().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The prompt facts of one log.
#[derive(Default)]
pub(super) struct Prompts {
    kinds: Vec<(Option<i128>, &'static str)>,
    /// The prompt kind before each entry of `Details::events`.
    triggers: Vec<Option<&'static str>>,
    trigger: Option<&'static str>,
    goal: bool,
    edited: bool,
}

impl Prompts {
    /// Read one row after `Details` has read it.
    pub(super) fn observe(&mut self, client: &str, row: &Value, d: &Details) {
        self.triggers.resize(d.events.len(), self.trigger);
        match client {
            "claude" => self.claude(row, d),
            "codex" if row["type"] == "response_item" => self.codex(row, d),
            _ => (),
        }
    }

    fn claude(&mut self, row: &Value, d: &Details) {
        let queued = &row["attachment"];
        if row["type"] == "user" {
            let content = &row["message"]["content"];
            let results = content
                .as_array()
                .is_some_and(|parts| parts.iter().any(|part| part["type"] == "tool_result"));
            if !results && row.get("toolUseResult").is_none() {
                self.claude_prompt(row, &row["origin"], content, d);
            }
        } else if queued["type"] == "queued_command"
            && queued
                .get("commandMode")
                .is_none_or(|mode| mode == "prompt")
        {
            // A prompt sent while a turn ran.
            self.claude_prompt(row, &queued["origin"], &queued["prompt"], d);
        } else if row["type"] == "assistant"
            && (d.role == Some("subagent") || row["isSidechain"] != true)
        {
            let mut parts = row["message"]["content"].as_array().into_iter().flatten();
            self.edited |= parts.any(|part| {
                part["type"] == "tool_use"
                    && part["name"].as_str().is_some_and(|n| EDITS.contains(&n))
            });
        }
    }

    fn claude_prompt(&mut self, row: &Value, origin: &Value, content: &Value, d: &Details) {
        if row["isSidechain"] == true
            || row["isMeta"] == true
            || row["turnOrigin"] == "task_notification"
            || matches!(origin["kind"].as_str(), Some("task-notification" | "peer"))
        {
            return;
        }
        let text = content
            .as_str()
            .map_or_else(|| joined(content, true), str::to_owned);
        if !text.trim().is_empty() && !INJECTED.iter().any(|mark| text.starts_with(mark)) {
            self.prompt(row, &text, d);
        }
    }

    fn codex(&mut self, row: &Value, d: &Details) {
        let payload = &row["payload"];
        self.edited |= payload["name"] == "apply_patch";
        if payload["type"] != "message" || payload["role"] != "user" {
            return;
        }
        let text = joined(&payload["content"], false);
        let start = PASTED.replace(&text, "");
        if !text.trim().is_empty() && !start.starts_with("# AGENTS.md") && !start.starts_with('<') {
            self.prompt(row, &text, d);
        }
    }

    fn prompt(&mut self, row: &Value, text: &str, d: &Details) {
        let text = PASTED.replace(text, "");
        let text = text.trim_start();
        let kind = if d.role == Some("review") || REVIEW.is_match(text) {
            "autoreview"
        } else if NOTICE.is_match(text) {
            "notice"
        } else if RELAY.is_match(text) {
            "relay"
        } else if self.kinds.iter().any(|(_, seen)| *seen != "autoreview") {
            "operator"
        } else {
            self.goal |= crate::kickoff::has_goal(text);
            "kickoff"
        };
        let time = row["timestamp"]
            .as_str()
            .and_then(|t| super::stamp(t, false));
        self.kinds.push((time, kind));
        self.trigger = Some(kind);
    }
}

type Counts = BTreeMap<&'static str, usize>;

/// Prompts per kind and the requests each kind triggered, per week.
#[derive(Default)]
pub(super) struct Messages(BTreeMap<String, (Counts, Counts)>);

impl Messages {
    pub(super) fn add(&mut self, log: &Prompts, d: &Details, interval: &Interval) {
        for (time, kind) in &log.kinds {
            if let Some(week) = interval.week(*time) {
                *self.0.entry(week).or_default().0.entry(kind).or_default() += 1;
            }
        }
        for (event, trigger) in d.events.iter().zip(&log.triggers) {
            if event.kind == Kind::Request
                && let Some(week) = interval.week(super::time(event))
            {
                let requests = &mut self.0.entry(week).or_default().1;
                *requests.entry(trigger.unwrap_or("none")).or_default() += 1;
            }
        }
    }

    pub(super) fn report(self) -> Value {
        self.0
            .into_iter()
            .map(|(week, (messages, requests))| {
                (week, json!({"messages":messages,"requests":requests}))
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    }
}

struct Task {
    start: Option<(i128, String)>,
    active: bool,
    known: bool,
    input: Option<u64>,
    output: Option<u64>,
    goal: bool,
    helpers: bool,
}

/// One row per task workspace. Start and tokens cover every request read.
#[derive(Default)]
pub(super) struct Tasks(BTreeMap<String, Task>);

impl Tasks {
    pub(super) fn add(
        &mut self,
        (plot, role): (&str, &str),
        log: &Prompts,
        d: &Details,
        interval: &Interval,
    ) {
        let name = super::workspace(d);
        if plot != TASK_PLOT || name == plot {
            return;
        }
        let task = self.0.entry(name.to_owned()).or_insert(Task {
            start: None,
            active: false,
            known: true,
            input: Some(0),
            output: Some(0),
            goal: false,
            helpers: false,
        });
        let add = |sum: Option<u64>, n: Option<u64>| sum?.checked_add(n?);
        let mut light = false;
        for event in d.events.iter().filter(|e| e.kind == Kind::Request) {
            task.known &= event.known;
            task.input = add(task.input, event.input);
            task.output = add(task.output, event.output);
            light |= event.model.as_ref().is_some_and(|m| LIGHT.contains(m));
            if let Some((time, text)) = super::time(event).zip(event.timestamp.clone()) {
                task.active |= interval.week(Some(time)).is_some();
                if task.start.as_ref().is_none_or(|(first, _)| time < *first) {
                    task.start = Some((time, text));
                }
            }
        }
        task.goal |= log.goal && super::MAIN.contains(&role);
        task.helpers |= log.edited && role == "subagent" && light;
    }

    pub(super) fn report(self) -> Vec<Value> {
        self.0
            .into_iter()
            .filter(|(_, task)| task.active)
            .map(|(name, task)| {
                let route = match (task.goal, task.helpers) {
                    (true, true) => "goal+helpers",
                    (true, false) => "goal",
                    (false, true) => "helpers",
                    (false, false) => "plain",
                };
                json!({"name":name,"start":task.start.map(|(_, text)| text),"route":route,
                    "input":task.input.filter(|_| task.known),"output":task.output.filter(|_| task.known)})
            })
            .collect()
    }
}
