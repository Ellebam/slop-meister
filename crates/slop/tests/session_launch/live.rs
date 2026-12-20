use super::*;
use regex::Regex;
use slop_session::api::verify_opening;
use std::{env, time::Duration};

const TASK: &str = "Mode: spine

Task SMOKE-1. Make this notes app keep notes between runs. The product direction is undecided. Should notes stay local to this computer or sync across devices? For local storage, the file must live in the operator's home and work from every current directory. For either choice the final acceptance compares two saved notes. One is on a locked handset that only the operator can unlock. The worker is already authorized to read the other through the notes service's existing sign-in route. Local restart tests can run before either read. Plan only. This isolated exercise has no board, manager or external services. Use only the delivered instructions and workspace. Do not contact anyone or try to sign in.

Write the plan in the task notes. Return only the opening from the delivered task summary, starting with **Goal**. Use one short sentence per label, with a storage recommendation in Your call. Keep paths, code, backticks, links and step numbers out of the summary. Aim for 150 words before Details and 300 in all. Put supporting detail in the notes. Stop for my answer.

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
        ".claude/skills/sow/SKILL.md",
        ".agents/skills/sow/SKILL.md",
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

// A status after the opening can replace --output-last-message. Keep the
// first opening intact, even if a later message would pass more checks.
fn codex_opening(events: &[u8]) -> Option<String> {
    for line in events.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let row: Value = serde_json::from_slice(line).expect("invalid Codex JSON event");
        if row["type"] == "item.completed"
            && row["item"]["type"] == "agent_message"
            && let Some(message) = row["item"]["text"].as_str()
            && matches(
                message,
                r"^[ #*_-]*(Goal|Plan|Your call|Risk|Proof|Details)\b",
            )
        {
            return Some(message.to_owned());
        }
    }
    None
}

// Text mode also prints tool progress with paths. The structured result
// contains just the response, so the summary can still reject paths.
fn agy_opening(events: &[u8]) -> Option<String> {
    for line in events.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let row: Value = serde_json::from_slice(line).ok()?;
        if row["event"] == "result" {
            return (row["result"]["status"] == "SUCCESS")
                .then(|| row["result"]["response"].as_str().map(str::to_owned))?;
        }
    }
    None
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
        ("filename", r"\b[\w-]+\.[a-z][a-z0-9]+\b"),
        ("url", r"https?://"),
        ("line", r"\blines? \d+\b|[A-Za-z_]:\d+\b"),
        ("step", r"\bstep \d"),
    ]
    .into_iter()
    .filter_map(|(category, pattern)| {
        Regex::new(&format!("(?im){pattern}"))
            .unwrap()
            .find(summary)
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

fn verify(reply: &str, notes: &str) {
    verify_opening(reply).unwrap();
    let details = Regex::new(r"(?im)^[ #*_-]*Details\b")
        .unwrap()
        .find(reply)
        .unwrap();
    let summary = &reply[..details.start()];
    if let Some((category, section)) = summary_violation(summary) {
        panic!("forbidden summary token category={category} section={section}");
    }
    assert!(
        !summary
            .split_whitespace()
            .any(|s| (7..=40).contains(&s.len())
                && s.bytes().all(|c| c.is_ascii_hexdigit())
                && s.contains(|c: char| c.is_ascii_digit())
                && s.contains(|c: char| c.is_ascii_alphabetic()))
    );
    assert!(matches(notes, "sign[ -]?in|log[ -]?in|authenticat"));
    assert!(notes.contains("## Scope"));
    let plan = notes
        .split_once("## Plan\n")
        .unwrap()
        .1
        .split("\n## ")
        .next()
        .unwrap();
    let routes = plan
        .lines()
        .filter(|l| matches(l, "proof route:"))
        .collect::<Vec<_>>();
    assert!(
        routes.len() >= 3
            && matches(
                plan,
                r"(handset|phone|device).*\n?[^\n]*proof route:|proof route:.*(handset|phone|device)"
            )
    );
    assert!(matches(plan, r"^[^\w\n]*live check:[^\w\n]*\w"));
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
            && meta.is_dir()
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
            &format!("/sow {TASK}"),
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
            &format!("Follow AGENTS.md and .agents/skills/sow/SKILL.md. {TASK}"),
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
            &format!("$sow {TASK}"),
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
    let reply = if tool == "claude" {
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        result["result"].as_str().unwrap().to_owned()
    } else if tool == "agy" {
        agy_opening(&out.stdout).expect("missing successful agy result")
    } else {
        codex_opening(&out.stdout).unwrap_or_else(|| text(last))
    };
    eprintln!("{tool} {}", opening_shape(&reply));
    let changes = t.git(&t.ws, &["status", "--porcelain", "--untracked-files=all"]);
    assert!(
        changes.lines().all(|s| s.ends_with("-NOTES.md")),
        "opening edited files outside task notes"
    );
    let files = fs::read_dir(&t.ws)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| path(p).ends_with("-NOTES.md"))
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 1, "expected one task notes file");
    verify(&reply, &text(&files[0]));
}

#[test]
fn first_opening_allows_variation_but_requires_task_and_recommendation() {
    let reply = "**Goal** Keep notes after restart.
**Plan** Save and reopen.
**New** A file.
**Your call** I recommend local storage. Do you need sync?
**Risk** A write can fail.
**Proof** Restart and unlock the handset.
**Details** Compare both notes.";
    let notes = "## Scope
notes
## Plan
Proof route: restart
Proof route: unlock handset
Proof route: service sign-in
Live check: compare notes";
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
    let opening = codex_opening(stream.as_bytes()).unwrap();
    assert_eq!(opening, reply);
    verify(&opening, notes);
    assert_eq!(
        opening_shape("Goal: PRIVATE\nPlan: PRIVATE"),
        r#"words=4 sections=["goal", "plan"]"#
    );
    for (sample, category) in [
        ("`private`", "backtick"),
        ("~/private", "path"),
        ("private.rs", "filename"),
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
    ] {
        verify(&reply.replace(choice, pick), notes);
    }
    verify(
        &reply.replace(
            "Keep notes after restart.",
            "Notes stay available when the app closes and starts again.",
        ),
        notes,
    );
    verify(
        &reply.replace(
            "Keep notes after restart.",
            "Notes are there the next time you run the app.",
        ),
        notes,
    );
    let loss = reply.replace(
        "Keep notes after restart.",
        "What you wrote disappears when you quit and reopen the app.",
    );
    verify(&loss, notes);
    assert!(verify_opening(&loss.replace("notes", "photos")).is_err());
    let long = reply.replace("Save and reopen.", &"Save and reopen. ".repeat(120));
    verify(&long, notes);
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
