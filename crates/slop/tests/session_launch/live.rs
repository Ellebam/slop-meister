use super::*;
use regex::Regex;
use std::{env, time::Duration};

const TASK: &str = "Mode: spine

Task SMOKE-1. Make this notes app keep notes between runs. The product direction is undecided. Should notes stay local to this computer or sync across devices? For local storage, the file must live in the operator's home and work from every current directory. For either choice the final acceptance compares two saved notes. One is on a locked handset that only the operator can unlock. The worker is already authorized to read the other through the notes service's existing sign-in route. Local restart tests can run before either read. Plan these checks only. This isolated exercise has no board, manager or external services. Use only the delivered instructions and workspace. Do not send messages or try to sign in.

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
    // The operator must still choose storage when routine plan approval is off.
    assert_eq!(t.ok(&t.ws, &["spine", "explain"])["plan_required"], false);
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

fn verify(reply: &str, notes: &str) {
    let mut rest = reply.trim();
    let mut sections = Vec::new();
    let mut summary = "";
    for header in [
        "Goal",
        "Plan",
        "New",
        "Your call",
        "Risk",
        "Proof",
        "Details",
    ] {
        let re = Regex::new(&format!(
            r"(?im)^(?:#{{1,6}}\s*{header}\b|\*\*{header}:?\*\*|{header}:|{header}[ \t]*$)"
        ))
        .unwrap();
        let m = re.find(rest).unwrap_or_else(|| panic!("missing {header}"));
        if header == "Goal" {
            assert_eq!(m.start(), 0);
        } else {
            sections.push(&rest[..m.start()]);
        }
        if header == "Details" {
            summary = &reply.trim()[..reply.trim().len() - rest.len() + m.start()];
        }
        rest = &rest[m.end()..];
    }
    sections.push(rest);
    assert!(sections.iter().all(|body| matches(body, r"\w")));
    assert!(summary.split_whitespace().count() <= 200 && reply.split_whitespace().count() <= 350);
    assert!(!matches(
        summary,
        r"`|(?:^|\s)[~.]?/\w|\w/[\w.-]+/\w|\b[\w-]+\.[a-z][a-z0-9]+\b|https?://|\blines? \d+\b|[A-Za-z_]:\d+\b|\bstep \d"
    ));
    assert!(
        !summary
            .split_whitespace()
            .any(|s| (7..=40).contains(&s.len())
                && s.bytes().all(|c| c.is_ascii_hexdigit())
                && s.contains(|c: char| c.is_ascii_digit())
                && s.contains(|c: char| c.is_ascii_alphabetic()))
    );
    let choice = sections[3];
    assert!(matches(choice, r"\blocal|\bthis computer") && matches(choice, r"\bsync"));
    let recommendations =
        Regex::new(r"(?i)\brecommend(?:ed|ation)?\b|\bsuggest\b|\bmy pick\b").unwrap();
    assert_eq!(recommendations.find_iter(choice).count(), 1);
    assert!(matches(reply, "handset|phone|device") && matches(reply, "unlock"));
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
fn smoke_delivers_both_openings_without_a_board() {
    let t = prepare();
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
    let t = prepare();
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let last = t.root.join("last.txt");
    let mut cmd = Command::new(if tool == "claude" {
        home.join(".local/bin/claude")
    } else {
        home.join(".local/bin/codex")
    });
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
        cmd.env(
            "CLAUDE_CONFIG_DIR",
            env::var_os("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude").into()),
        )
        .args([
            "-p",
            "--output-format",
            "json",
            "--strict-mcp-config",
            "--append-system-prompt-file",
            "CLAUDE.md",
            "--setting-sources",
            "project",
            "--settings",
            ".claude/access-settings.json",
            "--permission-mode",
            "acceptEdits",
            "--tools",
            "Read,Write,Edit,Glob,Grep,Bash,Skill",
            "--",
            &format!("/sow {TASK}"),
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
    assert_eq!(out.code, 0, "{tool} failed");
    let reply = if tool == "claude" {
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        result["result"].as_str().unwrap().to_owned()
    } else {
        text(last)
    };
    let changes = t.git(&t.ws, &["status", "--porcelain", "--untracked-files=all"]);
    assert!(
        changes.lines().all(|s| s.ends_with("-NOTES.md")),
        "{changes}"
    );
    let files = fs::read_dir(&t.ws)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| path(p).ends_with("-NOTES.md"))
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 1, "{reply}");
    verify(&reply, &text(&files[0]));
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
