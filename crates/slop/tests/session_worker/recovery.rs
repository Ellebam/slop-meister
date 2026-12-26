use super::*;
use std::time::Duration;
const SESSION: &str = "00000000-0000-0000-0000-000000000001";
pub(super) const FAKE: &[u8] = br#"#!/bin/sh
set -eu
[ "$*" = "--json launch --directory demo demo --redispatch --tool codex" ]
kickoff=$(cat)
case "$kickoff" in "Mode: spine"*) ;; *) exit 2 ;; esac
echo "$kickoff" | grep -Fxq 'Dispatcher: bot:Dispatcher'
echo launch >> "$HOME/launches"
printf '{"ok":true,"result":{"workspace":"%s/demo","confirmed":true}}\n' "$HOME"
"#;
pub(super) fn prepare(w: &World, ws: &Path, fake: &[u8]) -> PathBuf {
    let digest = release(&w.home, fake, false);
    release(&w.home, b"#!/bin/sh\nexit 1\n", true);
    let config = ws.join(".slopmeister-config");
    write_file(&config.join("spine.lock.toml"), "", 0o600);
    let mut files = json!({});
    for path in [
        ".claude",
        ".agents",
        ".claude/skills",
        ".claude/agents",
        ".claude/commands",
        ".agents/skills",
    ] {
        private_dir(&ws.join(path));
        files[path] = json!([null, 0o700]);
    }
    let state = config.join("state.json");
    save(&state,&json!({"version":3,"plot":"demo","worktree":ws,"task":"demo","run":"worker","tool":"codex","roots":[".agents",".claude",".codex",".mcp.json","AGENTS.md","AGENTS.override.md","CLAUDE.local.md","CLAUDE.md"],"grants":[],"commit":"-","shipping":"deny","release":digest,"files":files,"directory":true,"spine_digest":sha256(b"")})).unwrap();
    let checkout = w.home.join("installed");
    private_dir(&w.home.join(".slopmeister"));
    symlink(&checkout, w.home.join(".slopmeister/checkout")).unwrap();
    let records = checkout.join("tmp/plot-session");
    for (name, value) in [
        ("demo.md", "Mode: spine\n"),
        ("demo.run", "run_abcdef"),
        ("demo.orca", "term_demo"),
    ] {
        write_file(&records.join(name), value, 0o600);
    }
    state
}

#[test]
fn redispatch_checks_live_agent_waits_and_pinned_release() {
    let w = World::new();
    let ws = w.home.join("demo");
    private_dir(&ws);
    identity(&ws, "codex", SESSION);
    let notes = ws.join("demo-NOTES.md");
    let log = w
        .home
        .join(format!(".codex/sessions/rollout-demo-{SESSION}.jsonl"));
    let agent = json!({"state":"done","agentWait":null,"agentType":"codex","hasLivePty":true,"orcaSessionId":"live","updatedAt":10});
    let mut status =
        json!({"truncated":false,"worktrees":[{"path":ws,"hostId":"local","agents":[agent]}]});
    let decision = |op: &str, record: &Value, code| {
        let mut cmd = w.slop(&["redispatch", op, "--workspace"]);
        cmd.arg(&ws)
            .args(["--questions-clear", "--windows-clear"])
            .env("TEST_WORKERS", record.to_string());
        if op == "verify" {
            cmd.args([
                "--handoff-checked",
                "--tool",
                "codex",
                "--session-id",
                SESSION,
                "--owner-run",
                "host:local",
                "--self-run",
                "host:local",
                "--orca-session",
                "live",
            ]);
        }
        result(&mut cmd, code)
    };
    let meta = json!({"type":"session_meta","payload":{"id":SESSION,"cwd":ws}});
    let context = json!({"type":"turn_context","payload":{"model":"sample"}});
    let usage = json!({"type":"event_msg","payload":{"type":"token_count","info":{"model_context_window":1000,"last_token_usage":{"input_tokens":42,"output_tokens":1,"total_tokens":43}}}});
    for count in [0, 2, 3, 4] {
        if count == 3 {
            for n in 0..5000 {
                fs::write(log.with_file_name(format!("rollout-{n}.jsonl")), "").unwrap();
            }
        }
        let compact = "{\"type\":\"compacted\"}\n".repeat(count);
        write_file(
            &log,
            format!("{meta}\n{context}\n{compact}{usage}\n"),
            0o600,
        );
        let inspect = decision("inspect", &status, 0);
        assert_eq!(inspect["compactions"], count);
        assert_eq!(
            inspect["action"],
            if count < 3 { "continue" } else { "request" }
        );
        for wait in [Value::Null, json!({"kind":"approval"})] {
            let expected = if count < 3 {
                "below-threshold"
            } else if wait.is_null() {
                "redispatch"
            } else {
                "wait-not-clear"
            };
            status["worktrees"][0]["agents"][0]["agentWait"] = wait;
            assert_eq!(
                decision("verify", &status, i32::from(expected != "redispatch"))["action"],
                expected
            );
        }
    }
    let ready =
        format!("Context redispatch request: {SESSION}\nContext recovery owner: host:local\n");
    fs::write(&notes, &ready).unwrap();
    assert_eq!(
        decision("inspect", &status, 0)["action"],
        "already-requested"
    );
    let mut closed = agent.clone();
    closed["hasLivePty"] = false.into();
    closed["updatedAt"] = 11.into();
    status["worktrees"][0]["agents"] = json!([agent, closed]);
    assert_eq!(decision("verify", &status, 1)["action"], "unknown-agent");
    let sweep = |status: &Value, dry: bool, stale: bool| {
        let mut cmd = w.slop(&["meter", "run"]);
        cmd.env_remove("XDG_STATE_HOME")
            .env("TEST_WORKERS", status.to_string());
        if dry {
            cmd.arg("--dry-run");
        }
        if stale {
            cmd.env("TEST_RUN", "run_123456");
        }
        result(&mut cmd, 0)["actions"][0].clone()
    };
    let folder = w.home.join(".local/state/slop");
    let marker = folder.join("host-meter-handled.json");
    assert_eq!(sweep(&status, true, false)["reason"], "session-state");
    assert!(!marker.exists());
    status["worktrees"][0]["agents"] = json!([agent]);
    let state = prepare(&w, &ws, FAKE);
    let run = |dry| sweep(&status, dry, false);
    assert_eq!(run(true)["action"], "would-redispatch");
    let reported = || {
        let mut cmd = w.slop(&["worker", "status", "--environment", "local"]);
        cmd.env("TEST_WORKERS", status.to_string());
        result(&mut cmd, 0)["workers"][0]["compactions"].clone()
    };
    assert_eq!(reported(), 4);
    let usage = result(&mut w.slop(&["meter", "usage"]), 0);
    assert_eq!(usage["coverage"]["source_roots"]["codex"], "unreadable");

    let refused = |reason: &str| {
        assert_eq!(decision("inspect", &status, 1)["reason"], reason);
        assert_eq!(decision("verify", &status, 1)["action"], "unknown-figures");
        assert_eq!(reported(), "unknown");
        assert_eq!(run(true)["action"], reason);
        assert!(!marker.exists());
    };
    let other = w
        .home
        .join(".orca/runtime/.codex/sessions")
        .join(log.file_name().unwrap());
    let valid = fs::read(&log).unwrap();
    write_file(&other, &valid, 0o600);
    refused("unknown-session");
    fs::remove_file(&other).unwrap();
    fs::write(&log, format!("{meta}\n{context}\n")).unwrap();
    refused("unknown-figures");
    fs::write(&log, valid).unwrap();
    symlink(&log, &other).unwrap();
    assert_eq!(reported(), 4);
    let handle = w.home.join("installed/tmp/plot-session/demo.orca");
    fs::write(&handle, "term_other").unwrap();
    assert_eq!(run(false)["action"], "unconfirmed-run");
    fs::write(handle, "term_demo").unwrap();
    let roster = folder.join("roster.json");
    save(
        &roster,
        &json!({"drained":sha256(FAKE),"plots":{},"active":{}}),
    )
    .unwrap();
    assert_eq!(run(true)["action"], "owner-held");
    assert!(!folder.join("roster.lock").exists());
    assert_eq!(run(false)["action"], "owner-held");
    fs::remove_file(roster).unwrap();
    assert_eq!(sweep(&status, false, true)["action"], "unconfirmed-run");
    let launches = w.home.join("launches");
    let kept: Value = load(&marker).unwrap();
    assert_eq!(kept["sessions"], json!([]));
    assert_eq!(kept["waits"][0]["reason"], "unconfirmed-run");
    assert!(!launches.exists());
    for flag in ["Board question open: 1", "Window open: demo"] {
        fs::write(&notes, format!("{ready}{flag}\n")).unwrap();
        assert_eq!(run(false)["reason"], "open-question-or-window");
    }
    fs::write(&notes, ready.replace("host:local", "bot:Other")).unwrap();
    assert_eq!(run(false)["reason"], "other-owner");
    fs::write(&notes, ready).unwrap();
    let store = w.home.join(".local/state/slopmeister/board/board.sqlite3");
    private_dir(store.parent().unwrap());
    let db = rusqlite::Connection::open(store).unwrap();
    db.execute_batch("CREATE TABLE question (run TEXT, environment TEXT, details TEXT NOT NULL DEFAULT '{}'); INSERT INTO question (run, environment) VALUES ('run_abcdef','');").unwrap();
    assert_eq!(run(false)["action"], "question-not-clear");
    db.execute_batch("DELETE FROM question").unwrap();
    drop(db);
    assert_eq!(run(false)["action"], "redispatched");
    assert_eq!(run(false)["reason"], "already-handled");
    assert_eq!(fs::read_to_string(launches).unwrap(), "launch\n");
    check_timer(&w, &ws, &state, status.clone());
    // Unrelated entries still spend the walk budget even when none are collected.
    for n in 5000..20_000 {
        fs::write(log.with_file_name(n.to_string()), "").unwrap();
    }
    assert_eq!(
        decision("inspect", &status, 1)["reason"],
        "unavailable-meter"
    );
    assert_eq!(decision("verify", &status, 1)["action"], "unknown-figures");
}

#[test]
fn a_restart_accepts_a_kickoff_without_a_mode_line() {
    const SAVES: &[u8] = br#"#!/bin/sh
cat >"$HOME/kickoff"
printf '{"ok":true,"result":{"workspace":"%s/demo","confirmed":true}}\n' "$HOME"
"#;
    let next = "Continue from your task notes at ";
    let freeform = format!("Mode: freeform\n\n{next}");
    let unnamed = format!(
        "The first kickoff had no mode line. Your rules for that case apply to it and not to this text.\n\n{next}"
    );
    for (kickoff, action, start) in [
        ("demo\n\nMode: freeform\n", "redispatched", &*freeform),
        ("Read the ticket.\n", "redispatched", &*unnamed),
        // The next restart reads this text again.
        (&*unnamed, "redispatched", &*unnamed),
        ("Mode: sometimes\n\nRead.\n", "unknown-mode", ""),
        ("- mode: spine\n\nRead.\n", "unknown-mode", ""),
        ("1. **Mode** : spine\n\nRead.\n", "unknown-mode", ""),
        ("1\n2\n3\n4\n5\nMode: spine\n", "unknown-mode", ""),
        // Bytes that are no text.
        ("", "unknown-mode", ""),
    ] {
        let w = World::new();
        let ws = w.home.join("demo");
        private_dir(&ws);
        identity(&ws, "codex", SESSION);
        prepare(&w, &ws, SAVES);
        let saved = w.home.join("installed/tmp/plot-session/demo.md");
        let bytes = if kickoff.is_empty() {
            &b"\xff"[..]
        } else {
            kickoff.as_bytes()
        };
        write_file(&saved, bytes, 0o600);
        fs::write(
            ws.join("demo-NOTES.md"),
            format!("Context redispatch request: {SESSION}\nContext recovery owner: host:local\n"),
        )
        .unwrap();
        let usage = json!({"input_tokens":42,"output_tokens":1,"total_tokens":43});
        let compact = json!({"type":"compacted"});
        let rows = [
            json!({"type":"session_meta","payload":{"id":SESSION,"cwd":ws}}),
            json!({"type":"turn_context","payload":{"model":"sample"}}),
            compact.clone(),
            compact.clone(),
            compact,
            json!({"type":"event_msg","payload":{"type":"token_count","info":{"model_context_window":1000,"last_token_usage":usage}}}),
        ]
        .map(|r| format!("{r}\n"))
        .concat();
        let log = format!(".codex/sessions/rollout-demo-{SESSION}.jsonl");
        write_file(&w.home.join(log), rows, 0o600);
        let agent = json!({"state":"done","agentWait":null,"agentType":"codex","hasLivePty":true,"orcaSessionId":"live","updatedAt":10});
        let status =
            json!({"truncated":false,"worktrees":[{"path":ws,"hostId":"local","agents":[agent]}]});
        let mut cmd = w.slop(&["meter", "run"]);
        cmd.env_remove("XDG_STATE_HOME")
            .env("TEST_WORKERS", status.to_string());
        let row = result(&mut cmd, 0)["actions"][0].clone();
        assert_eq!(row["action"], action, "{kickoff}: {row}");
        let sent = fs::read_to_string(w.home.join("kickoff")).unwrap_or_default();
        assert_eq!(sent.is_empty(), start.is_empty(), "{kickoff}: {sent}");
        assert!(sent.starts_with(start), "{kickoff}: {sent}");
    }
}

#[test]
fn a_restart_that_waits_or_fails_keeps_the_worker_and_mails_once() {
    const STARTS: &[u8] = br#"#!/bin/sh
cat >/dev/null
echo launch >>"$HOME/launches"
case "$(cat "$HOME/start")" in
    works) printf '{"ok":true,"result":{"workspace":"%s/demo","confirmed":true}}\n' "$HOME"; exit ;;
    stops) rm "$HOME"/.local/state/slop/launch/*.json ;;
esac
echo '{"ok":false,"error":"terminal closure not confirmed; exists: private-canary"}'
exit 1
"#;
    // What the first start does, what the next one does, the terminals in between, and the outcome.
    // `held` drains the host for one run.
    for (first, next, between, terminals, launches, last) in [
        ("refuses", "refuses", "", "", 2, "launch-failed"),
        ("stops", "works", "", "[]", 2, "redispatched"),
        ("stops", "works", "held", "[]", 2, "redispatched"),
        ("stops", "works", "", "", 1, "skipped"),
    ] {
        let w = World::new();
        let ws = w.home.join("demo");
        private_dir(&ws);
        identity(&ws, "claude", SESSION);
        let state = prepare(&w, &ws, STARTS);
        let mut saved: Value = load(&state).unwrap();
        saved["tool"] = "claude".into();
        saved["manager_run"] = "bot:Demo".into();
        save(&state, &saved).unwrap();
        fs::write(
            ws.join("demo-NOTES.md"),
            format!("Context redispatch request: {SESSION}\nContext recovery owner: host:local\n"),
        )
        .unwrap();
        let log = w
            .home
            .join(format!(".claude/projects/demo/{SESSION}.jsonl"));
        let compact = json!({"type":"system","subtype":"compact_boundary"});
        let usage = json!({"input_tokens":42,"output_tokens":1,"cache_creation_input_tokens":0,"cache_read_input_tokens":0});
        let rows = [
            json!({"type":"user","cwd":ws,"sessionId":SESSION,"message":{"content":"x"}}),
            compact.clone(),
            compact.clone(),
            compact,
            json!({"type":"assistant","cwd":ws,"sessionId":SESSION,"message":{"model":"sample","id":"sample","usage":usage}}),
            json!({"type":"user","cwd":ws,"sessionId":SESSION,"toolUseResult":{"id":"t1","recurring":true,"durable":false,"nextFireAt":1}}),
        ]
        .map(|r| format!("{r}\n"))
        .concat();
        write_file(&log, &rows, 0o600);
        let mut agent = json!({"state":"working","workingMode":"monitoring","mainAgent":{"state":"done"},"agentWait":null,"agentType":"claude","hasLivePty":true,"orcaSessionId":"live","updatedAt":10});
        let run = |agents: Value, terminals: &str| {
            let status = json!({"truncated":false,"worktrees":[{"path":ws,"hostId":"local","agents":agents}]});
            let mut cmd = w.slop(&["meter", "run"]);
            cmd.env_remove("XDG_STATE_HOME")
                .env("TEST_WORKERS", status.to_string())
                .env("TEST_TERMINALS", terminals);
            result(&mut cmd, 0)["actions"][0].clone()
        };
        let mails = || {
            let calls = fs::read_to_string(w.home.join("calls")).unwrap();
            let sent = calls.matches("send --from term_demo --to bot:Demo --type handoff");
            (sent.count(), calls)
        };
        let handled = w.home.join(".local/state/slop/host-meter-handled.json");

        let waits = run(json!([agent]), "");
        assert_eq!(waits["action"], "background-open", "{waits}");
        assert_eq!((&waits["kind"], mails().0), (&json!("timer"), 0));
        let mut kept: Value = load(&handled).unwrap();
        kept["waits"][0]["since"] = 1.into();
        save(&handled, &kept).unwrap();
        assert_eq!(run(json!([agent]), "")["mail"], "sent");
        assert_eq!(run(json!([agent]), "")["mail"], Value::Null);
        assert_eq!(mails().0, 1);
        assert!(mails().1.contains("still open: timer"));

        // The worker ends its timer, so the restart starts and fails.
        let ended = json!({"type":"user","cwd":ws,"sessionId":SESSION,"toolUseResult":{"id":"t1"}});
        write_file(&log, format!("{rows}{ended}\n"), 0o600);
        agent["state"] = "done".into();
        fs::write(w.home.join("start"), first).unwrap();
        let failed = run(json!([agent]), "");
        assert_eq!(failed["action"], "launch-failed", "{failed}");
        assert_eq!(failed["reason"], "terminal closure not confirmed");
        assert_eq!((&failed["mail"], mails().0), (&json!("sent"), 2));
        assert!(!mails().1.contains("private-canary"));

        // One more try, unless something can still run in the workspace. Then nothing more.
        let agents = if first == "refuses" {
            json!([agent])
        } else {
            json!([])
        };
        fs::write(w.home.join("start"), next).unwrap();
        if between == "held" {
            let roster = handled.with_file_name("roster.json");
            let drained = json!({"drained":sha256(STARTS),"plots":{},"active":{}});
            save(&roster, &drained).unwrap();
            assert_eq!(run(agents.clone(), terminals)["action"], "owner-held");
            fs::remove_file(roster).unwrap();
        }
        let second = run(agents.clone(), terminals);
        assert_eq!(second["action"], last, "{second}");
        assert_eq!(second["mail"], Value::Null);
        let third = run(agents, terminals);
        assert!(third.is_null() || third["reason"] == "already-handled");
        let started = fs::read_to_string(w.home.join("launches")).unwrap();
        assert_eq!((started.lines().count(), mails().0), (launches, 2));
    }
}

#[test]
fn a_lasting_refusal_mails_once_and_a_normal_wait_never() {
    let w = World::new();
    let ws = w.home.join("demo");
    private_dir(&ws);
    identity(&ws, "codex", SESSION);
    let state = prepare(&w, &ws, FAKE);
    let mut saved: Value = load(&state).unwrap();
    saved["manager_run"] = "bot:Demo".into();
    save(&state, &saved).unwrap();
    let log = w
        .home
        .join(format!(".codex/sessions/rollout-demo-{SESSION}.jsonl"));
    let rows = [
        json!({"type":"session_meta","payload":{"id":SESSION,"cwd":ws}}),
        json!({"type":"turn_context","payload":{"model":"sample"}}),
        json!({"type":"compacted"}),
        json!({"type":"compacted"}),
        json!({"type":"compacted"}),
        json!({"type":"event_msg","payload":{"type":"token_count","info":{"model_context_window":1000,"last_token_usage":{"input_tokens":42,"output_tokens":1,"total_tokens":43}}}}),
    ];
    write_file(&log, rows.map(|r| format!("{r}\n")).concat(), 0o600);
    let notes = ws.join("demo-NOTES.md");
    let ready =
        format!("Context redispatch request: {SESSION}\nContext recovery owner: host:local\n");
    fs::write(&notes, &ready).unwrap();
    // The Run of the worker, its turn and the terminals that Orca lists.
    let run = |id: &str, turn: &str, terminals: &str| {
        let agent = json!({"state":turn,"agentWait":null,"agentType":"codex","hasLivePty":true,"orcaSessionId":"live","updatedAt":10});
        let status =
            json!({"truncated":false,"worktrees":[{"path":ws,"hostId":"local","agents":[agent]}]});
        let mut cmd = w.slop(&["meter", "run"]);
        cmd.env_remove("XDG_STATE_HOME")
            .env("TEST_WORKERS", status.to_string())
            .env("TEST_TERMINALS", terminals)
            .env("TEST_RUN", id);
        result(&mut cmd, 0)["actions"][0].clone()
    };
    let (wrong, right) = ("run_123456", "run_abcdef");
    let file = w.home.join(".local/state/slop/host-meter-handled.json");
    // Lets a refusal stand for longer than 30 minutes.
    let age = |reason: &str| {
        let wait = json!({"session":SESSION,"reason":reason,"since":1,"mailed":false});
        save(&file, &json!({"version":1,"sessions":[],"waits":[wait]})).unwrap();
    };
    let waits = || load::<Value>(&file).unwrap()["waits"].clone();
    let mails = || {
        let calls = fs::read_to_string(w.home.join("calls")).unwrap();
        let sent = calls.matches("send --from term_demo --to bot:Demo --type handoff");
        (sent.count(), calls)
    };

    let first = run(wrong, "done", "");
    assert_eq!(
        (&first["action"], mails().0),
        (&json!("unconfirmed-run"), 0)
    );
    age("unconfirmed-run");
    // Another workspace has the saved terminal now, so the notice waits for the next run.
    let foreign = r#"[{"handle":"term_demo","worktreePath":"/other"}]"#;
    let kept = run(wrong, "done", foreign);
    assert_eq!((&kept["mail"], mails().0), (&json!("not-sent"), 0));
    assert!(kept["mailError"].to_string().contains("another workspace"));
    // A closed terminal still names the sender.
    assert_eq!(run(wrong, "done", "[]")["mail"], "sent");
    for _ in 0..2 {
        assert_eq!(run(wrong, "done", "")["mail"], Value::Null);
    }
    let (count, calls) = mails();
    assert_eq!(count, 1);
    assert!(calls.contains("Reason: unconfirmed-run") && calls.contains("automatic notice"));

    // A turn that runs and an open question mail nothing and end the refusal before them.
    age("unconfirmed-run");
    assert_eq!(run(wrong, "working", "")["action"], "turn-not-ended");
    assert_eq!(waits(), json!([]));
    let store = w.home.join(".local/state/slopmeister/board/board.sqlite3");
    private_dir(store.parent().unwrap());
    let db = rusqlite::Connection::open(&store).unwrap();
    db.execute_batch("CREATE TABLE question (run TEXT, environment TEXT, details TEXT NOT NULL DEFAULT '{}'); INSERT INTO question (run, environment) VALUES ('run_abcdef','');").unwrap();
    drop(db);
    age("question-not-clear");
    assert_eq!(run(right, "done", "")["action"], "question-not-clear");
    assert_eq!((waits(), mails().0), (json!([]), 1));

    // A board that nobody can read is no open question.
    fs::write(&store, "no database").unwrap();
    age("board-unreadable");
    assert_eq!(run(right, "done", "")["mail"], "sent");
    // A bad line in the notes counts only once the turn has ended.
    fs::write(&notes, ready.replace("host:local", "nobody")).unwrap();
    age("bad-owner-line");
    assert_eq!(run(right, "working", "")["mail"], Value::Null);
    age("bad-owner-line");
    let bad = run(right, "done", "");
    assert_eq!(bad["mail"], "sent", "{bad}");
    // Missing notes and notes that nobody can read ask for nothing.
    fs::remove_file(&notes).unwrap();
    assert!(run(right, "done", "").is_null());
    symlink("/dev/null", &notes).unwrap();
    assert!(run(right, "done", "").is_null());
    assert_eq!(mails().0, 3);
}

#[test]
fn claude_count_uses_the_start_folder() {
    let w = World::new();
    let ws = w.home.join("demo");
    private_dir(&ws);
    identity(&ws, "claude", SESSION);
    let log = w
        .home
        .join(format!(".claude/projects/demo/{SESSION}.jsonl"));
    let other = w.home.join("other");
    let compact = json!({"type":"system","subtype":"compact_boundary"});
    let mut inspect = w.slop(&["redispatch", "inspect", "--workspace"]);
    inspect.arg(&ws);
    for (start, moved, count, reason) in [
        (&ws, &other, json!(3), Value::Null),
        (&other, &ws, Value::Null, json!("other-folder")),
    ] {
        let rows = [
            json!({"type":"mode","sessionId":SESSION}),
            json!({"type":"user","cwd":start,"sessionId":SESSION,"message":{"content":"x"}}),
            compact.clone(),
            compact.clone(),
            compact.clone(),
            json!({"type":"assistant","cwd":moved,"sessionId":SESSION,"message":{"model":"sample","id":"sample","usage":{"input_tokens":42,"output_tokens":1,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}),
        ];
        write_file(&log, rows.map(|r| format!("{r}\n")).concat(), 0o600);
        let out = result(&mut inspect, 1);
        assert_eq!((&out["compactions"], &out["reason"]), (&count, &reason));
    }
}

#[test]
fn a_large_log_folder_keeps_the_restart_and_the_search_stays_strict() {
    let w = World::new();
    let ws = w.home.join("demo");
    private_dir(&ws);
    identity(&ws, "claude", SESSION);
    let root = w.home.join(".claude/projects");
    let log = root.join(format!("demo/{SESSION}.jsonl"));
    let rows = [
        json!({"type":"system","subtype":"compact_boundary"}),
        json!({"type":"assistant","cwd":ws,"sessionId":SESSION,"message":{"model":"sample","id":"sample","usage":{"input_tokens":42,"output_tokens":1,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}),
    ]
    .map(|r| format!("{r}\n"))
    .concat();
    write_file(&log, &rows, 0o600);
    let count = |reason: Value| {
        let mut inspect = w.slop(&["redispatch", "inspect", "--questions-clear"]);
        inspect.args(["--windows-clear", "--workspace"]).arg(&ws);
        let out = result(&mut inspect, i32::from(!reason.is_null()));
        let count = if reason.is_null() {
            json!(1)
        } else {
            json!(null)
        };
        assert_eq!((&out["compactions"], &out["reason"]), (&count, &reason));
    };
    let results = root.join("demo/other/tool-results");
    fs::create_dir_all(&results).unwrap();
    for n in 0..10_001 {
        fs::write(results.join(format!("{n}.txt")), "").unwrap();
        fs::write(root.join(format!("demo/{n}.jsonl")), "").unwrap();
    }
    count(Value::Null);

    // A second log with this number in any project folder refuses.
    let second = root.join(format!("second/{SESSION}.jsonl"));
    write_file(&second, &rows, 0o600);
    count("unknown-session".into());
    fs::remove_file(second).unwrap();
    count(Value::Null);

    // A folder that hides its logs and a folder with too many projects refuse too.
    let closed = root.join("second");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    count("unavailable-meter".into());
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
    for n in 0..20_000 {
        fs::create_dir(root.join(n.to_string())).unwrap();
    }
    count("unavailable-meter".into());
}

#[test]
fn agy_recovery_reads_committed_bindings_in_a_readable_store() {
    let w = World::new();
    let ws = w.home.join("demo");
    private_dir(&ws);
    identity(&ws, "agy", SESSION);
    let state = prepare(&w, &ws, FAKE);
    let mut saved: Value = load(&state).unwrap();
    saved["tool"] = "agy".into();
    save(&state, &saved).unwrap();
    write_file(
        &ws.join("demo-NOTES.md"),
        format!("Context redispatch request: {SESSION}\nContext recovery owner: host:local\n"),
        0o600,
    );
    let root = w.home.join(".gemini/antigravity-cli");
    let log = root
        .join("brain")
        .join(SESSION)
        .join(".system_generated/logs/transcript.jsonl");
    let checkpoint = r##"{"type":"CHECKPOINT","source":"SYSTEM","status":"DONE","content":"# Resuming from a compaction"}"##;
    write_file(&log, format!("{checkpoint}\n").repeat(3), 0o600);
    let db = root.join("conversation_summaries.db");
    let writer = rusqlite::Connection::open(&db).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&db, fs::Permissions::from_mode(0o644)).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL;
        CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY,
        parent_conversation_id TEXT,workspace_uris TEXT,last_modified_time TEXT)",
        )
        .unwrap();
    writer
        .execute(
            "INSERT INTO conversation_summaries VALUES (?1,NULL,?2,'2026-01-01')",
            [
                SESSION,
                &json!([format!("file://{}", ws.display())]).to_string(),
            ],
        )
        .unwrap();
    let agent = json!({"state":"done","agentWait":null,"agentType":"antigravity","hasLivePty":true,"orcaSessionId":"live","updatedAt":10});
    let status =
        json!({"truncated":false,"worktrees":[{"path":ws,"hostId":"local","agents":[agent]}]});
    let bin = w.home.join("bin");
    write_file(&bin.join("lsof"), "#!/bin/sh\nexit 0\n", 0o700);
    let run = |args: &[&str], code| {
        let mut cmd = w.slop(args);
        cmd.env("TEST_WORKERS", status.to_string())
            .env_remove("XDG_STATE_HOME")
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            );
        result(&mut cmd, code)
    };
    let path = ws.to_str().unwrap();
    let inspect = ["redispatch", "inspect", "--workspace", path];
    let verify = [
        "redispatch",
        "verify",
        "--workspace",
        path,
        "--tool",
        "agy",
        "--session-id",
        SESSION,
        "--owner-run",
        "host:local",
        "--self-run",
        "host:local",
        "--handoff-checked",
        "--questions-clear",
        "--windows-clear",
    ];
    let workers = || {
        run(&["worker", "status", "--environment", "local"], 0)["workers"][0]["compactions"].clone()
    };
    let sweep = || run(&["meter", "run", "--dry-run"], 0)["actions"][0]["action"].clone();
    assert_eq!(run(&inspect, 0)["compactions"], 3);
    assert_eq!(workers(), 3);
    assert_eq!(run(&verify, 0)["action"], "redispatch");
    assert_eq!(sweep(), "would-redispatch");
    assert_eq!(
        run(&["meter", "usage"], 0)["coverage"]["source_roots"]["agy"],
        "present"
    );
    writer
        .execute_batch("UPDATE conversation_summaries SET parent_conversation_id='other'")
        .unwrap();
    assert_eq!(run(&inspect, 1)["reason"], "unknown-session");
    assert_eq!(workers(), "unknown");
    assert_eq!(run(&verify, 1)["action"], "unknown-figures");
    assert_eq!(sweep(), "unknown-session");
}

fn check_timer(w: &World, ws: &Path, state: &Path, mut status: Value) {
    let bot = w.home.join(".orca/bots/demo");
    let watch = bot.join(".slopmeister-tmp/worker-watch");
    private_dir(&watch);
    write_file(&bot.join("bot.json"), r#"{"id":"demo"}"#, 0o600);
    let roster = watch.join("roster.json");
    let member = json!({"workspace":ws,"host":"local","session":SESSION,"since":10,"nudged":10});
    let next = "00000000-0000-0000-0000-000000000002";
    status["worktrees"][0]["agents"][0]["orcaSessionId"] = next.into();
    let worker = |args: &[&str]| {
        let mut cmd = w.slop(&["worker"]);
        cmd.current_dir(&bot)
            .args(args)
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .env("TEST_WORKERS", status.to_string());
        cmd
    };
    for manager in ["bot:Other", "bot:Demo"] {
        let mut saved: Value = load(state).unwrap();
        saved["manager_run"] = manager.into();
        save(state, &saved).unwrap();
        save(
            &roster,
            &json!({"owner":{"workspace":bot,"handle":"chat","run":"bot:Demo"},"workers":[member]}),
        )
        .unwrap();
        // A warning about the session from before the restart.
        let due = watch.join("due.json");
        let warning =
            json!({"host":"local","workspace":ws,"orcaSessionId":SESSION,"review":"over-limit"});
        save(&due, &json!({"workers":[warning],"reminder":"wake"})).unwrap();
        let stalls = watch.join("stalls.json");
        if stalls.exists() {
            fs::remove_file(&stalls).unwrap();
        }
        let mut timer = worker(&["timer"]).spawn().unwrap();
        // 60 seconds, only against a hang.
        let current = (0..1200).find_map(|_| {
            std::thread::sleep(Duration::from_millis(50));
            let row = load::<Value>(&roster).unwrap()["workers"][0].clone();
            (row != member || stalls.exists()).then_some(row)
        });
        let warnings = load::<Value>(&due).map_or(json!([]), |v| v["workers"].clone());
        result(&mut worker(&["watch", "--run", "bot:Demo"]), 0);
        assert!(timer.wait().unwrap().success());
        let current = current.expect("no watch decision");
        if manager == "bot:Demo" {
            assert_eq!(current["session"], next);
            assert_eq!(current["nudged"], 0);
            assert_eq!(warnings, json!([]));
        } else {
            assert_eq!(current, member);
            assert_eq!(warnings, json!([warning]));
        }
    }
}

/// An answer on the board names the Run that asked. A restarted worker sits in a new terminal and must still get it.
#[test]
fn a_restarted_worker_keeps_its_run() {
    restart_inbox("ready", 1, None);
}

#[test]
fn a_restarted_worker_keeps_its_run_after_a_brief_refusal() {
    restart_inbox("run-use", 2, None);
}

#[test]
fn a_restarted_worker_can_retry_the_binding_check() {
    restart_inbox("run-current", 1, None);
}

#[test]
fn a_restarted_worker_stops_if_another_run_appears() {
    restart_inbox("foreign", 1, Some("foreign inbox binding"));
}

#[test]
fn a_restarted_worker_reports_a_lasting_refusal() {
    restart_inbox("always", 3, Some("terminal_handle_stale"));
    restart_inbox("missing", 1, Some("run_not_found"));
}

fn restart_inbox(refusal: &str, attempts: usize, failure: Option<&str>) {
    let w = World::new();
    let ws = w.home.join("demo");
    private_dir(&ws);
    prepare(&w, &ws, FAKE);
    let orca = w.home.join("bin/restarted-orca");
    write_file(
        &orca,
        r#"#!/bin/sh
set -eu
echo "$*" >> "$HOME/orca-calls"
run() { printf '{"ok":true,"result":{"run":{"id":"%s","objective":"demo","coordinator_handle":"term_new","legacy":0}}}' "$1"; }
refuse() {
    printf '{"ok":false,"error":{"code":"%s"}}' "$1"
    exit 1
}
if ! test -f "$HOME/refused"; then
    case "$REFUSAL $2" in
        "run-current run-current"|"run-use run-use"|"foreign run-use")
            touch "$HOME/refused"
            refuse stable_pane_required ;;
    esac
elif test "$REFUSAL $2" = "foreign run-current"; then
    run run_other
    exit 0
fi
case "$1 $2" in
    "terminal list") printf '{"ok":true,"result":{"truncated":false,"terminals":[{"handle":"term_new","worktreePath":"%s/demo"}]}}' "$HOME" ;;
    "orchestration run-current") echo '{"ok":true,"result":{"run":null}}' ;;
    "orchestration run-use")
        case "$REFUSAL" in
            always) refuse terminal_handle_stale ;;
            missing) refuse run_not_found ;;
        esac
        run "$4" ;;
    "orchestration run-create") run run_other ;;
esac
"#,
        0o700,
    );
    // The launcher calls this start alone, so it takes no --json.
    let out = Command::new(env!("CARGO_BIN_EXE_slop"))
        .env_clear()
        .env("HOME", &w.home)
        .env("PATH", "/usr/bin:/bin")
        .arg("__inbox")
        .current_dir(&ws)
        .env("PLOT_SESSION_ORCA", &orca)
        .env("ORCA_TERMINAL_HANDLE", "term_new")
        .env("REFUSAL", refusal)
        .output()
        .unwrap();
    if let Some(code) = failure {
        assert!(!out.status.success(), "{out:?}");
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(error.contains(code), "{error}");
        if refusal != "foreign" {
            assert!(error.contains("run-use"), "{error}");
        }
    } else {
        assert!(out.status.success(), "{out:?}");
    }
    let records = w.home.join("installed/tmp/plot-session");
    let run = fs::read_to_string(records.join("demo.run")).unwrap();
    assert_eq!(run.trim(), "run_abcdef");
    let calls = fs::read_to_string(w.home.join("orca-calls")).unwrap();
    assert!(calls.contains("run-use --id run_abcdef --from term_new"));
    assert_eq!(calls.matches("run-use").count(), attempts, "{calls}");
    assert!(!calls.contains("run-create"), "{calls}");
}
