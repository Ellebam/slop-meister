use super::{Batch, PASS, Unavailable, regular, scan};
use serde_json::Value;
use std::path::Path;

pub struct Activity {
    pub batch: Batch,
    pub bytes: usize,
    pub facts: Facts,
}

pub struct Event {
    pub offset: u64,
    pub at: String,
    pub kind: &'static str,
    pub raw: &'static str,
    pub status: &'static str,
    pub program: Option<&'static str>,
    pub exit: Option<u8>,
    pub tokens: Option<u64>,
}

#[derive(Default)]
pub struct Facts {
    pub events: Vec<Event>,
    pub turn: &'static str,
    pub model: String,
    pub started: String,
    pub last: String,
    pub todo: Option<(usize, usize)>,
    dropped: bool,
    vault: std::path::PathBuf,
}

pub fn activity(
    store: &Path,
    cursor: &[u8],
    byte_budget: usize,
    vault: &Path,
) -> Result<Activity, Unavailable> {
    let mut facts = Facts {
        vault: vault.into(),
        ..Facts::default()
    };
    let file = regular(store).map_err(|_| Unavailable)?;
    let limit = byte_budget.min(PASS);
    let mut remaining = limit;
    let (state, truncated) = scan(
        file,
        store.parent().is_some_and(|p| p.ends_with("subagents")),
        cursor,
        &mut remaining,
        Some(&mut facts),
        None,
    )?;
    Ok(Activity {
        batch: state.batch(truncated || facts.dropped)?,
        bytes: limit - remaining,
        facts,
    })
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn ended(s: &str) -> &'static str {
    // A code block asks nothing. Its place stays, so a question above it is not the end.
    let mut fence = "";
    let mut said = String::new();
    for line in s.lines() {
        let mark = ["```", "~~~"].into_iter().find(|m| line.starts_with(m));
        match (fence, mark) {
            ("", None) => said.extend([line, "\n"]),
            ("", Some(mark)) => {
                fence = mark;
                said.push('`')
            }
            (open, Some(mark)) if open == mark => fence = "",
            _ => (),
        }
    }
    if said
        .trim_end_matches([' ', '\n', '\r', '*', '_', '~'])
        .ends_with('?')
        || said.contains("**Your call**")
        || said.contains("**Your move**")
    {
        "asks"
    } else {
        "ended"
    }
}

fn program(script: &str) -> Option<&'static str> {
    let first = script.split_whitespace().next()?.rsplit('/').next()?;
    "bash zsh sh node python python3 go git task rg cat sed ssh curl gh op npm uv slopmeister claude codex agy pytest".split_whitespace().find(|p|*p==first)
}

impl Facts {
    fn plan(&mut self, items: &Value) {
        // Antigravity writes its list as JSON text.
        let parsed = items.as_str().and_then(|t| serde_json::from_str(t).ok());
        let items: &Value = parsed.as_ref().unwrap_or(items);
        if let Some(rows) = items.as_array().filter(|a| a.len() <= 200) {
            let mut total = 0;
            let mut done = 0;
            for r in rows {
                if let Some(status) = r["status"].as_str() {
                    total += 1;
                    done += usize::from(matches!(status, "done" | "completed"));
                }
            }
            if total > 0 {
                self.todo = Some((done, total))
            }
        }
    }

    fn emit(
        &mut self,
        offset: u64,
        kind: &'static str,
        raw: &'static str,
        status: &'static str,
    ) -> Option<&mut Event> {
        if self.events.len() >= 1000 {
            self.dropped = true;
            return None;
        }
        self.events.push(Event {
            offset,
            kind,
            raw,
            status,
            at: self.last.clone(),
            program: None,
            exit: None,
            tokens: None,
        });
        self.events.last_mut()
    }

    fn tool(&mut self, offset: u64, call: &Value, raw: &'static str) {
        let input = call.get("input").unwrap_or(&call["args"]);
        let path = text(input.get("file_path").unwrap_or(&input["path"]));
        let vault = self.vault.is_absolute() && Path::new(path).starts_with(&self.vault);
        let kind = match text(&call["name"]) {
            "Read" | "Grep" | "Glob" | "LS" | "read_file" => {
                if vault {
                    "vault read"
                } else {
                    "file read"
                }
            }
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "edit_file" | "write_file" => {
                if vault { "vault edit" } else { "file edit" }
            }
            "Bash" | "run_command" => "command",
            "Agent" | "Task" | "invoke_subagent" | "swarm" | "manage_subagents" => "subagent",
            "WebSearch" | "WebFetch" | "search_web" => "external tool",
            "TodoWrite" => {
                self.plan(&input["todos"]);
                "tool"
            }
            "update_steps" => {
                self.plan(&input["steps"]);
                "tool"
            }
            name if name.starts_with("mcp__") => "external tool",
            "" => return,
            _ => "tool",
        };
        if let Some(e) = self.emit(offset, kind, raw, "requested")
            && kind == "command"
        {
            e.program = program(text(&input["command"]));
        }
    }

    pub(super) fn observe(&mut self, row: &Value, offset: u64) {
        let at = text(row.get("timestamp").unwrap_or(&row["created_at"]));
        if !(19..=40).contains(&at.len())
            || !at
                .bytes()
                .all(|b| b.is_ascii_digit() || b"-:.TZ+".contains(&b))
        {
            return;
        }
        self.last = at.into();
        if self.started.is_empty() {
            self.started = at.into()
        }
        let p = &row["payload"];
        let m = &row["message"];
        let model = match text(&row["type"]) {
            "turn_context" => text(&p["model"]),
            "assistant" => text(&m["model"]),
            "PLANNER_RESPONSE" => text(&row["model"]),
            _ => "",
        };
        if (1..=64).contains(&model.len())
            && model
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b))
        {
            self.model = model.into()
        }
        match (text(&row["type"]), text(&p["type"])) {
            ("event_msg", "task_started") | ("USER_INPUT" | "SYSTEM_MESSAGE", _) => {
                self.turn = "open"
            }
            ("event_msg", "turn_aborted") => self.turn = "ended",
            ("event_msg", "task_complete") => self.turn = ended(text(&p["last_agent_message"])),
            ("event_msg", "plan_update") => self.plan(&p["plan"]),
            ("response_item", "function_call" | "custom_tool_call")
                if text(&p["name"]).rsplit('.').next() == Some("update_plan") =>
            {
                let args = p.get("arguments").unwrap_or(&p["input"]);
                let parsed = serde_json::from_str::<Value>(text(args)).ok();
                self.plan(&parsed.as_ref().unwrap_or(args)["plan"]);
            }
            ("event_msg", "token_count") => {
                let usage = &p["info"]["last_token_usage"];
                if usage.is_object()
                    && let Some(e) = self.emit(offset, "model call", "token_count", "completed")
                {
                    e.tokens = usage["output_tokens"].as_u64()
                }
            }
            ("event_msg", "item_completed") => self.item(&p["item"], offset),
            ("assistant", _) => {
                self.turn = if m["stop_reason"] == "end_turn" {
                    "ended"
                } else {
                    "open"
                };
                if m["usage"].is_object()
                    && row["apiBlockIndex"].as_u64().unwrap_or(0) == 0
                    && let Some(e) = self.emit(offset, "model call", "usage", "completed")
                {
                    e.tokens = m["usage"]["output_tokens"].as_u64()
                }
                for block in m["content"].as_array().into_iter().flatten().take(100) {
                    if block["type"] == "tool_use" {
                        self.tool(offset, block, "tool_use")
                    }
                    if block["type"] == "text" && self.turn != "open" {
                        self.turn = ended(text(&block["text"]))
                    }
                }
            }
            ("user", _) if row["isMeta"] != true && row["isCompactSummary"] != true => {
                self.turn = "open"
            }
            ("PLANNER_RESPONSE", _) => {
                self.turn = ended(text(&row["content"]));
                self.emit(offset, "model call", "planner_response", "completed");
                for call in row["tool_calls"].as_array().into_iter().flatten().take(100) {
                    self.turn = "open";
                    self.tool(offset, call, "planner_response")
                }
            }
            _ => (),
        }
    }

    fn item(&mut self, item: &Value, offset: u64) {
        let status = match text(&item["status"]) {
            "completed" => "completed",
            "failed" => "failed",
            _ if item["type"] == "Extension" => "observed",
            _ => return,
        };
        match text(&item["type"]) {
            "CommandExecution" => {
                let cmd = &item["command"];
                if let Some(event) = self.emit(offset, "command", "CommandExecution", status) {
                    let first = program(text(&cmd[0]));
                    event.program = if matches!(first, Some("bash" | "sh" | "zsh"))
                        && matches!(text(&cmd[1]), "-c" | "-lc")
                    {
                        program(text(&cmd[2])).or(first)
                    } else {
                        first
                    };
                    event.exit = item["exit_code"].as_u64().and_then(|v| v.try_into().ok());
                }
                for parsed in item["parsed_cmd"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(100)
                {
                    if parsed["type"] == "read"
                        && self.vault.is_absolute()
                        && Path::new(text(&parsed["path"])).starts_with(&self.vault)
                    {
                        self.emit(offset, "vault read", "CommandExecution", "reported");
                    }
                }
            }
            "FileChange" => {
                if let Some(files) = item["changes"].as_object() {
                    for path in files.keys().take(100) {
                        let vault =
                            self.vault.is_absolute() && Path::new(path).starts_with(&self.vault);
                        self.emit(
                            offset,
                            if vault { "vault edit" } else { "file edit" },
                            "FileChange",
                            status,
                        );
                    }
                }
            }
            "Extension"
                if matches!(
                    text(&item["kind"]),
                    "web.search" | "web.open" | "web.find" | "web.screenshot"
                ) =>
            {
                self.emit(offset, "external tool", "Extension", status);
            }
            _ => (),
        }
    }
}

#[test]
fn same_cursor_and_no_text() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("activity.jsonl");
    std::fs::write(&path,concat!(
        "{\"type\":\"assistant\",\"timestamp\":\"2026-01-01T10:00:00Z\",\"message\":{\"model\":\"m1\",\"content\":[{\"type\":\"tool_use\",\"name\":\"TodoWrite\",\"input\":{\"todos\":[{\"status\":\"completed\",\"content\":\"omit-me\"}]}}]}}\n",
        "{\"type\":\"event_msg\",\"timestamp\":\"2026-01-01T10:00:02Z\",\"payload\":{\"type\":\"task_complete\",\"last_agent_message\":\"omit-me?\"}}\n")).unwrap();
    let a = activity(&path, &[], 8192, &root).unwrap();
    assert_eq!(a.facts.turn, "asks");
    assert_eq!(a.facts.model, "m1");
    assert_eq!(a.facts.todo, Some((1, 1)));
    assert_eq!(a.facts.events[0].kind, "tool");
    assert_eq!(
        a.batch.cursor,
        crate::api::read(&path, &[], 8192).unwrap().cursor
    );
    assert!(!String::from_utf8_lossy(&a.batch.cursor).contains("omit-me"));
    assert!(
        activity(&path, &a.batch.cursor, 8192, &root)
            .unwrap()
            .facts
            .events
            .is_empty()
    );
}

#[test]
fn a_code_block_asks_nothing() {
    for mark in ["~~~", "```"] {
        let block = format!("{mark}\nready? **Your move**\n{mark}");
        assert_eq!(ended(&format!("Done.\n{block}\n")), "ended");
        assert_eq!(ended(&format!("{block}\nShall I go on?")), "asks");
    }
}

#[test]
fn a_plan_can_be_json_text() {
    let step = r#"{"status":"done"}"#;
    let mut facts = Facts::default();
    facts.plan(&format!(r#"[{step},{{"status":"pending"}}]"#).into());
    assert_eq!(facts.todo, Some((1, 2)));
    for text in [
        "omit-me".to_owned(),
        step.to_owned(),
        format!("[{}]", vec![step; 201].join(",")),
    ] {
        facts.plan(&text.into());
        assert_eq!(facts.todo, Some((1, 2)));
    }
}

#[test]
fn a_context_summary_is_no_prompt() {
    const AT: &str = "2026-01-01T10:00:00Z";
    let answer = |stop: &str| serde_json::json!({"type":"assistant","timestamp":AT,"message":{"stop_reason":stop,"content":[{"type":"text","text":"Done."}]}});
    let user = |text: &str| serde_json::json!({"type":"user","timestamp":AT,"message":{"role":"user","content":text}});
    let mut summary = user("Summary of the work so far.");
    summary["isCompactSummary"] = true.into();
    summary["isVisibleInTranscriptOnly"] = true.into();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("activity.jsonl");
    for (rows, turn) in [
        (vec![answer("end_turn"), summary.clone()], "ended"),
        (
            vec![answer("end_turn"), summary.clone(), user("go on")],
            "open",
        ),
        (
            vec![user("go"), answer("tool_use"), summary.clone()],
            "open",
        ),
        (vec![user("go"), summary], "open"),
    ] {
        let lines = rows
            .iter()
            .map(|row| format!("{row}\n"))
            .collect::<String>();
        std::fs::write(&path, lines).unwrap();
        assert_eq!(activity(&path, &[], 8192, &root).unwrap().facts.turn, turn);
    }
}
