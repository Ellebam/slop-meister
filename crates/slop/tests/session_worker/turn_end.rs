use super::*;
use std::io::Write;
use std::process::Stdio;
use std::time::{Duration, Instant};

const SESSION: &str = "00000000-0000-0000-0000-000000000001";

struct Worker {
    w: World,
    ws: PathBuf,
    tool: &'static str,
}

impl Worker {
    fn new(tool: &'static str) -> Self {
        let w = World::new();
        let ws = w.home.join("demo");
        private_dir(&ws);
        identity(&ws, tool, SESSION);
        let records = w.home.join(".slopmeister/checkout/tmp/plot-session");
        write_file(&records.join("demo.run"), "run_abcdef\n", 0o600);
        let worker = Self { w, ws, tool };
        worker.compactions(0);
        worker.notes("# Demo\n");
        worker
    }
    fn notes(&self, text: &str) {
        fs::write(self.ws.join("demo-NOTES.md"), text).unwrap();
    }
    fn compactions(&self, count: usize) {
        self.log(count, "");
    }
    fn log(&self, count: usize, end: &str) {
        let ws = &self.ws;
        let log = format!(".claude/projects/demo/{SESSION}.jsonl");
        let compact = json!({"type":"system","subtype":"compact_boundary"});
        let usage = json!({"input_tokens":42,"output_tokens":1,"cache_creation_input_tokens":0,"cache_read_input_tokens":0});
        let user = json!({"type":"user","cwd":ws,"sessionId":SESSION,"message":{"content":"private-canary"}});
        let reply = json!({"type":"assistant","cwd":ws,"sessionId":SESSION,"message":{"model":"sample","id":"sample","usage":usage}});
        let rows = format!(
            "{user}\n{}{reply}\n{end}",
            format!("{compact}\n").repeat(count)
        );
        write_file(&self.w.home.join(log), rows, 0o600);
    }
    fn event(&self) -> Value {
        if self.tool == "agy" {
            json!({"hookEventName":"Stop","conversationId":SESSION,"continuationActive":false,"terminationReason":"NO_TOOL_CALL"})
        } else {
            json!({"hook_event_name":"Stop","session_id":SESSION,"stop_hook_active":false})
        }
    }
    fn end(&self, event: &str, env: &[(&str, &str)]) -> String {
        let mut cmd = self.w.command(SLOP);
        cmd.args(["hook", "turn-end"])
            .env("SLOPMEISTER_SESSION_WORKSPACE", &self.ws)
            .env("ORCA_TERMINAL_HANDLE", "term_demo")
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        // A hook that has nothing to check may leave before it reads the event.
        let _ = child.stdin.take().unwrap().write_all(event.as_bytes());
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(!text.contains("private-canary"), "{text}");
        text
    }
    fn text(&self, env: &[(&str, &str)]) -> String {
        let out = self.end(&self.event().to_string(), env);
        if out.is_empty() {
            return out;
        }
        let reply: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(reply["decision"], "block");
        reply["reason"].as_str().unwrap().to_owned()
    }
}

const MAIL: (&str, &str) = (
    "TEST_MAIL",
    r#"[{"id":"msg_one","subject":"private-canary","from_handle":"private-canary","body":"private-canary"}]"#,
);

#[test]
fn a_turn_end_says_once_what_the_worker_must_do() {
    let t = Worker::new("claude");
    let start = Instant::now();
    assert_eq!(t.text(&[]), "");
    assert!(start.elapsed() < Duration::from_secs(2));

    let mail = t.text(&[MAIL]);
    assert!(mail.contains("1 unread mail"), "{mail}");
    assert!(mail.contains("orchestration check --terminal term_demo --run run_abcdef"));
    let calls = fs::read_to_string(t.w.home.join("calls")).unwrap();
    assert!(
        calls.lines().all(|call| call.contains(" --peek ")),
        "{calls}"
    );

    t.notes(&"x".repeat(65 * 1024));
    let large = t.text(&[]);
    assert!(
        large.contains("64 KB") && !large.contains("mail"),
        "{large}"
    );

    t.compactions(3);
    let all = t.text(&[MAIL]);
    for part in ["1 unread mail", "64 KB", "3 times"] {
        assert!(all.contains(part), "{all}");
    }

    t.notes("# Demo\n");
    let restart = t.text(&[]);
    for part in ["3 times", "background work is open", "Restart blocked:"] {
        assert!(restart.contains(part), "{restart}");
    }
    t.notes("Context redispatch request: other\n");
    assert!(t.text(&[]).contains("3 times"));
    t.notes(&format!("Context redispatch request: {SESSION}\n"));
    assert!(t.text(&[]).contains("Context recovery owner:"));
    let asked =
        format!("Context redispatch request: {SESSION}\nContext recovery owner: host:local\n");
    for silent in [asked.as_str(), "- Restart blocked: question 12\n"] {
        t.notes(silent);
        assert_eq!(t.text(&[]), "", "{silent}");
        assert!(t.text(&[MAIL]).contains("1 unread mail"));
    }
    t.notes("# Demo\n");
    let timer = |result: Value| {
        format!(
            "{}\n",
            json!({"type":"user","cwd":t.ws,"sessionId":SESSION,"toolUseResult":result})
        )
    };
    let open = timer(json!({"id":"t1","recurring":true,"durable":false,"nextFireAt":1}));
    t.log(3, &open);
    assert_eq!(t.text(&[]), "");
    t.log(3, &format!("{open}{}", timer(json!({"id":"t1"}))));
    assert!(t.text(&[]).contains("3 times"));
    for speaks in ["Restart blocked:\n", "Restart blocked: none\n"] {
        t.notes(speaks);
        assert!(t.text(&[]).contains("3 times"), "{speaks}");
    }
}

#[test]
fn a_turn_end_is_silent_for_everyone_else() {
    let t = Worker::new("claude");
    let mut second = t.event();
    second["stop_hook_active"] = true.into();
    let mut other = t.event();
    other["session_id"] = "00000000-0000-0000-0000-000000000002".into();
    for event in [second.to_string(), other.to_string(), String::new()] {
        assert_eq!(t.end(&event, &[MAIL]), "", "{event}");
    }
    // A dispatcher is a bot, and a proof session is a helper of its owner. The launcher starts both.
    let state = t.ws.join(".slopmeister-config/state.json");
    private_dir(state.parent().unwrap());
    let event = t.event().to_string();
    for run in ["dispatcher", "proof"] {
        save(&state, &json!({"run":run})).unwrap();
        assert_eq!(t.end(&event, &[MAIL]), "", "{run}");
    }
    let home = t.w.home.to_str().unwrap();
    let event = t.event().to_string();
    assert_eq!(
        t.end(&event, &[MAIL, ("SLOPMEISTER_SESSION_WORKSPACE", home)]),
        ""
    );
    let calls = t.w.home.join("calls");
    assert!(!calls.exists());
    save(&state, &json!({"run":"worker"})).unwrap();
    assert!(t.text(&[MAIL]).contains("1 unread mail"));
}

#[test]
fn a_failed_check_names_itself_and_its_reason() {
    let t = Worker::new("claude");
    for (fault, reason) in [("down", "runtime_unavailable"), ("run", "run_not_found")] {
        let text = t.text(&[("TEST_CHECK", fault)]);
        assert!(
            text.contains(&format!("mail check failed ({reason})")),
            "{text}"
        );
        assert_eq!(text.lines().count(), 2, "{text}");
    }
    let start = Instant::now();
    let slow = t.text(&[("TEST_CHECK", "slow")]);
    assert!(
        slow.contains("mail check failed (no answer within 1.5 seconds)"),
        "{slow}"
    );
    assert!(start.elapsed() < Duration::from_secs(4));
    // The call to Orca is its own process group, and none of it may outlive the hook.
    let group = fs::read_to_string(t.w.home.join("calls.slow")).unwrap();
    let alive = || {
        std::process::Command::new("/bin/sh")
            .args(["-c", "kill -s 0 -- \"-$1\" 2>/dev/null", "sh", group.trim()])
            .status()
            .unwrap()
            .success()
    };
    // A killed process still answers until the system has cleared it away, on a busy computer a few milliseconds.
    let end = Instant::now() + Duration::from_secs(1);
    while alive() {
        assert!(Instant::now() < end, "Orca call {group} still runs");
        std::thread::sleep(Duration::from_millis(10));
    }

    let notes = t.ws.join("demo-NOTES.md");
    fs::remove_file(&notes).unwrap();
    assert_eq!(t.text(&[]), "");
    std::os::unix::fs::symlink("/etc/hostname", &notes).unwrap();
    assert!(t.text(&[]).contains("notes check failed (cannot read "));
    fs::remove_file(&notes).unwrap();

    fs::remove_dir_all(t.w.home.join(".claude")).unwrap();
    assert!(
        t.text(&[])
            .contains("context check failed (unknown-session)")
    );
}

#[test]
fn each_client_gets_the_reply_it_understands() {
    let t = Worker::new("agy");
    let quiet = "{\"decision\":\"\"}\n";
    let mut event = t.event();
    let reply: Value = serde_json::from_str(&t.end(&event.to_string(), &[MAIL])).unwrap();
    assert_eq!(reply["decision"], "continue");
    assert!(reply["reason"].as_str().unwrap().contains("1 unread mail"));
    event["terminationReason"] = "USER_CANCELED".into();
    assert_eq!(t.end(&event.to_string(), &[MAIL]), quiet);
    event = t.event();
    event["continuationActive"] = true.into();
    assert_eq!(t.end(&event.to_string(), &[MAIL]), quiet);

    // OpenCode has no hook, so its worker runs the same command by hand.
    let t = Worker::new("opencode");
    assert_eq!(t.end("", &[]), "");
    let text = t.end("", &[MAIL]);
    assert!(
        text.contains("1 unread mail") && !text.contains("context"),
        "{text}"
    );
}
