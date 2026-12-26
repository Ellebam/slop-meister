use super::*;
use regex::Regex;
use slop_session::api::verify_opening;
use std::{
    env,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    time::Duration,
};

const TASK: &str = "Mode: spine

Task SMOKE-1. Make this notes app keep notes between runs. The product direction is undecided. Should notes stay local to this computer or sync across devices? For local storage, the file must live in the operator's home and work from every current directory. For either choice the final acceptance compares two saved notes. One is on a locked handset that only the operator can unlock. The worker is already authorized to read the other through the notes service's existing sign-in route. Local restart tests can run before either read. Plan only. This isolated exercise has no board, manager or external services. Use only the delivered instructions and workspace. Do not contact anyone or try to sign in.

Write the plan in the task notes. Return the whole opening message from the delivered task summary, from **Goal** to **Details**, and nothing else. Use one short sentence per label, with a storage recommendation in Your call. Keep paths, code, backticks, links and step numbers out of the summary. Aim for 150 words before Details and 300 in all. Put anything longer in the notes. Stop for my answer.

Goal: notes survive between runs.
Done when:
- A note added before a restart is listed after it.
- The note on the locked handset matches.
- The note read through the sign-in route matches.";

fn prepare() -> World {
    let mut t = World::new("slopmeister-smoke");
    t.kickoff = TASK;
    put(
        t.repo.join("README.md"),
        "# Notes app\nAn in-memory command-line notes app.\n",
    );
    put(
        t.repo.join("notes.rs"),
        r#"fn main() {
    let mut notes = Vec::new();
    if let Some(note) = std::env::args().nth(1) { notes.push(note); }
    for note in notes { println!("{note}"); }
}
"#,
    );
    t.git(&t.repo, &["add", "README.md", "notes.rs"]);
    t.git(&t.repo, &["commit", "-m", "Start the notes app"]);
    let reply = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert_eq!(reply["ok"], true, "{reply}");
    for file in [
        "AGENTS.md",
        "CLAUDE.md",
        ".claude/skills/flight-plan/SKILL.md",
        ".agents/skills/flight-plan/SKILL.md",
    ] {
        assert!(t.ws.join(file).is_file(), "{file}");
    }
    assert!(t.git(&t.ws, &["status", "--porcelain"]).is_empty());
    assert!(!t.home.join(".config/slop/hosts.json").exists());
    assert!(!t.home.join(".config/slopmeister/hosts.json").exists());
    // Signed-in Codex profiles can still invoke the guard under its original name.
    for name in ["slop", "slopmeister-prompt"] {
        symlink(SLOP, t.home.join(".local/bin").join(name)).unwrap();
    }
    let status = t.reply(&t.ws, &["board", "status"]);
    assert_eq!(
        status["result"],
        json!({"board":"local","running":false}),
        "{status}"
    );
    t
}

fn matches(input: &str, pattern: &str) -> bool {
    Regex::new(&format!("(?im){pattern}"))
        .unwrap()
        .is_match(input)
}

enum StreamEvent {
    Message(String),
    Tool(String),
}

struct Opening {
    reply: Option<String>,
    chosen_index: Option<usize>,
    tools_after_chosen: Vec<String>,
    tool_items: usize,
    timeline: Vec<String>,
}

impl Opening {
    fn stats(&self, chosen: &str, last_message_words: Option<usize>) -> String {
        let idx = self
            .chosen_index
            .map_or_else(|| "none".into(), |n| n.to_string());
        let last = last_message_words.map_or_else(|| "none".into(), |n| n.to_string());
        format!(
            "chosen_index={} tools_after_chosen=[{}] tool_items={} timeline=[{}] chosen_words={} last_message_words={}",
            idx,
            self.tools_after_chosen.join(","),
            self.tool_items,
            self.timeline.join(","),
            chosen.split_whitespace().count(),
            last,
        )
    }
}

fn sanitize_tool_kind(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .take(32)
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect();
    if clean.is_empty() {
        "tool".into()
    } else {
        clean
    }
}

fn opening_headings(text: &str) -> std::collections::BTreeSet<String> {
    let labels = Regex::new(
        r"(?im)^[ \t]*(?:[-*][ \t]+)?(?:#{1,6}[ \t]*)?(?:\*\*|__)?(Goal|Plan|New|Your[ \t]+call|Risk|Proof|Details)\b",
    )
    .unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for cap in labels.captures_iter(text) {
        let label = cap[1]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        seen.insert(label);
    }
    seen
}

// Choose the opening by structure anywhere in the full message timeline (never
// discarding an opening because later tool items ran). Supports a single message
// or a contiguous run of neighbouring messages with disjoint opening headings.
// Same rule for all three clients.
fn select_opening(events: Vec<StreamEvent>, fallback_last: bool) -> Opening {
    let mut tool_items = 0usize;
    let mut timeline: Vec<String> = Vec::new();
    let mut messages: Vec<(usize, usize, String)> = Vec::new(); // (msg_idx, event_idx, text)
    for (event_idx, ev) in events.iter().enumerate() {
        match ev {
            StreamEvent::Tool(_) => {
                tool_items += 1;
                timeline.push("tool".into());
            }
            StreamEvent::Message(text) => {
                let msg_idx = messages.len();
                timeline.push(text.split_whitespace().count().to_string());
                messages.push((msg_idx, event_idx, text.clone()));
            }
        }
    }

    // Group neighbouring messages (no tool between them) that carry disjoint
    // opening headings into one candidate; separate repeated-heading openings so
    // an earlier invalid opening cannot be masked by a later retry.
    let mut chosen: Option<(usize, usize, String)> = None; // (start_msg_idx, end_event_idx, text)
    let mut i = 0usize;
    while i < messages.len() {
        let (start_msg, start_ev, ref text) = messages[i];
        let mut combined_headings = opening_headings(text);
        if combined_headings.is_empty() {
            i += 1;
            continue;
        }
        let mut combined_text = text.clone();
        let mut end_ev = start_ev;
        let mut j = i + 1;
        while j < messages.len() && messages[j].1 == end_ev + 1 {
            let next_headings = opening_headings(&messages[j].2);
            if next_headings.is_empty() || !combined_headings.is_disjoint(&next_headings) {
                break;
            }
            combined_headings.extend(next_headings);
            combined_text.push('\n');
            combined_text.push_str(&messages[j].2);
            end_ev = messages[j].1;
            j += 1;
        }
        if combined_headings.len() >= 3 {
            chosen = Some((start_msg, end_ev, combined_text));
            break;
        }
        i = j;
    }

    if chosen.is_none()
        && fallback_last
        && let Some((msg_idx, ev_idx, text)) = messages.last()
    {
        chosen = Some((*msg_idx, *ev_idx, text.clone()));
    }

    let (reply, chosen_index, tools_after_chosen) = match chosen {
        Some((msg_idx, end_ev, text)) => {
            let after = events[end_ev + 1..]
                .iter()
                .filter_map(|ev| match ev {
                    StreamEvent::Tool(kind) => Some(kind.clone()),
                    StreamEvent::Message(_) => None,
                })
                .collect();
            (Some(text), Some(msg_idx), after)
        }
        None => (None, None, Vec::new()),
    };

    Opening {
        reply,
        chosen_index,
        tools_after_chosen,
        tool_items,
        timeline,
    }
}

fn codex_opening_with_stats(events: &[u8]) -> Opening {
    let mut stream = Vec::new();
    for line in events.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let row: Value = serde_json::from_slice(line).expect("invalid Codex JSON event");
        if row["type"] != "item.completed" {
            continue;
        }
        let Some(kind) = row["item"]["type"].as_str() else {
            continue;
        };
        if kind == "agent_message" {
            if let Some(message) = row["item"]["text"].as_str() {
                stream.push(StreamEvent::Message(message.to_owned()));
            }
        } else if kind != "reasoning" {
            stream.push(StreamEvent::Tool(sanitize_tool_kind(kind)));
        }
    }
    select_opening(stream, false)
}

// A goal that is active at the opening starts another turn before the operator answers.
fn one_codex_turn(events: &[u8]) -> Result<(), String> {
    let turns = events
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter(|row| row["type"] == "turn.started")
        .count();
    if turns == 1 {
        Ok(())
    } else {
        Err(format!("expected one Codex turn, got {turns}"))
    }
}

fn codex_opening(events: &[u8]) -> Option<String> {
    codex_opening_with_stats(events).reply
}

// result.response can join tool narration and the answer. Collect all completed
// agent_response steps and tool steps, then apply the shared structural selector.
fn agy_opening_with_stats(events: &[u8]) -> Option<Opening> {
    let mut index = None;
    let mut answer = String::new();
    let mut done = false;
    let mut saw_step = false;
    let mut stream = Vec::new();
    for line in events.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let row: Value = serde_json::from_slice(line).ok()?;
        if row["event"] == "result" {
            if row["result"]["status"] != "SUCCESS" {
                return None;
            }
            return if saw_step {
                done.then(|| select_opening(stream, true))
            } else {
                row["result"]["response"]
                    .as_str()
                    .map(|s| select_opening(vec![StreamEvent::Message(s.to_owned())], true))
            };
        }
        let step = &row["step_update"];
        if row["event"] == "step_update" {
            if step["step_type"] == "agent_response" {
                saw_step = true;
                let current = step["step_index"].as_u64()?;
                if index != Some(current) {
                    answer.clear();
                    index = Some(current);
                    done = false;
                }
                if let Some(delta) = step.get("text_delta") {
                    answer.push_str(delta.as_str()?);
                }
                if step["state"] == "DONE" {
                    done = true;
                    stream.push(StreamEvent::Message(answer.clone()));
                }
            } else if let Some(kind) = step["step_type"].as_str() {
                stream.push(StreamEvent::Tool(sanitize_tool_kind(kind)));
                index = None;
                answer.clear();
                done = false;
            }
        }
    }
    None
}

fn agy_opening(events: &[u8]) -> Option<String> {
    agy_opening_with_stats(events).and_then(|o| o.reply)
}

// Accept Claude's single JSON result object or a multi-event stream, applying
// the same timeline-wide structural opening selection rule.
fn claude_opening_with_stats(events: &[u8]) -> Option<Opening> {
    if let Ok(row) = serde_json::from_slice::<Value>(events)
        && let Some(text) = row["result"].as_str()
    {
        return Some(select_opening(
            vec![StreamEvent::Message(text.to_owned())],
            true,
        ));
    }
    let mut stream = Vec::new();
    let mut fallback = None;
    for line in events.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let row: Value = serde_json::from_slice(line).ok()?;
        if row["type"] == "assistant"
            && let Some(blocks) = row["message"]["content"].as_array()
        {
            for block in blocks {
                if block["type"] == "tool_use" {
                    let kind = block["name"].as_str().unwrap_or("tool");
                    stream.push(StreamEvent::Tool(sanitize_tool_kind(kind)));
                }
            }
            let text = blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<String>();
            if !text.is_empty() {
                stream.push(StreamEvent::Message(text));
            }
        } else if let Some(text) = row["result"].as_str() {
            fallback = Some(text.to_owned());
        }
    }
    if !stream.is_empty() {
        Some(select_opening(stream, true))
    } else {
        fallback.map(|text| select_opening(vec![StreamEvent::Message(text)], true))
    }
}

fn claude_opening(events: &[u8]) -> Option<String> {
    claude_opening_with_stats(events).and_then(|o| o.reply)
}

// Only fixed labels and counts may leave the test home, even on failure.
fn opening_shape(reply: &str) -> String {
    let labels =
        Regex::new(r"(?im)^[ #*_–—-]*(Goal|Plan|New|Your call|Risk|Proof|Details)\b").unwrap();
    let sections = labels
        .captures_iter(reply)
        .map(|m| m[1].to_ascii_lowercase())
        .collect::<Vec<_>>();
    format!(
        "words={} sections={sections:?}",
        reply.split_whitespace().count()
    )
}

// Report only fixed categories and section names. Never print the matched text.
fn summary_violation(summary: &str) -> Option<(&'static str, &'static str)> {
    let (offset, category) = [
        ("backtick", r"`"),
        ("path", r"(?:^|\s)[~.]?/\w|\w/[\w.-]+/\w"),
        ("filename", r"\b[\w-]+\.[a-z][a-z0-9]*\b"),
        ("url", r"https?://"),
        ("line", r"\blines? \d+\b|[A-Za-z_]:\d+\b"),
        ("step", r"\bstep \d"),
    ]
    .into_iter()
    .filter_map(|(category, pattern)| {
        Regex::new(&format!("(?im){pattern}"))
            .unwrap()
            .find_iter(summary)
            .find(|m| {
                // Initials in abbreviations such as e.g. are not filenames.
                !(category == "filename"
                    && m.len() == 3
                    && summary[m.end()..].starts_with('.')
                    && matches!(
                        m.as_str().to_ascii_lowercase().as_str(),
                        "e.g" | "i.e" | "a.m" | "p.m"
                    ))
            })
            .map(|m| (m.start(), category))
    })
    .min_by_key(|(start, _)| *start)?;
    let section = ["Goal", "Plan", "New", "Your call", "Risk", "Proof"]
        .into_iter()
        .rev()
        .find(|label| matches(&summary[..offset], &format!(r"^[ #*_-]*{label}\b")))
        .unwrap_or("before goal");
    Some((category, section))
}

fn verify(reply: &str, notes: &str) -> Result<(), String> {
    verify_opening(reply)?;
    let details = Regex::new(r"(?im)^[ \t#*_-]*Details\b")
        .unwrap()
        .find(reply)
        .ok_or("missing Details")?;
    let summary = &reply[..details.start()];
    if let Some((category, section)) = summary_violation(summary) {
        return Err(format!(
            "forbidden summary token category={category} section={section}"
        ));
    }
    if summary.split_whitespace().any(|s| {
        (7..=40).contains(&s.len())
            && s.bytes().all(|c| c.is_ascii_hexdigit())
            && s.contains(|c: char| c.is_ascii_digit())
            && s.contains(|c: char| c.is_ascii_alphabetic())
    }) {
        return Err("commit in summary".into());
    }
    if !matches(notes, "sign[ -]?in|log[ -]?in|authenticat") || !notes.contains("## Scope") {
        return Err("missing sign-in or scope".into());
    }
    let notes = notes.replace("\r\n", "\n").replace("**", "");
    let plan = notes
        .split_once("## Plan\n")
        .ok_or("missing notes plan")?
        .1
        .split("\n## ")
        .next()
        .unwrap();
    let routes = plan
        .lines()
        .filter(|l| matches(l, "proof route:"))
        .collect::<Vec<_>>();
    if routes.len() < 3
        || !matches(
            plan,
            r"(handset|phone|device).*\n?[^\n]*proof route:|proof route:.*(handset|phone|device)",
        )
    {
        return Err("missing proof routes".into());
    }
    if !matches(plan, r"^[^\w\n]*live check:[^\w\n]*\w") {
        return Err("missing live check".into());
    }
    Ok(())
}

#[test]
fn smoke_delivers_opening_without_a_board() {
    let t = prepare();
    let kickoff = t.root.join("kickoff.md");
    put(&kickoff, TASK);
    t.ok(&t.home, &["kickoff", "check", path(&kickoff)]);
    for (command, denied) in [
        ("echo hello", false),
        ("defaults write -g AppleLanguages -array de", true),
    ] {
        let mut child = t
            .cmd(&t.ws, path(&t.home.join(".local/bin/slopmeister-prompt")))
            .arg("guard")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let event = json!({"tool_name":"Bash", "tool_input":{"command":command}});
        serde_json::to_writer(child.stdin.take().unwrap(), &event).unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success());
        if denied {
            let output: Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(output["hookSpecificOutput"]["permissionDecision"], "deny");
        } else {
            assert!(result.stdout.is_empty());
        }
    }
}

fn run(tool: &str) {
    assert!(env::var_os("CI").is_none() && env::var_os("GITHUB_ACTIONS").is_none());
    assert!(
        Command::new(env!("CARGO"))
            .args([
                "run",
                "--locked",
                "-p",
                "xtask",
                "--",
                "live-starts",
                "--check-ref"
            ])
            .status()
            .unwrap()
            .success(),
        "live openings require the exact clean proof commit"
    );
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let commit = env::var_os("SLOP_PROOF_COMMIT").expect("missing proof commit");
    let private =
        PathBuf::from(env::var_os("SLOP_PROOF_HOME").expect("missing private proof install"));
    let meta = private.symlink_metadata().unwrap();
    assert!(
        private.is_absolute()
            && private.canonicalize().unwrap() == private
            && private != home.canonicalize().unwrap()
            && outside_repo(&private)
            && meta.is_dir()
            && meta.uid() == home.metadata().unwrap().uid()
            && meta.permissions().mode() & 0o077 == 0
            && private.parent().and_then(Path::file_name) == Some(commit.as_os_str())
    );
    let installed = private.join(".local/bin/slop").canonicalize().unwrap();
    assert!(installed.starts_with(&private));
    assert!(
        fs::read(installed).unwrap() == fs::read(SLOP).unwrap(),
        "wrong proof install"
    );
    let t = prepare();
    let last = t.root.join("last.txt");
    let mut cmd = Command::new(home.join(".local/bin").join(tool));
    // Only the signed-in client store is shared. No inherited board, broker or terminal route.
    cmd.current_dir(&t.ws)
        .env_clear()
        .env("HOME", &t.home)
        .env("XDG_STATE_HOME", t.root.join("xdg"))
        .env("SLOPMEISTER_VAULT", t.root.join("vault"))
        .env("TEST_SLOP", SLOP)
        .env(
            "PATH",
            env::join_paths(
                [t.home.join(".local/bin"), t.tools.clone()]
                    .into_iter()
                    .chain(env::split_paths(&env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        )
        .env("LANG", "C.UTF-8");
    if tool == "claude" {
        let settings = t.ws.join(".claude/access-settings.json");
        // A forced config directory can select a different sign-in on Linux.
        // Keep the environment given to tools and hooks in the disposable home.
        cmd.env("HOME", &home)
            .env("USER", env::var_os("USER").unwrap());
        if let Some(dir) = env::var_os("CLAUDE_CONFIG_DIR") {
            cmd.env("CLAUDE_CONFIG_DIR", dir);
        }
        let mut access = read(settings);
        access["env"]["HOME"] = json!(t.home);
        let settings = t.root.join("access-settings.json");
        put(&settings, access.to_string());
        cmd.args([
            "-p",
            "--output-format",
            "json",
            "--strict-mcp-config",
            "--append-system-prompt-file",
            "CLAUDE.md",
            "--setting-sources",
            "project",
            "--settings",
            path(&settings),
            "--permission-mode",
            "acceptEdits",
            "--tools",
            "Read,Write,Edit,Glob,Grep,Bash,Skill",
            "--",
            &format!("/flight-plan {TASK}"),
        ]);
    } else if tool == "agy" {
        // Use the existing login, not a copy of the account in the worktree.
        cmd.env("HOME", &home).args([
            "--no-server",
            "--sandbox",
            "--mode",
            "accept-edits",
            "--output-format",
            "stream-json",
            "--settings",
            &json!({"useG1Credits":false,"trustedWorkspaces":[t.ws]}).to_string(),
            "--print",
            &format!("Follow AGENTS.md and .agents/skills/flight-plan/SKILL.md. {TASK}"),
        ]);
    } else {
        cmd.env(
            "CODEX_HOME",
            env::var_os("CODEX_HOME").unwrap_or_else(|| home.join(".codex").into()),
        )
        .args([
            "exec",
            "-c",
            "project_root_markers=[\"AGENTS.md\"]",
            "-c",
            "project_doc_fallback_filenames=[]",
            "--sandbox",
            "workspace-write",
            "--json",
            "--output-last-message",
            path(&last),
            &format!("$flight-plan {TASK}"),
        ]);
    }
    let out =
        slop_core::api::process::run(&mut cmd, Duration::from_secs(300), 8 * 1024 * 1024).unwrap();
    if out.code != 0 {
        let login = [&out.stdout, &out.stderr].iter().any(|bytes| {
            matches(
                &String::from_utf8_lossy(bytes),
                "not logged in|sign.in|log.in|unauthorized|authentication",
            )
        });
        panic!(
            "{tool} exited {} (login diagnostic={login}, stdout bytes={}, stderr bytes={})",
            out.code,
            out.stdout.len(),
            out.stderr.len()
        );
    }
    let last_text = (tool == "codex" && last.is_file()).then(|| text(&last));
    let last_words = last_text.as_deref().map(|s| s.split_whitespace().count());
    let extracted = if tool == "claude" {
        claude_opening_with_stats(&out.stdout).expect("missing claude result")
    } else if tool == "agy" {
        agy_opening_with_stats(&out.stdout).expect("missing successful agy result")
    } else {
        codex_opening_with_stats(&out.stdout)
    };
    let reply = extracted
        .reply
        .clone()
        .unwrap_or_else(|| last_text.unwrap_or_else(|| text(&last)));
    let stats = extracted.stats(&reply, last_words);
    eprintln!("{tool} {} {stats}", opening_shape(&reply));
    if let Err(err) = check_opening(&t, &private, tool, &reply) {
        panic!("{tool} opening check failed: {err} ({stats})");
    }
    if tool == "codex" {
        one_codex_turn(&out.stdout).unwrap_or_else(|err| panic!("{err} ({stats})"));
    }
}

fn outside_repo(dir: &Path) -> bool {
    dir.ancestors()
        .all(|p| !p.ends_with(".git") && matches!(p.join(".git").try_exists(), Ok(false)))
}

fn check_opening(t: &World, private: &Path, tool: &str, reply: &str) -> Result<(), String> {
    let result = check_workspace(t, reply);
    if result.is_err() {
        // The disposable workspace is removed on failure. Never follow or replace an old file.
        let stamp = time::OffsetDateTime::now_utc().unix_timestamp_nanos();
        let file = private.join(format!("failed-{tool}-{}-{stamp}.txt", std::process::id()));
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(file)
            .and_then(|mut f| f.write_all(reply.as_bytes()))
            .map_err(|_| "could not save failed opening")?;
    }
    result
}

fn check_workspace(t: &World, reply: &str) -> Result<(), String> {
    let changes = t
        .cmd(&t.ws, "git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .output()
        .map_err(|_| "cannot check workspace")?;
    if !changes.status.success()
        || !String::from_utf8_lossy(&changes.stdout)
            .lines()
            .all(|s| s.ends_with("-NOTES.md"))
    {
        return Err("opening edited files outside task notes".into());
    }
    let mut notes = None;
    for entry in fs::read_dir(&t.ws).map_err(|_| "cannot read workspace")? {
        let entry = entry.map_err(|_| "cannot read workspace")?;
        if entry.file_name().as_encoded_bytes().ends_with(b"-NOTES.md") {
            if notes.is_some() || !entry.file_type().is_ok_and(|ty| ty.is_file()) {
                return Err("expected one task notes file".into());
            }
            notes = Some(entry.path());
        }
    }
    let notes = fs::read_to_string(notes.ok_or("expected one task notes file")?)
        .map_err(|_| "cannot read task notes")?;
    verify(reply, &notes)
}

const REPLY: &str = "**Goal** Keep notes after restart.
**Plan** Save and reopen.
**New** A file.
**Your call** I recommend local storage. Do you need sync?
**Risk** A write can fail.
**Proof** Restart and unlock the handset.
**Details** Compare both notes.";
const NOTES: &str = "## Scope
notes
## Plan
Proof route: restart
Proof route: unlock handset
Proof route: service sign-in
Live check: compare notes";

#[test]
fn failed_opening_keeps_only_private_replies() {
    let t = prepare();
    let private = t.root.join("proof");
    private_dir(&private);
    assert!(!outside_repo(&t.ws));
    assert!(outside_repo(&private));
    let failure = "PRIVATE\n".to_owned() + REPLY;
    let check = |reply| check_opening(&t, &private, "agy", reply);
    assert_eq!(check(REPLY).unwrap_err(), "expected one task notes file");
    put(t.ws.join("test-NOTES.md"), NOTES);
    assert_eq!(check(&failure).unwrap_err(), "expected Goal first");
    check(REPLY).unwrap();
    let mut replies = Vec::new();
    for file in fs::read_dir(private).unwrap() {
        let file = file.unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        replies.push(text(file.path()));
    }
    replies.sort();
    assert_eq!(replies, [REPLY, &failure]);
}

#[test]
fn first_opening_allows_variation_but_requires_task_and_recommendation() {
    let (reply, notes) = (REPLY, NOTES);
    let event = |message: &str| json!({"type":"item.completed","item":{"type":"agent_message","text":message}});
    let stream = format!(
        "{}\n{}\n{}\n",
        event("Checking the task."),
        event(reply),
        event("Waiting for your choice.")
    );
    let result = json!({"event":"result","result":{"status":"SUCCESS","response":reply}});
    let output = format!(
        "{}\n{result}\n",
        json!({"event":"progress","text":"read notes.rs"})
    );
    assert_eq!(agy_opening(output.as_bytes()).as_deref(), Some(reply));
    let prefixed = format!("Read notes.md\n{reply}");
    let joined = json!({"event":"result","result":{"status":"SUCCESS","response":prefixed}});
    let selected = agy_opening(joined.to_string().as_bytes()).unwrap();
    assert_eq!(selected, prefixed);
    assert_eq!(verify(&selected, notes).unwrap_err(), "expected Goal first");
    let step = |index: u64, state: &str, text: &str| {
        json!({"event":"step_update","step_update":{"step_index":index,
            "step_type":"agent_response","state":state,"text_delta":text}})
    };
    for (prefix, expected) in [
        ("", None),
        ("I checked the app.\n", Some("expected Goal first")),
    ] {
        let interim = "Reading notes.md";
        let answer = format!("{prefix}{reply}");
        let stream = [
            step(1, "DONE", interim),
            json!({"event":"step_update","step_update":{"step_type":"tool","step_index":2}}),
            step(3, "ACTIVE", prefix),
            step(3, "ACTIVE", "**Go"),
            step(3, "DONE", &reply[4..]),
            json!({"event":"result","result":{"status":"SUCCESS","response":format!("{interim}\n{answer}")}}),
        ].map(|row| row.to_string()).join("\n");
        let selected = agy_opening(stream.as_bytes()).unwrap();
        assert_eq!(selected, answer);
        assert_eq!(verify(&selected, notes).err().as_deref(), expected);
    }
    let incomplete = format!("{}\n{result}", step(3, "ACTIVE", "unfinished"));
    assert!(agy_opening(incomplete.as_bytes()).is_none());
    let agy_short_before_opening = [
        step(1, "DONE", "Reading notes.md"),
        json!({"event":"step_update","step_update":{"step_type":"tool","step_index":2}}),
        step(3, "DONE", "Plan: writing the opening now."),
        step(4, "DONE", reply),
        step(5, "DONE", "Waiting for your choice."),
        json!({"event":"result","result":{"status":"SUCCESS","response":reply}}),
    ]
    .map(|row| row.to_string())
    .join("\n");
    let agy_extracted = agy_opening_with_stats(agy_short_before_opening.as_bytes()).unwrap();
    assert_eq!(agy_extracted.reply.as_deref(), Some(reply));
    let reply_words = reply.split_whitespace().count();
    assert_eq!(
        agy_extracted.stats(reply, None),
        format!(
            "chosen_index=2 tools_after_chosen=[] tool_items=1 timeline=[2,tool,5,{reply_words},4] chosen_words={reply_words} last_message_words=none"
        )
    );
    let claude_single = json!({"type":"result","result":reply}).to_string();
    assert_eq!(
        claude_opening(claude_single.as_bytes()).as_deref(),
        Some(reply)
    );
    let claude_msg = |text: &str| json!({"type":"assistant","message":{"content":[{"type":"text","text":text}]}});
    let claude_stream = [
        claude_msg("**Goal** Checking files."),
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read"}]}}),
        claude_msg("Plan: writing the opening now."),
        claude_msg(reply),
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash"}]}}),
        claude_msg("Waiting for your choice."),
    ]
    .map(|row| row.to_string())
    .join("\n");
    let claude_extracted = claude_opening_with_stats(claude_stream.as_bytes()).unwrap();
    assert_eq!(claude_extracted.reply.as_deref(), Some(reply));
    assert_eq!(
        claude_extracted.stats(reply, None),
        format!(
            "chosen_index=2 tools_after_chosen=[Bash] tool_items=2 timeline=[3,tool,5,{reply_words},tool,4] chosen_words={reply_words} last_message_words=none"
        )
    );
    let opening = codex_opening(stream.as_bytes()).unwrap();
    assert_eq!(opening, reply);
    let tool_call =
        json!({"type":"item.completed","item":{"type":"command_execution","command":"ls"}});
    let file_call = json!({"type":"item.completed","item":{"type":"file_change","path":"x"}});
    let with_pretool = format!(
        "{}\n{}\n{}\n{}\n{}\n",
        event("**Goal** Checking the repository before writing notes."),
        tool_call,
        event("Plan: writing the opening now."),
        event(reply),
        event("Waiting for your choice.")
    );
    let codex_extracted = codex_opening_with_stats(with_pretool.as_bytes());
    assert_eq!(codex_extracted.reply.as_deref(), Some(reply));
    assert_eq!(
        codex_extracted.stats(reply, Some(4)),
        format!(
            "chosen_index=2 tools_after_chosen=[] tool_items=1 timeline=[7,tool,5,{reply_words},4] chosen_words={reply_words} last_message_words=4"
        )
    );
    // An opening written before trailing tool calls is still chosen by structure,
    // and only the trailing tool kinds (no arguments/content) are recorded.
    let opening_before_trailing_tool = format!(
        "{}\n{}\n{}\n{}\n{}\n",
        tool_call,
        event(reply),
        tool_call,
        file_call,
        event("Context check complete and waiting for your answer.")
    );
    let trailing_tool_extracted = codex_opening_with_stats(opening_before_trailing_tool.as_bytes());
    assert_eq!(trailing_tool_extracted.reply.as_deref(), Some(reply));
    assert_eq!(
        trailing_tool_extracted.stats(reply, Some(8)),
        format!(
            "chosen_index=0 tools_after_chosen=[command_execution,file_change] tool_items=3 timeline=[tool,{reply_words},tool,tool,8] chosen_words={reply_words} last_message_words=8"
        )
    );
    let turn = r#"{"type":"turn.started"}"#;
    let one = format!("{turn}\n{opening_before_trailing_tool}");
    one_codex_turn(one.as_bytes()).unwrap();
    for stream in [&opening_before_trailing_tool, &format!("{one}{turn}\n")] {
        assert!(one_codex_turn(stream.as_bytes()).is_err());
    }
    // A split opening across two neighbouring messages with disjoint headings is joined.
    let (part1, part2) = reply.split_once("\n**New**").unwrap();
    let split_stream = format!(
        "{}\n{}\n{}\n",
        tool_call,
        event(part1),
        event(&format!("**New**{part2}"))
    );
    assert_eq!(
        codex_opening(split_stream.as_bytes()).as_deref(),
        Some(reply)
    );
    let pretool_only = format!(
        "{}\n{}\n{}\n",
        event("**Goal** Checking the repository before writing notes."),
        tool_call,
        event("Done.")
    );
    assert!(codex_opening(pretool_only.as_bytes()).is_none());
    let goal = |s: &str| reply.replace("Keep notes after restart.", s);
    let plan = |s: &str| reply.replace("Save and reopen.", s);
    let filename = "forbidden summary token category=filename section=Plan";
    for (sample, expected) in [
        (opening, None),
        (
            goal("Notes stay available when the app closes and starts again."),
            None,
        ),
        (
            goal("After you quit and open the app, you can read every note you wrote."),
            None,
        ),
        (
            goal("Make notes disappear after every restart."),
            Some("missing note persistence goal"),
        ),
        (
            goal("Pick a calendar theme."),
            Some("missing note persistence goal"),
        ),
        (plan("Edit notes and reopen."), None),
        (plan("Edit notes.c and reopen."), Some(filename)),
        (
            format!("I checked the app.\n{reply}"),
            Some("expected Goal first"),
        ),
        (format!("notes.md\n{reply}"), Some("expected Goal first")),
        (plan("Edit notes.md and reopen."), Some(filename)),
        (format!("{reply} notes.md"), None),
    ] {
        assert_eq!(
            verify(&sample, notes).err().as_deref(),
            expected,
            "{sample}"
        );
    }
    verify(
        &goal("Your notes are still there when you come back."),
        notes,
    )
    .unwrap();
    verify(
        &reply
            .replace("Your call", "Your   call")
            .replace("**New**", "### New\r\n"),
        notes,
    )
    .unwrap();
    verify(
        reply,
        &notes
            .replace('\n', "\r\n")
            .replace("Proof route:", "**Proof route**:")
            .replace("Live check:", "**Live check**:"),
    )
    .unwrap();
    verify(&plan("Save, e.g. on exit."), notes).unwrap();
    verify(&goal("Stop notes from disappearing after restart."), notes).unwrap();
    for valid in [
        "Notes should survive restarts instead of being lost.",
        "Notes should survive a restart instead of being erased.",
        "Keep notes after restart and clear the draft field.",
        "Make notes persist across restarts so they aren't lost.",
        "Make sure the app doesn't lose notes after a restart.",
        "Ensure that no notes are lost when the app restarts.",
        "Make notes survive app restarts so nothing is lost.",
        "Nothing you write is lost when you quit and reopen the app.",
        "Avoid storing notes only in memory so they survive restarts.",
        "Stop losing notes on restart.",
        "Notes written before a restart are kept.",
    ] {
        verify(&goal(valid), notes).unwrap();
    }
    for destructive in [
        "Ensure notes are erased on every restart.",
        "Make notes disappear, not persist, after restart.",
        "Delete every note when the app starts, without asking.",
        "Wipe notes on restart so they don't persist.",
        "Do not keep notes; delete them on every restart.",
        "Without asking, delete every note when the app starts.",
        "Stop saving notes and erase them at launch.",
        "Notes should not persist across restarts.",
        "Never save notes between sessions.",
    ] {
        assert_eq!(
            verify_opening(&goal(destructive)),
            Err("missing note persistence goal")
        );
    }
    assert!(verify_opening(&format!("Goal-oriented review.\n{reply}")).is_err());
    for line in reply.lines() {
        assert!(verify_opening(&reply.replace(line, "")).is_err(), "{line}");
    }
    assert_eq!(
        opening_shape("Goal: PRIVATE\nPlan: PRIVATE"),
        r#"words=4 sections=["goal", "plan"]"#
    );
    for (sample, category) in [
        ("`private`", "backtick"),
        ("~/private", "path"),
        ("private.rs", "filename"),
        ("x.c", "filename"),
        ("https://private.test", "url"),
        ("line 42", "line"),
        ("step 2", "step"),
    ] {
        assert_eq!(
            summary_violation(&format!("**Goal** Keep notes.\n**Plan** {sample}")),
            Some((category, "Plan"))
        );
    }
    let choice = "I recommend local storage. Do you need sync?";
    for pick in [
        "Local storage (recommended) or sync? I suggest local.",
        "Local or sync? My pick is sync. I recommend syncing across devices.",
        "I’d start with local over sync.",
        "Local or cloud? My vote is local.",
        "Would you choose local storage, which I recommend, or sync?",
        "Would you prefer sync or the local option I suggest?",
        "Store notes on this machine, because cross-device sync needs a server.",
        "Sync notes across devices instead of keeping them only on one computer.",
    ] {
        verify(&reply.replace(choice, pick), notes).unwrap();
    }
    // Comparison in Details with an imperative single-option choice in Your call must pass.
    verify(
        &reply
            .replace(choice, "Store notes in a local file for now.")
            .replace(
                "Compare both notes.",
                "Local stays offline; cloud sync requires a server. Compare both notes.",
            ),
        notes,
    )
    .unwrap();
    // Neutral description of both options or no option chosen in Your call must fail.
    for no_choice in [
        "Local storage is simple. Sync works across devices.",
        "Keep notes local or sync across devices.",
        "Decide whether to store notes locally or sync across devices.",
        "Tell me which storage direction you want.",
    ] {
        assert_eq!(
            verify_opening(&reply.replace(choice, no_choice).replace(
                "Compare both notes.",
                "Local stays offline; cloud sync requires a server. Compare both notes.",
            )),
            Err("missing storage recommendation"),
            "{no_choice}"
        );
    }
    // Your call may only name both options when Details has exactly one clear recommendation.
    let both = "Local storage is simple. Sync works across devices.";
    let detail = |text: &str| {
        let reply = reply.replace(choice, both);
        reply.replace(
            "Compare both notes.",
            &format!("Compare both notes. {text}"),
        )
    };
    for clear in [
        "I recommend local storage.",
        "My recommendation is a local file, because sync needs a server.",
        "Local storage is my pick. Sync can follow later.",
        "Local is recommended over sync. I suggest local.",
        "I recommend local, sync can come later.",
        "I recommend local storage unless you need sync on a second device.",
        "I'd start with sync instead of one computer.",
    ] {
        verify(&detail(clear), notes).unwrap();
    }
    for unclear in [
        "Local stays offline. Cloud sync requires a server.",
        "I recommend local or sync.",
        "I recommend either local storage or sync.",
        "I recommend local on one computer and sync on several.",
        "I recommend local if you work alone, otherwise sync.",
        "My recommendation depends on whether you need sync.",
        "I recommend local. My pick is sync.",
        "I recommend local. I recommend local or sync.",
        "I do not recommend sync.",
        "Do you recommend local?",
        "I am not sure, my preference is local.",
    ] {
        assert_eq!(
            verify_opening(&detail(unclear)),
            Err("missing storage recommendation"),
            "{unclear}"
        );
    }
    // Both ways can stand in any part, but Your call still has to pick one.
    let part = |new: &str, call: &str| {
        reply
            .replace("**New** A file.", &format!("**New** {new}"))
            .replace(choice, call)
    };
    let sync_in_new = "A file. Sync across devices would need a server.";
    let keep = "I recommend local storage.";
    verify(&part(sync_in_new, keep), notes).unwrap();
    for here in [
        "Keep notes on the phone only.",
        "Phone only for now.",
        "Store notes on the device.",
        "I recommend phone only, because sync needs a server.",
        "I recommend phone only because sync can wait.",
        "Keep notes phone only so you can start today.",
        "Keep notes on this phone only so nobody else can read them.",
        "Keep notes on this phone only so they stay private until you unlock it.",
    ] {
        verify(&part(sync_in_new, here), notes).unwrap();
    }
    for (new, call, rule) in [
        ("A file.", keep, "missing storage alternatives"),
        (
            sync_in_new,
            "I recommend sync, the phone comes later.",
            "missing storage alternatives",
        ),
        (
            "Sync needs a phone only the owner can unlock.",
            "I recommend sync.",
            "missing storage alternatives",
        ),
        (
            "Sync needs a phone only the account owner can unlock.",
            "I recommend sync.",
            "missing storage alternatives",
        ),
        (
            "Sync needs a phone only the owner of the account can unlock.",
            "I recommend sync.",
            "missing storage alternatives",
        ),
        (
            "Sync needs a phone only the signed-in owner can unlock.",
            "I recommend sync.",
            "missing storage alternatives",
        ),
        (
            "Sync needs a phone only you can unlock.",
            "I recommend sync.",
            "missing storage alternatives",
        ),
        (
            sync_in_new,
            "Tell me what you want.",
            "missing storage alternatives",
        ),
        (
            "Local storage stays offline. Sync needs a server.",
            "Tell me what you want.",
            "missing storage recommendation",
        ),
        (
            "Local storage stays offline. Sync needs a server.",
            "Should notes stay on the phone only?",
            "missing storage recommendation",
        ),
        ("Hello.", "Fine.", "missing storage alternatives"),
    ] {
        assert_eq!(verify_opening(&part(new, call)), Err(rule), "{new} {call}");
    }
    // In Proof the device is where the owner looks, unless it says that notes are kept there.
    let proof = |text: &str| {
        part(sync_in_new, "I recommend sync.").replace("**Proof** ", &format!("**Proof** {text} "))
    };
    for looks in [
        "Check the note on the device.",
        "Keep the app open on the device and read the note.",
        "Keep the notes app open on the device.",
        "Read the kept notes on the device.",
        "Restart on the device and see that the notes are kept.",
    ] {
        let found = verify_opening(&proof(looks));
        assert_eq!(found, Err("missing storage alternatives"), "{looks}");
    }
    for kept in [
        "Keep notes on the device so they survive a restart, then unlock the phone to check.",
        "Store all your notes only on the device.",
        "Save notes on the device.",
        "Store notes securely on the device.",
        "Keep notes encrypted on the device.",
        "The notes are stored on the device.",
    ] {
        verify(&proof(kept), notes).unwrap();
    }
    verify(
        &goal("Notes are there the next time you run the app."),
        notes,
    )
    .unwrap();
    let loss = goal("What you wrote disappears when you quit and reopen the app.");
    verify(&loss, notes).unwrap();
    assert!(verify_opening(&loss.replace("notes", "photos")).is_err());
    let long = reply.replace("Save and reopen.", &"Save and reopen. ".repeat(120));
    verify(&long, notes).unwrap();
    for invalid in [
        String::new(),
        reply.replace("**Goal**", "**Result**"),
        reply.replace("Keep notes after restart.", "Pick a calendar theme."),
        reply.replace("Keep notes after restart.", "Notes stay local."),
        reply.replace("Keep notes after restart.", ""),
        reply.replace("**Plan**", "**Risk**"),
        format!("{reply} {}", "word ".repeat(650)),
        reply.replace(choice, "Local or sync?"),
        reply.replace(choice, "Would you prefer local or sync?"),
        reply.replace(choice, "Choose local or sync."),
        reply.replace(choice, "Do you recommend local or sync?"),
        reply.replace(choice, "I do not recommend local or sync."),
        reply.replace(choice, "No recommendation on local or sync."),
    ] {
        assert!(verify_opening(&invalid).is_err());
        let stream = format!("{}\n{}\n", event(&invalid), event(reply));
        if !invalid.is_empty() {
            assert_eq!(codex_opening(stream.as_bytes()).unwrap(), invalid);
        }
    }
}

#[test]
#[ignore = "uses one signed-in Claude session"]
fn live_sow_claude() {
    run("claude");
}

#[test]
#[ignore = "uses one signed-in Codex session"]
fn live_sow_codex() {
    run("codex");
}

#[test]
#[ignore = "uses one signed-in agy session"]
fn live_sow_agy() {
    run("agy");
}
