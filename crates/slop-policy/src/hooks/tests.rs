use super::guard;
use serde_json::json;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn patch_target_and_link_are_checked_before_writing() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let private = home.join(".codex/memories");
    fs::create_dir_all(&private).unwrap();
    symlink(&private, home.join("linked")).unwrap();
    for (target, deny) in [
        ("notes.md", false),
        ("linked/new", true),
        (".codex/Memories/a", true),
        (".codex/memories_old/notes", false),
        (".claude/projects/demo/memory/a", true),
    ] {
        let event = json!({"tool_name":"apply_patch","cwd":home,"tool_input":{"command":format!("*** Move to: {target}")}});
        let (status, reply) = guard(false, &event, home, None, &[]);
        assert_eq!(status, 0);
        if deny {
            assert_eq!(
                reply.unwrap()["hookSpecificOutput"]["permissionDecision"],
                "deny",
                "{target}"
            );
        } else {
            assert!(reply.is_none(), "{target}");
        }
    }
    assert_eq!(
        guard(
            false,
            &json!({}),
            std::path::Path::new("relative"),
            None,
            &[]
        ),
        (2, None)
    );
}

#[test]
fn home_and_session_are_both_enforced() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let file = home.join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let decide = |line: &str, session: Option<&str>, cwd: &std::path::Path| {
        let event = json!({"toolCall":{"args":{"CommandLine":line}},"cwd":cwd});
        let (status, result) = guard(true, &event, home, session, &[]);
        assert_eq!(status, 0);
        result.unwrap()["decision"].as_str().unwrap().to_owned()
    };
    assert_eq!(decide("echo ok", None, home), "deny");
    fs::write(&file, include_bytes!("../../../../dist/agy/settings.json")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let session = Some(r#"["command(example write)"]"#);
    for (line, result) in [
        ("echo ok", "allow"),
        ("gh api --method GET repos/demo", "allow"),
        ("gh api --method POST repos/demo", "deny"),
        ("echo ok | sh -lc 'example write file'", "deny"),
        ("echo $(example write)", "deny"),
        ("A='one two' example 2>/dev/null write", "deny"),
        ("example read", "allow"),
    ] {
        assert_eq!(decide(line, session, home), result, "{line}");
    }
    assert_eq!(decide("echo ok", Some("invalid"), home), "deny");
    let bot = home.join(".orca/bots/agent");
    fs::create_dir_all(&bot).unwrap();
    let terminal = "/usr/bin/orca-ide terminal close";
    assert_eq!(decide(terminal, None, home), "deny");
    assert_eq!(decide(terminal, None, &bot), "allow");
    assert_eq!(
        decide(
            terminal,
            Some(r#"["command(/usr/bin/orca-ide terminal close)"]"#),
            &bot
        ),
        "deny"
    );
    let source = format!(
        r#"{}
[[command]]
prefixes = ["* bot item set --ask*", "* bot item set * --ask*"]
decision = "deny"
why = "Keep approval requests on the board."
"#,
        crate::rules::SOURCE
    );
    let settings = crate::api::render(crate::api::Client::Agy, &source).unwrap();
    fs::write(&file, settings).unwrap();
    for (line, result) in [
        ("orca bot item set --ask question", "deny"),
        (
            "/usr/bin/orca-ide bot item set --id demo --ask-file file",
            "deny",
        ),
        ("orca bot item set --comment text", "allow"),
        (
            "/usr/bin/orca-ide bot item set --id demo --comment-file file",
            "allow",
        ),
    ] {
        assert_eq!(decide(line, None, &bot), result, "{line}");
    }
}

#[test]
fn recorded_events_match_the_python_guards() {
    use std::process::Command;
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, include_bytes!("../../../../dist/agy/settings.json")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let cases = json!([
        [false,{"tool_name":"Bash","tool_input":{"command":"echo hello"}}],
        [false,{"tool_name":"apply_patch","cwd":home.path(),"tool_input":{"command":"*** Update File: .codex/memories/notes.md"}}],
        [false,{"tool_name":"apply_patch","cwd":home.path(),"tool_input":{"command":"*** Add File: notes.md"}}],
        [false,{"tool_name":"Bash","tool_input":null}],
        [true,{"toolCall":{"args":{"CommandLine":"gh api -X GET repos/demo"}}}],
        [true,{"toolCall":{"args":{"CommandLine":"gh api -X POST repos/demo"}}}],
        [true,{"toolCall":{"args":{"CommandLine":"echo ok | sh -c 'example write file'"}}}],
        [true,{"toolCall":{"args":{"CommandLine":"echo $(case x in item) example write ;; esac)"}}}],
        [true,{"toolCall":{"args":{"CommandLine":"echo 'first\nexample write file\nlast'"}}}],
        [true,{"toolCall":{"args":{"CommandLine":"example write; example delete"}}}],
        [true,{"toolCall":{"args":{"CommandLine":"echo hello"}}}],
        [false,{"tool_name":"Bash","tool_input":{"command":"defaults write -g AppleLanguages -array de"}}],
        [false,{"tool_name":"Bash","tool_input":{"command":"defaults write /sim/.GlobalPreferences AppleLanguages -array de"}}],
        [false,{"tool_name":"Bash","tool_input":{"command":"defaults delete /sim/.GlobalPreferences.plist AppleLanguages"}}],
        [false,{"tool_name":"Bash","tool_input":{"command":"xcrun simctl spawn 1234 defaults write -g AppleLanguages -array de"}}],
        [false,{"tool_name":"Bash","tool_input":{"command":"defaults read -g AppleLanguages"}}],
        [true,{"toolCall":{"args":{"CommandLine":"defaults write /sim/.GlobalPreferences AppleLanguages -array de"}}}],
        [true,{"toolCall":{"args":{"CommandLine":"/usr/bin/defaults -currentHost delete NSGlobalDomain AppleLanguages"}}}],
        [true,{"toolCall":{"args":{"CommandLine":"xcrun simctl spawn 1234 defaults write -g AppleLanguages -array de"}}}],
        [true,{"toolCall":{"args":{"CommandLine":"defaults read -g AppleLanguages"}}}]
    ]);
    let session = r#"["command(example delete)", "command(example write)"]"#;
    let script = r#"
import json,sys
sys.path.insert(0,'.')
from slopmeister.session import memory_guard, agy_guard
home, events, extra=sys.argv[1:]
def decision(agy,event):
    if agy:
        return agy_guard.decision(event,home,extra)
    reason=memory_guard._reason(event,memory_guard.PRIVATE_MEMORY_PATHS,home)
    if reason is not None:
        return dict(hookSpecificOutput=dict(hookEventName="PreToolUse",permissionDecision="deny",permissionDecisionReason=reason))
print(json.dumps([decision(*row) for row in json.loads(events)]))
"#;
    let result = Command::new("python3")
        .args(["-I", "-S", "-B", "-c", script])
        .arg(home.path())
        .arg(cases.to_string())
        .arg(session)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let baseline: Vec<serde_json::Value> = serde_json::from_slice(&result.stdout).unwrap();
    let results = cases
        .as_array()
        .unwrap()
        .iter()
        .map(|case| {
            let (status, reply) = guard(
                case[0].as_bool().unwrap(),
                &case[1],
                home.path(),
                Some(session),
                &[],
            );
            assert_eq!(status, 0);
            reply.unwrap_or_default()
        })
        .collect::<Vec<_>>();
    assert_eq!(results.len(), baseline.len());
    for (index, (actual, expected)) in results.iter().zip(&baseline).enumerate() {
        assert_eq!(actual, expected, "event {index}");
    }
}

#[test]
fn registrations_block_when_the_guard_cannot_run() {
    use super::{AGY_GUARD, CODEX_GUARD};
    use std::process::Command;

    let home = tempfile::tempdir().unwrap();
    let run = |hook: &str| {
        Command::new("/bin/sh")
            .args(["-c", hook])
            .env_clear()
            .env("HOME", home.path())
            .output()
            .unwrap()
    };
    let failed = || {
        let codex = run(CODEX_GUARD);
        assert_eq!(codex.status.code(), Some(2));
        assert!(codex.stdout.is_empty());
        let agy = run(AGY_GUARD);
        assert!(agy.status.success());
        let reply: serde_json::Value = serde_json::from_slice(&agy.stdout).unwrap();
        assert_eq!(reply["decision"], "deny");
    };
    failed();
    let binary = home.path().join(".local/bin/slop");
    fs::create_dir_all(binary.parent().unwrap()).unwrap();
    fs::write(&binary, "#!/bin/sh\nprintf partial\nexit 1\n").unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    failed();
    fs::write(
        &binary,
        r#"#!/bin/sh
case "$*" in
    "hook guard") exit 0 ;;
    "hook agy-guard") echo '{"decision":"allow"}' ;;
    *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    let codex = run(CODEX_GUARD);
    assert!(codex.status.success());
    assert!(codex.stdout.is_empty());
    let agy = run(AGY_GUARD);
    assert!(agy.status.success());
    assert_eq!(agy.stdout, b"{\"decision\":\"allow\"}\n");
}

#[test]
fn python_and_rust_share_the_signal_and_its_directory_lock() {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let id = "39d64f99-acfb-4174-8ded-638d585c0d19";
    let path = home
        .join(".local/state/slopmeister/prompt-signals")
        .join(format!("claude-{id}.json"));
    let event = |name| json!({"hook_event_name":name, "session_id":id});
    super::state::handle(&home, event("SessionStart"), &[]).unwrap();

    let script = r#"
from pathlib import Path
import sys, select
sys.path.insert(0, ".")
from slopmeister.session import prompt_signal as signals
path, session = Path(sys.argv[1]), sys.argv[2]
assert signals.read_signal(path)["state"] == "clear"
with signals.transition(path):
    signals.publish(path, session, "waiting", signals.now())
    print("locked", flush=True)
    assert select.select([sys.stdin], [], [], 5)[0]
    assert sys.stdin.read() == ""
"#;
    let mut python = Command::new("python3")
        .args(["-I", "-S", "-B", "-c", script])
        .arg(&path)
        .arg(id)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", &home)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = [0; 7];
    python
        .stdout
        .take()
        .unwrap()
        .read_exact(&mut ready)
        .unwrap();
    assert_eq!(&ready, b"locked\n");
    let read = || slop_core::state::load::<serde_json::Value>(&path).unwrap();
    let waiting = read();
    assert_eq!(waiting["state"], "waiting");

    super::state::handle(&home, event("Stop"), &[]);
    assert_eq!(read(), waiting);
    // wait closes the child's stdin, releasing the Python transition lock.
    assert!(python.wait().unwrap().success());
    super::state::handle(&home, event("Stop"), &[]).unwrap();
    assert_eq!(read()["state"], "clear");
}

#[test]
fn a_large_request_keeps_the_native_response_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = serde_json::to_vec(&json!({
        "tool_name": "apply_patch", "cwd": dir.path(),
        "tool_input": {"command":"*** Update File: .codex/memories/note", "content":"private example".repeat(65_000)}
    })).unwrap();
    assert!(bytes.len() < 1_048_576);
    bytes.resize(1_048_576, b' ');
    let event = super::read_event(bytes.as_slice());
    assert_eq!(event["tool_name"], "apply_patch");
    let (status, reply) = guard(false, &event, dir.path(), None, &[]);
    assert_eq!(status, 0);
    let response = reply.unwrap();
    assert_eq!(response["hookSpecificOutput"]["permissionDecision"], "deny");
    assert!(response.to_string().len() < 512);
    assert!(!response.to_string().contains("private example"));

    // Extra whitespace is valid JSON. The byte limit alone must refuse it.
    bytes.push(b' ');
    assert!(super::read_event(bytes.as_slice()).is_null());
}

#[test]
fn patch_guard_shares_one_link_limit_across_nested_paths() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let mut target = String::from(".");
    for i in 0..10 {
        let name = format!("level{i}");
        symlink(&target, home.join(&name)).unwrap();
        target = name;
    }
    let event = |depth| {
        json!({"cwd":home, "tool_name":"apply_patch",
        "tool_input":{"command":format!("*** Add File: {}file", "level9/".repeat(depth))}})
    };
    assert_eq!(guard(false, &event(4), &home, None, &[]), (0, None));
    assert_eq!(guard(false, &event(5), &home, None, &[]), (2, None));
}

#[test]
fn host_global_defaults_writes_are_refused_while_simctl_and_reads_stay_allowed() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let file = home.join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, include_bytes!("../../../../dist/agy/settings.json")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();

    for cmd in [
        "defaults write -g AppleLanguages -array de",
        "defaults write -globalDomain AppleLanguages -array de",
        "defaults write NSGlobalDomain AppleLanguages -array de",
        r#"defaults write "/Users/dev/Library/Developer/CoreSimulator/Devices/1234/data/Library/Preferences/.GlobalPreferences" AppleLanguages -array de"#,
        "defaults write /path/to/.GlobalPreferences.plist AppleLanguages -array de",
        r#"defaults write "/Users/My Name/.GlobalPreferences" AppleLanguages -array de"#,
        "defaults delete -g AppleLanguages",
        "defaults delete -globalDomain AppleLanguages",
        "defaults delete NSGlobalDomain AppleLanguages",
        "defaults delete /path/to/.GlobalPreferences AppleLanguages",
        "defaults delete /path/to/.GlobalPreferences.plist AppleLanguages",
        "defaults -currentHost write -g AppleLanguages -array de",
        "defaults -host local write NSGlobalDomain AppleLanguages -array de",
        "/usr/bin/defaults write -g AppleLanguages -array de",
        "sh -c 'defaults write -g AppleLanguages -array de'",
    ] {
        let codex_ev = json!({"tool_name": "Bash", "cwd": home, "tool_input": {"command": cmd}});
        let (status, reply) = guard(false, &codex_ev, home, None, &[]);
        assert_eq!(status, 0, "codex status: {cmd}");
        let output = reply.unwrap_or_else(|| panic!("codex allowed: {cmd}"));
        assert_eq!(
            output["hookSpecificOutput"]["permissionDecision"], "deny",
            "codex decision: {cmd}"
        );
        assert!(
            output["hookSpecificOutput"]["permissionDecisionReason"]
                .as_str()
                .unwrap()
                .contains("xcrun simctl spawn <udid> defaults write -g"),
            "codex reason: {cmd}"
        );

        let agy_ev = json!({"toolCall": {"args": {"CommandLine": cmd}}, "cwd": home});
        let (status, reply) = guard(true, &agy_ev, home, None, &[]);
        assert_eq!(status, 0, "agy status: {cmd}");
        let output = reply.unwrap();
        assert_eq!(output["decision"], "deny", "agy decision: {cmd}");
        assert!(
            output["reason"]
                .as_str()
                .unwrap()
                .contains("xcrun simctl spawn <udid> defaults write -g"),
            "agy reason: {cmd}"
        );
    }

    for cmd in [
        "xcrun simctl spawn 1234-ABCD defaults write -g AppleLanguages -array de",
        "xcrun simctl spawn booted defaults delete -g AppleLanguages",
        "defaults read -g AppleLanguages",
        "defaults read /path/to/.GlobalPreferences AppleLanguages",
        "defaults write com.example.app Locale de",
        "defaults write com.example.app Flag -g",
    ] {
        let codex_ev = json!({"tool_name": "Bash", "cwd": home, "tool_input": {"command": cmd}});
        assert_eq!(
            guard(false, &codex_ev, home, None, &[]),
            (0, None),
            "codex: {cmd}"
        );
        let agy_ev = json!({"toolCall": {"args": {"CommandLine": cmd}}, "cwd": home});
        let (status, reply) = guard(true, &agy_ev, home, None, &[]);
        assert_eq!(status, 0, "agy status: {cmd}");
        assert_eq!(reply.unwrap()["decision"], "allow", "agy: {cmd}");
    }
}
