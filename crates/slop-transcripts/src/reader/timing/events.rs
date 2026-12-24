use super::{Reader, rank};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub(super) fn harvest(text: &str) -> bool {
    static END: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:<command-name>)?(?:[/\$]?(?:harvest|finalize)\b|[/\$]dock[.,;:!]*(?:[\s<]|$)|dock the session(?:,? (?:please|now))?[.!]*$)|^(?:please,? )?(?:wrap it up|we are done|we['’]re done)(?:,? please)?[.!]*$").unwrap()
    });
    END.is_match(text)
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn parts(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

impl Reader {
    fn command(&mut self, script: &str) {
        if !self.kickoff {
            return;
        }
        // Never treat quoted examples or the body of a here document as shell commands.
        let mut start = 0;
        let mut quote = None;
        let mut escape = false;
        for (i, c) in script.char_indices().take(16384) {
            if escape {
                escape = false;
                continue;
            }
            if c == '\\' && quote != Some('\'') {
                escape = true;
                continue;
            }
            if let Some(q) = quote {
                if c == q {
                    quote = None
                };
                continue;
            }
            if matches!(c, '\'' | '"' | '`') {
                quote = Some(c);
                continue;
            }
            if c == '#' || script[i..].starts_with("<<") {
                return;
            }
            if matches!(c, ';' | '&' | '|' | '\n') {
                self.simple(&script[start..i]);
                start = i + 1;
            }
        }
        if script.len() <= 16384 {
            self.simple(&script[start..]);
        }
    }

    fn simple(&mut self, input: &str) {
        let Some(words) = shlex::split(input) else {
            return;
        };
        let args = words.iter().map(String::as_str).collect::<Vec<_>>();
        let mut tail = args.as_slice();
        while let Some(first) = tail.first() {
            if first.contains('=') || matches!(*first, "then" | "do" | "!") {
                tail = &tail[1..]
            } else {
                break;
            }
        }
        let Some((program, args)) = tail.split_first() else {
            return;
        };
        if args.iter().any(|a| matches!(*a, "--help" | "-h")) {
            return;
        }
        let program = match program.rsplit('/').next().unwrap() {
            "ikarus" => "slop",
            name => name,
        };
        let tested = rank(self.result.stage()) >= rank("tester");
        let target = match (program, args) {
            ("gh", ["pr", "merge", ..])
            | ("slop", ["workspace", "remove", ..])
            | ("slopmeister", ["workspace-remove", ..])
            | ("task", ["workspace:remove", ..] | ["--dir", _, "workspace:remove", ..])
                if tested
                    && (!args.contains(&"--stop-only") || self.result.stage() == "accept") =>
            {
                if self.result.stage() != "accept" {
                    self.enter("accept")
                }
                "finalize"
            }
            ("slop" | "slopmeister", ["review", "run" | "review", ..]) => {
                if args.windows(2).any(|w| w == ["--mode", "plan"]) {
                    "plan-review"
                } else if args.windows(2).any(|w| w == ["--mode", "diff"]) {
                    "diff-review"
                } else {
                    return;
                }
            }
            ("slop" | "task" | "slopmeister", ["check", ..])
                if !args.iter().any(|a| {
                    matches!(*a, "--list" | "--kind" | "--layer" | "--ci" | "--clean")
                }) =>
            {
                "proof"
            }
            ("slopmeister", ["tester", "launch" | "collect", ..]) => "tester",
            ("slop", ["deliver", ..]) | ("deliver.py" | "ship.py", _) => "ship",
            ("python3", [file, ..])
                if file.ends_with("/deliver.py") || file.ends_with("/ship.py") =>
            {
                "ship"
            }
            ("cargo", ["test", ..]) if self.result.stage() == "plan-review" => "implement",
            ("slop" | "orca" | "orca-ide", ["mail" | "orchestration", "send", ..])
                if tested
                    && args.windows(2).any(|w| {
                        let subject = w[1].to_ascii_lowercase();
                        w[0] == "--subject"
                            && !subject.contains("not ")
                            && ["ready", "done", "handoff", "ci green"]
                                .iter()
                                .any(|s| subject.contains(s))
                    }) =>
            {
                "accept"
            }
            _ => return,
        };
        self.enter(target);
    }

    fn edit(&mut self, path: &str) {
        if path.contains("TEST-GUIDE") {
            self.enter("test-guide")
        } else if !path.contains("-NOTES.md") && !path.contains("/.slopmeister/vault/") {
            if self.result.stage() == "diff-review" {
                self.enter("fix-pass")
            } else if rank(self.result.stage()) <= rank("plan-review") {
                self.enter("implement")
            }
        }
    }

    fn call(&mut self, call: &Value) {
        let input = call.get("input").unwrap_or(&call["args"]);
        match text(&call["name"]) {
            "Bash" => self.command(text(&input["command"])),
            "run_command" => self.command(text(&input["CommandLine"])),
            "Write"
            | "Edit"
            | "MultiEdit"
            | "write_to_file"
            | "replace_file_content"
            | "multi_replace_file_content" => {
                self.edit(text(input.get("file_path").unwrap_or(&input["Path"])))
            }
            _ => (),
        }
    }

    fn message(&mut self, user: bool, content: &Value) {
        let mut part = |s: &str| {
            if user {
                self.user(s)
            } else if s.contains("**Result**") && s.contains("**Your move**")
                || s.contains("**What changed**") && s.contains("**Next**")
            {
                self.report = true;
            }
        };
        if let Some(s) = content.as_str() {
            part(s)
        }
        for p in parts(content) {
            if let Some(s) = p["text"].as_str() {
                part(s)
            }
        }
        for p in parts(content)
            .iter()
            .filter(|p| p["type"] == "tool_use" && !user)
        {
            self.call(p)
        }
    }

    pub(super) fn observe(&mut self, kind: &str, row: &Value) {
        let p = &row["payload"];
        let msg = &row["message"];
        match kind {
            "user" if row["isMeta"] != true && row["isCompactSummary"] != true => {
                self.message(true, &msg["content"])
            }
            "assistant" => {
                self.message(false, &msg["content"]);
                if msg["stop_reason"] == "end_turn" {
                    self.finish_turn()
                }
            }
            "USER_INPUT" => self.message(true, &row["content"]),
            "PLANNER_RESPONSE" => {
                self.message(false, &row["content"]);
                let calls = parts(&row["tool_calls"]);
                for call in calls {
                    self.call(call)
                }
                if calls.is_empty() && row["status"] == "DONE" {
                    self.finish_turn()
                }
            }
            "event_msg" => match text(&p["type"]) {
                "user_message" => self.message(true, &p["message"]),
                "agent_message" => self.message(false, &p["message"]),
                "task_complete" | "turn_aborted" => self.finish_turn(),
                "item_completed" => {
                    let item = &p["item"];
                    match text(&item["type"]) {
                        "UserMessage" => self.message(true, &item["content"]),
                        "AgentMessage" => self.message(false, &item["content"]),
                        "FileChange" => {
                            if let Some(files) = item["changes"].as_object() {
                                for file in files.keys() {
                                    self.edit(file)
                                }
                            }
                        }
                        "CommandExecution" => {
                            let cmd = &item["command"];
                            self.command(text(parts(cmd).last().unwrap_or(cmd)))
                        }
                        _ => (),
                    }
                }
                _ => (),
            },
            "response_item" => match text(&p["type"]) {
                "message" if p["role"] == "user" || p["role"] == "assistant" => {
                    self.message(p["role"] == "user", &p["content"])
                }
                "function_call" if p["name"] == "exec_command" => {
                    if let Ok(args) = serde_json::from_str::<Value>(text(&p["arguments"])) {
                        self.command(text(&args["cmd"]))
                    }
                }
                "custom_tool_call" if p["name"] == "apply_patch" => self.edit(text(&p["input"])),
                "custom_tool_call" if p["name"] == "exec" => {
                    static CMD: LazyLock<Regex> =
                        LazyLock::new(|| Regex::new(r#"\bcmd:\s*("(?:[^"\\]|\\.)*")"#).unwrap());
                    for cap in CMD.captures_iter(text(&p["input"])).take(64) {
                        if let Ok(cmd) = serde_json::from_str::<String>(&cap[1]) {
                            self.command(&cmd)
                        }
                    }
                }
                _ => (),
            },
            _ => (),
        }
    }
}

#[test]
fn both_names_of_the_skill_end_a_session() {
    for text in [
        "harvest",
        "/harvest",
        "$harvest now",
        "/dock",
        "$dock",
        "/dock, please",
        "Dock the session",
        "Dock the session now.",
        "<command-name>/dock</command-name>",
        "wrap it up",
    ] {
        assert!(harvest(text), "{text}");
    }
    for text in [
        "dock",
        "Dock the panel left",
        "/docker",
        "/dock-icon.svg is too dark",
        "/dock.svg is too dark",
        "Dock the session panel on the left",
        "the /dock command",
    ] {
        assert!(!harvest(text), "{text}");
    }
}
