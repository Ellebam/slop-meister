//! Prompt kinds and the requests they trigger. Prompt text never leaves this module.

use super::Interval;
use regex::Regex;
use serde_json::{Value, json};
use slop_transcripts::reader::{Details, Kind};
use std::collections::BTreeMap;
use std::sync::LazyLock;

const INJECTED: [&str; 6] = [
    "<bash-",
    "<local-command",
    "[Request interrupted",
    "<task-notification",
    "<system-reminder",
    "This session is being continued",
];

pub(super) fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("static census pattern")
}
static PASTED: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*<pasted_content[^>]*>\s*"));
static REVIEW: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^(The following is the Codex agent h|\[\d+\] (assistant|tool))"));
static NOTICE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^You have \d+ orchestration message"));
static RELAY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^(\[relay|Manager decision|Dispatcher relay|Operator order, rel)"));

pub(super) fn joined(content: &Value, only_text: bool) -> String {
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
