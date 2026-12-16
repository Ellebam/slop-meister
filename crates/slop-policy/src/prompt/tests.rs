use std::process::Command as Process;
fn legacy(home: &Path, workspace: &Path, id: &str, route: &str, terminal: &str, orca: &Path) {
    Request {
        home,
        workspace,
        route,
        terminal,
        orca,
    }
    .handle(&json!({"session_id":id}), WAIT);
}
use super::*;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
fn legacy_launch_sends_only_a_notice_to_the_selected_manager() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let ws = home.join("test-worker");
    fs::create_dir(&ws).unwrap();
    let session = "6f1c2c0e-8a43-4d37-9a51-3c0e1d2b7a10";
    let launch = home.join(".local/state/slopmeister/launch");
    let saved = launch.join(format!("{}.json", workspace_id(&ws)));
    let script = r#"
import sys
from pathlib import Path
sys.path.insert(0, ".")
from slopmeister.session import launch_identity
workspace = Path(sys.argv[1])
launch_identity.write(workspace, (workspace.name, "claude", sys.argv[2]))
"#;
    let status = Process::new("python3")
        .args(["-I", "-S", "-B", "-c", script])
        .arg(&ws)
        .arg(session)
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap())
        .env("HOME", &home)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .status()
        .unwrap();
    assert!(status.success());
    assert!(saved.exists());
    let stub = home.join("orca");
    fs::write(
        &stub,
        r#"#!/bin/sh
set -eu
test -z "${ORCA_ENVIRONMENT-}${ORCA_PAIRING_CODE-}"
printf '%s\n' "$@" > "$0.sent"
cat >> "$0.sent"
"#,
    )
    .unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
    let sent = home.join("orca.sent");
    let event =
        json!({"session_id":session,"tool_name":"Bash","tool_input":{"command":"private example"}});
    for (route, id) in [
        ("bot:Example", "different"),
        ("bad route", session),
        ("local:bot:Example", session),
        ("bot:bot:Example", session),
        ("bot:Example", "6f1c2c0e-8a43-4d37-9a51-3c0e1d2b7a11"),
    ] {
        legacy(&home, &ws, id, route, "term_worker", &stub);
        assert!(!sent.exists(), "{route}");
    }
    for route in ["bot:Example", "mac:bot:Example"] {
        legacy(
            &home,
            &ws,
            event["session_id"].as_str().unwrap(),
            route,
            "term_worker",
            &stub,
        );
        let body = fs::read_to_string(&sent).unwrap();
        assert_eq!(body.contains("--on\nmac\n"), route.starts_with("mac:"));
        assert!(body.contains("--to\nbot:Example\n"));
        assert!(body.ends_with("A native permission prompt waits in test-worker. Open that worker's native dialog to inspect the action."));
        assert!(!body.contains("private example"));
        assert!(!home.join(".local/state/slopmeister/prompts").exists());
    }

    fs::remove_file(&sent).unwrap();
    let other = home.join("other");
    fs::rename(&saved, &other).unwrap();
    std::os::unix::fs::symlink(&other, &saved).unwrap();
    legacy(&home, &ws, session, "bot:Example", "term_worker", &stub);
    assert!(!sent.exists());
}

#[test]
fn no_launch_means_no_prompt_to_show_or_answer() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let mut args = vec![home.display().to_string(), "0123456789abcdef".into()];
    assert_eq!(run(home, "show", &args), (1, None));
    args.extend(["0".repeat(32), "allow".into()]);
    assert_eq!(run(home, "answer", &args), (1, None));
}

const SESSION: &str = "6f1c2c0e-8a43-4d37-9a51-3c0e1d2b7a10";

fn fixture(home: &Path, route: &str, stub: &str) -> (PathBuf, PathBuf, Value) {
    let ws = home.join("test-worker");
    fs::create_dir(&ws).unwrap();
    let dir = home.join(".local/state/slop/launch");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let saved = dir.join(format!("{}.json", workspace_id(&ws)));
    let launch = json!({"version":1,"workspace":ws,"task":"test-worker","session_id":SESSION,
        "state":"confirmed","tool":"claude","manager_run":route,"terminal":"term_worker"});
    slop_core::state::save(&saved, &launch).unwrap();
    let orca = home.join("orca");
    fs::write(&orca, format!("#!/bin/sh\nset -eu\n{stub}")).unwrap();
    fs::set_permissions(&orca, fs::Permissions::from_mode(0o700)).unwrap();
    (
        ws,
        orca,
        json!({"tool_name":"Bash","tool_input":{"command":"echo example"},"session_id":SESSION}),
    )
}

const LOCAL: &str = r#"
test "$*" = "orchestration send --from term_worker --to bot:Example --type status --subject Permission prompt waiting --body-file - --json"
cat > "$0.part"
mv "$0.part" "$0.sent"
printf '%s\n' '{"ok":true,"result":{"messageId":"sent"}}'
"#;

#[test]
fn live_local_action_can_be_seen_and_decided_only_once() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let (ws, orca, event) = fixture(&home, "bot:Example", LOCAL);
    let req = Request {
        home: &home,
        workspace: &ws,
        route: "bot:Example",
        terminal: "term_worker",
        orca: &orca,
    };
    let sent = home.join("orca.sent");
    let dir = Launch::load(&home, &ws, true).unwrap().directory();
    let mut previous = String::new();
    for word in ["allow", "deny", "pass"] {
        std::thread::scope(|scope| {
            let hook = scope.spawn(|| req.handle(&event, Duration::from_secs(5)));
            let start = Instant::now();
            while !sent.exists() && start.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(10));
            }
            let body = fs::read_to_string(&sent).unwrap();
            fs::remove_file(&sent).unwrap();
            assert!(!body.contains("echo example"));
            let fields = Regex::new(r"Record ([a-f0-9]{16}), key ([a-f0-9]{32})\.$")
                .unwrap()
                .captures(&body)
                .unwrap();
            let key = fields[2].to_owned();
            assert_ne!(key, previous);
            let mut args = vec![ws.display().to_string(), fields[1].to_owned()];
            let path = dir.join(format!("{}.json", args[1]));
            assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
            assert!(!fs::read_to_string(&path).unwrap().contains(&key));
            let (status, shown) = run(&home, "show", &args);
            assert_eq!(status, 0);
            let shown = shown.unwrap();
            assert_eq!(shown["tool_input"], event["tool_input"]);
            assert!(shown.get("key_hash").is_none());
            args.extend(["0".repeat(32), word.into()]);
            assert_eq!(run(&home, "answer", &args), (1, None));
            args[2] = key.clone();
            assert_eq!(run(&home, "answer", &args), (0, None));
            let decision = hook.join().unwrap();
            if word == "pass" {
                assert_eq!(decision, None);
            } else {
                let out = decision.unwrap();
                assert_eq!(
                    out["hookSpecificOutput"]["hookEventName"],
                    "PermissionRequest"
                );
                assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], word);
            }
            assert_eq!(run(&home, "answer", &args), (1, None));
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
            previous = key;
        });
    }
}

#[test]
fn timeout_and_incomplete_delivery_leave_the_native_prompt_and_one_alert() {
    for delivery in ["true", "false", "partial"] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let script = format!(
            r#"cat >> "$0.sent"
echo >> "$0.sent"
echo '{{"ok":{delivery},"result":{{"messageId":"m"}}}}'"#
        );
        let (ws, orca, event) = fixture(&home, "bot:Example", &script);
        let mut req = Request {
            home: &home,
            workspace: &ws,
            route: "bot:Other",
            terminal: "term_worker",
            orca: &orca,
        };
        let sent = home.join("orca.sent");
        assert!(req.handle(&event, WAIT).is_none());
        req.route = "bot:Example";
        req.terminal = "term_other";
        assert!(req.handle(&event, WAIT).is_none());
        req.terminal = "term_worker";
        assert!(req.handle(&json!({"session_id":"other"}), WAIT).is_none());
        assert!(!sent.exists());
        let start = Instant::now();
        let wait = if delivery == "true" {
            Duration::from_millis(40)
        } else {
            Duration::from_secs(3)
        };
        assert!(req.handle(&event, wait).is_none());
        assert!(start.elapsed() < Duration::from_secs(2));
        let body = fs::read_to_string(&sent).unwrap();
        assert_eq!(body.matches("Record ").count(), 1);
        assert_eq!(body.matches("needs attention").count(), 1);
        assert_eq!(
            fs::read_dir(Launch::load(&home, &ws, true).unwrap().directory())
                .unwrap()
                .count(),
            0
        );
    }
}

#[test]
fn paired_reply_is_bound_to_the_run_and_complete_key_and_leaves_no_record() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let script = r#"case "$2" in
run-current) echo '{"ok":true,"result":{"runId":"run_test"}}';;
send)
    test "$5" = "--from"
    test "$4" = "paired"
    test "$8" = "bot:Example"
    sed -n 's/.*space and key \([0-9a-f]*\)\..*/\1/p' > "$0.key"
    echo '{"ok":true,"result":{"messageId":"m"}}';;
inbox)
    test "$4" = "run:run_test"
    k=$(cat "$0.key")
    bot="orca_session_id:12345678-4321-1234-9876-123456789abc on paired"
    echo "{\"ok\":true,\"result\":{\"messages\":[
        {\"to_handle\":\"run:run_test\",\"from_handle\":\"term_other\",\"body\":\"allow $k\"},
        {\"to_handle\":\"run:other\",\"from_handle\":\"$bot\",\"body\":\"allow $k\"},
        {\"to_handle\":\"run:run_test\",\"from_handle\":\"$bot\",\"body\":\"allow ${k}more\"},
        {\"to_handle\":\"run:run_test\",\"from_handle\":\"$bot\",\"body\":\"deny $k\"}]}}";;
esac"#;
    let route = "paired:bot:Example";
    let (ws, orca, event) = fixture(&home, route, script);
    let req = Request {
        home: &home,
        workspace: &ws,
        route,
        terminal: "term_worker",
        orca: &orca,
    };
    let decision = req.handle(&event, Duration::from_secs(2)).unwrap();
    assert_eq!(
        decision["hookSpecificOutput"]["decision"]["behavior"],
        "deny"
    );
    assert!(!home.join(".local/state/slop/prompts").exists());
}

#[test]
fn only_exact_actions_within_their_byte_limits_reach_the_manager() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let (ws, _, mut event) = fixture(&home, "bot:Example", LOCAL);
    let launch = Launch::load(&home, &ws, true).unwrap();
    for name in [
        "Bash",
        "Read",
        "Edit",
        "Write",
        "WebFetch",
        "apply_patch",
        "mcp__jira_write__run",
        "mcp__confluence_write__run",
        "write_stdin",
        "unknown",
    ] {
        event["tool_name"] = json!(name);
        let limit = if name.starts_with("mcp__") {
            WRITER
        } else {
            INPUT
        };
        for extra in [0, 1] {
            event["tool_input"] = json!({"x":"a".repeat(limit-9+extra)});
            let accepted = action(&launch.identity, &event, &home, "example").is_some();
            assert_eq!(
                accepted,
                extra == 0 && !matches!(name, "write_stdin" | "unknown"),
                "{name}"
            );
        }
    }
}

#[test]
fn startup_reaps_only_stale_records_and_refuses_a_changed_session() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let (ws, _, event) = fixture(&home, "bot:Example", LOCAL);
    let launch = Launch::load(&home, &ws, true).unwrap();
    let dir = launch.directory();
    let record = action(&launch.identity, &event, &home, "test key").unwrap();
    let first = record::Pending::create(&dir, &record).unwrap();
    let path = dir.join(format!("{}.json", first.digest));
    let stale = dir.join("0123456789abcdef.json");
    fs::copy(&path, &stale).unwrap();
    fs::write(dir.join("unrelated"), "keep").unwrap();
    let mut pending = Vec::new();
    for i in 1..20 {
        pending.push(record::Pending::create(&dir, &json!({"n":i})).unwrap());
    }
    assert!(path.exists());
    assert!(!stale.exists());
    assert!(dir.join("unrelated").exists());
    assert!(record::Pending::create(&dir, &json!({"n":20})).is_none());
    let show = || record::access(&launch, &first.digest, None);
    assert!(show().is_some());
    let copy = dir.join("copy");
    fs::rename(&path, &copy).unwrap();
    std::os::unix::fs::symlink(&copy, &path).unwrap();
    assert!(show().is_none());
    fs::rename(&copy, &path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(show().is_none());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(show().is_some());
    let mut identity: Value = slop_core::state::load(&launch.path).unwrap();
    identity["session_id"] = json!("7f1c2c0e-8a43-4d37-9a51-3c0e1d2b7a10");
    slop_core::state::save(&launch.path, &identity).unwrap();
    assert!(show().is_none());
    assert!(
        record::access(
            &Launch::load(&home, &ws, true).unwrap(),
            &first.digest,
            None
        )
        .is_none()
    );
}
