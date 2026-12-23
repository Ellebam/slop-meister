//! Vault calls and their weekly counts. Only kinds, sizes and field IDs leave the row reader.
//!
//! A vault call is one tool call whose input names the vault, or that runs with the working
//! directory inside it. One call is one result, also a command that prints several notes.

use super::Interval;
use regex::Regex;
use serde_json::{Map, Value, json};
use slop_transcripts::reader::Details;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::{fs, path::Path, sync::LazyLock};

const SEARCH: [&str; 6] = ["rg", "grep", "find", "ls", "fd", "tree"];
/// Commands that move the shell, label output or trim a listing, and never open a note.
const NEUTRAL: [&str; 11] = [
    "cd", "echo", "export", "printf", "head", "tail", "sort", "uniq", "wc", "cut", "true",
];
const LARGE_READ: usize = 8000;

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("static census pattern")
}
// Every tool input and vault result is searched for these. One pattern reads the text once.
static MARKS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\.slopmeister/vault|SLOPMEISTER_VAULT"));
static NAMES: LazyLock<Regex> = LazyLock::new(|| pattern("fields|_archived"));
/// Shell words, quoted strings whole, so a `|` inside a quoted search pattern splits nothing.
static TOKENS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?s)'[^']*'|"(?:[^"\\]|\\.)*"|&&|\|\|?|;|\n|[^'"&|;\n]+|."#));
static FIELD: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?:^|[^A-Za-z0-9_])(?:fields|_archived)/([a-z0-9][a-z0-9-]*)"));
/// A result line that starts with a field path, as search and list output print it.
static LISTED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?m)^[ \t]*(?:\S*/)?(?:fields|_archived)/([a-z0-9][a-z0-9-]*)/"));
/// A double-quoted literal in a Codex script or JSON argument.
static LITERAL: LazyLock<Regex> = LazyLock::new(|| pattern(r#""((?:[^"\\]|\\.)*)""#));

fn inside(text: &str) -> bool {
    MARKS.is_match(text)
}

fn mentions(input: &Value) -> bool {
    match input {
        Value::String(text) => inside(text),
        Value::Array(items) => items.iter().any(mentions),
        Value::Object(items) => items.values().any(mentions),
        _ => false,
    }
}

/// Every command starts with a search program, ignoring neutral ones.
fn searches(command: &str) -> bool {
    let mut parts = vec![String::new()];
    for token in TOKENS.find_iter(command).map(|m| m.as_str()) {
        if matches!(token, "&&" | "||" | "|" | ";" | "\n") {
            parts.push(String::new());
        } else {
            parts.last_mut().expect("one part").push_str(token);
        }
    }
    let mut used = parts
        .iter()
        .filter_map(|part| {
            part.split_whitespace()
                .find(|word| !word.split('/').next().is_some_and(|s| s.contains('=')))
        })
        .map(|word| word.rsplit('/').next().unwrap_or(word))
        .filter(|program| !NEUTRAL.contains(program))
        .peekable();
    used.peek().is_some() && used.all(|program| SEARCH.contains(&program))
}

fn named(target: &str) -> BTreeSet<String> {
    FIELD
        .captures_iter(target)
        .filter_map(|found| found.get(1))
        // A path may end at the field folder, as a `cd` target does. The target is JSON text, so a
        // closing quote or a line end starts with a backslash.
        .filter(|id| {
            target[id.end()..]
                .chars()
                .next()
                .is_none_or(|c| c.is_whitespace() || "/\\\"';&|)".contains(c))
        })
        .map(|id| id.as_str().to_owned())
        .collect()
}

fn decoded(literal: &str) -> String {
    serde_json::from_str(&format!("\"{literal}\"")).unwrap_or_else(|_| literal.to_owned())
}

fn listed(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    // Most results name no field. Look for the plain words before the costly patterns.
    if !NAMES.is_match(text) {
        return found;
    }
    let mut add = |text: &str| {
        let ids = LISTED.captures_iter(text).map(|line| line[1].to_owned());
        found.extend(ids);
    };
    add(text);
    // Codex packs command output into JSON with escaped line ends.
    for literal in LITERAL.find_iter(text).map(|m| m.as_str()) {
        if literal.contains("\\n") && NAMES.is_match(literal) {
            add(&decoded(&literal[1..literal.len() - 1]));
        }
    }
    found
}

struct Call {
    time: Option<i128>,
    search: bool,
    size: Option<usize>,
    error: bool,
    named: BTreeSet<String>,
    listed: BTreeSet<String>,
}

/// The vault calls of one log, matched to their results by tool call ID.
#[derive(Default)]
pub(super) struct Calls {
    list: Vec<Call>,
    pending: HashMap<String, usize>,
    seen: HashSet<String>,
}

impl Calls {
    pub(super) fn observe(&mut self, client: &str, row: &Value, d: &Details) {
        match client {
            "claude" if d.role == Some("subagent") || row["isSidechain"] != true => {
                self.claude(row)
            }
            "codex" if row["type"] == "response_item" => self.codex(row, d),
            _ => (),
        }
    }

    fn add(&mut self, id: &Value, row: &Value, search: bool, target: &str) {
        if let Some(id) = id.as_str().filter(|id| !id.is_empty()) {
            if !self.seen.insert(id.to_owned()) {
                return;
            }
            self.pending.insert(id.to_owned(), self.list.len());
        }
        self.list.push(Call {
            time: row["timestamp"]
                .as_str()
                .and_then(|t| super::stamp(t, false)),
            search,
            size: None,
            error: false,
            named: named(target),
            listed: BTreeSet::new(),
        });
    }

    fn result(&mut self, id: &Value, value: &Value, error: bool) {
        let Some(index) = id.as_str().and_then(|id| self.pending.remove(id)) else {
            return;
        };
        let text = value.as_str().map_or_else(
            || {
                let parts = value.as_array().into_iter().flatten();
                parts.filter_map(|part| part["text"].as_str()).collect()
            },
            str::to_owned,
        );
        let call = &mut self.list[index];
        call.size = Some(text.len());
        call.error = error;
        call.listed = listed(&text);
    }

    fn claude(&mut self, row: &Value) {
        for part in row["message"]["content"].as_array().into_iter().flatten() {
            if part["type"] == "tool_use" && row["type"] == "assistant" {
                let name = part["name"].as_str().unwrap_or("");
                if !matches!(name, "Read" | "Grep" | "Glob" | "Bash") {
                    continue;
                }
                let input = &part["input"];
                if !mentions(input) && !row["cwd"].as_str().is_some_and(inside) {
                    continue;
                }
                let target = input.to_string();
                let search = match name {
                    "Bash" => searches(input["command"].as_str().unwrap_or("")),
                    _ => name != "Read",
                };
                self.add(&part["id"], row, search, &target);
            } else if part["type"] == "tool_result" {
                self.result(
                    &part["tool_use_id"],
                    &part["content"],
                    part["is_error"] == true,
                );
            }
        }
    }

    fn codex(&mut self, row: &Value, d: &Details) {
        let payload = &row["payload"];
        match payload["type"].as_str() {
            Some("custom_tool_call_output" | "function_call_output") => {
                self.result(&payload["call_id"], &payload["output"], false)
            }
            Some("custom_tool_call" | "function_call") if payload["name"] != "apply_patch" => {
                let text = ["input", "arguments"]
                    .iter()
                    .find_map(|key| payload[*key].as_str().filter(|s| !s.is_empty()))
                    .unwrap_or("");
                let folder = d.cwd.as_ref().is_some_and(|p| inside(&p.to_string_lossy()));
                if !inside(text) && !folder {
                    return;
                }
                let mut commands: Vec<_> = LITERAL
                    .captures_iter(text)
                    .filter(|found| found[1].contains(' '))
                    .map(|found| decoded(&found[1]))
                    .collect();
                if commands.iter().any(|command| inside(command)) {
                    commands.retain(|command| inside(command));
                } else if commands.is_empty() {
                    commands.push(text.to_owned());
                }
                let search = commands.iter().all(|command| searches(command));
                self.add(&payload["call_id"], row, search, text);
            }
            _ => (),
        }
    }
}

/// The ID cells of the client tables in the vault index as written, or `None` without any.
pub(super) fn client_fields(root: &Path) -> Option<BTreeSet<String>> {
    let text = fs::read_to_string(root.join("fields/_INDEX.md")).ok()?;
    let mut table = false;
    let mut found = BTreeSet::new();
    for line in text.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            let title = title.trim().to_lowercase();
            table = ["engagements", "paperwork", "archived"]
                .iter()
                .any(|name| title.starts_with(name));
        } else if table && line.starts_with('|') {
            // An escaped bar belongs to its cell, and a link in the ID cell can hold one.
            let line = line.replace(r"\|", "\0");
            let cell = line.trim().trim_matches('|').split('|').nth(1);
            let ids = cell.unwrap_or_default().split('\0').map(str::trim);
            let ids = ids.filter(|id| *id != "ID" && id.contains(char::is_alphanumeric));
            found.extend(ids.map(str::to_owned));
        }
    }
    (!found.is_empty()).then_some(found)
}

fn is_id(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && text
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

#[derive(Default)]
struct Reads {
    count: usize,
    large: usize,
    no_result: usize,
}

impl Reads {
    fn add(&mut self, other: &Self) {
        self.count += other.count;
        self.large += other.large;
        self.no_result += other.no_result;
    }

    fn report(&self) -> Value {
        let share = self.large as f64 / self.count as f64;
        let share = (self.count > 0).then(|| (share * 10000.).round_ties_even() / 10000.);
        json!({"reads":self.count,"large":self.large,"share":share,"no_result":self.no_result})
    }
}

#[derive(Default)]
struct Plot {
    sizes: Vec<usize>,
    incomplete: usize,
    reads: Reads,
    /// Foreign client fields per session, named by a call and listed in a result.
    foreign: BTreeMap<String, [BTreeSet<String>; 2]>,
}

/// The weekly vault counts over all sessions, by week, client and plot.
pub(super) struct Vault {
    clients: Option<BTreeSet<String>>,
    weeks: BTreeMap<String, BTreeMap<(String, String), Plot>>,
}

impl Vault {
    pub(super) fn new(clients: Option<BTreeSet<String>>) -> Self {
        // The counts know only plain IDs.
        let plain = |ids: BTreeSet<String>| ids.into_iter().filter(|id| is_id(id)).collect();
        Self {
            clients: clients
                .map(plain)
                .filter(|ids: &BTreeSet<_>| !ids.is_empty()),
            weeks: BTreeMap::new(),
        }
    }

    pub(super) fn add(
        &mut self,
        (client, path): (&str, &Path),
        (plot, role): (&str, &str),
        calls: Calls,
        interval: &Interval,
    ) {
        let main = super::MAIN.contains(&role);
        let client_plot = self.clients.as_ref().filter(|ids| ids.contains(plot));
        if !main && (role != "subagent" || client_plot.is_none()) {
            return;
        }
        // A Claude helper log sits in <session>/subagents/ and counts under that session.
        let owner = if client == "claude" && role == "subagent" {
            path.parent()
                .and_then(Path::parent)
                .and_then(Path::file_name)
        } else {
            path.file_stem()
        };
        let owner = owner.unwrap_or_default().to_string_lossy().into_owned();
        let mut weeks: BTreeMap<String, Vec<Call>> = BTreeMap::new();
        for call in calls.list {
            if let Some(week) = interval.week(call.time) {
                weeks.entry(week).or_default().push(call);
            }
        }
        for (week, calls) in weeks {
            let key = (client.to_owned(), plot.to_owned());
            let entry = self.weeks.entry(week).or_default().entry(key).or_default();
            if main {
                for call in calls.iter().filter(|call| !call.search) {
                    match call.size {
                        Some(size) => {
                            entry.reads.count += 1;
                            entry.reads.large += usize::from(size > LARGE_READ);
                        }
                        None => entry.reads.no_result += 1,
                    }
                }
                match calls.iter().map(|call| call.size).sum::<Option<usize>>() {
                    Some(size) => entry.sizes.push(size),
                    None => entry.incomplete += 1,
                }
            }
            if let Some(ids) = client_plot {
                let foreign = entry.foreign.entry(owner.clone()).or_default();
                for call in calls.into_iter().filter(|c| c.size.is_some() && !c.error) {
                    for (all, found) in foreign.iter_mut().zip([call.named, call.listed]) {
                        all.extend(
                            found
                                .into_iter()
                                .filter(|id| id != plot && ids.contains(id)),
                        );
                    }
                }
            }
        }
    }

    pub(super) fn report(self) -> Value {
        let exposed = self.clients.is_some();
        let weeks: Map<_, _> = self
            .weeks
            .into_iter()
            .map(|(week, plots)| (week, report_week(plots, exposed)))
            .collect();
        json!({"large_read_bytes":LARGE_READ,"client_fields":self.clients.map(|ids| ids.len()),"weeks":weeks})
    }
}

fn report_week(plots: BTreeMap<(String, String), Plot>, exposed: bool) -> Value {
    let mut result = Map::new();
    for client in ["claude", "codex"] {
        let mut bytes = Map::new();
        let mut incomplete = Map::new();
        let mut reads = Map::new();
        let mut all = Reads::default();
        let mut exposure = Map::new();
        let mut sessions = 0;
        for ((_, plot), entry) in plots.iter().filter(|((name, _), _)| name == client) {
            let mut sizes = entry.sizes.clone();
            sizes.sort_unstable();
            let n = sizes.len();
            if n > 0 {
                let total: usize = sizes.iter().sum();
                bytes.insert(
                    plot.clone(),
                    json!({"sessions":n,"p50":sizes[n / 2],"p90":sizes[n * 9 / 10],"total":total}),
                );
            }
            if entry.incomplete > 0 {
                incomplete.insert(plot.clone(), entry.incomplete.into());
            }
            // Without a main session only a helper made calls, and helpers count for exposure alone.
            if n + entry.incomplete > 0 {
                all.add(&entry.reads);
                reads.insert(plot.clone(), entry.reads.report());
            }
            sessions += entry.foreign.len();
            let count = |pick: fn(&[BTreeSet<String>; 2]) -> usize| {
                let pairs: Vec<_> = entry.foreign.values().map(pick).collect();
                json!({"sessions":pairs.iter().filter(|n| **n > 0).count(),"pairs":pairs.iter().sum::<usize>()})
            };
            if entry.foreign.values().flatten().any(|ids| !ids.is_empty()) {
                // A field that a call named is not counted again as listed.
                exposure.insert(
                    plot.clone(),
                    json!({"named":count(|[named, _]| named.len()),
                        "listed":count(|[named, listed]| listed.difference(named).count())}),
                );
            }
        }
        result.insert(
            client.into(),
            json!({"bytes":bytes,"incomplete":incomplete,
                "reads":{"all":all.report(),"plots":reads},
                "exposure":exposed.then(|| json!({"client_sessions":sessions,"plots":exposure}))}),
        );
    }
    result.into()
}
