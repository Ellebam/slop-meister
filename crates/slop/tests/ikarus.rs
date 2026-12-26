use serde_json::{Value, json};
use slop_testkit::api::Sandbox;
use std::{
    fs, io::Write, os::unix::fs::MetadataExt, path::Path, process::Stdio, thread, time::Duration,
};
const SLOP: &str = env!("CARGO_BIN_EXE_slop");
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

#[test]
fn publish_projected_snapshot() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let dir = sandbox.home().join("state");
    let receive = |name| {
        sandbox
            .command(SLOP)
            .arg("receive")
            .arg(&dir)
            .arg(name)
            .env("SSH_ORIGINAL_COMMAND", "snapshot")
            .stdin(Stdio::from(
                fs::File::open(Path::new(ROOT).join("fixtures/ikarus/pine.json")).unwrap(),
            ))
            .output()
            .unwrap()
    };
    let out = receive("pine");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Snapshot accepted unreleased\n",
        "{out:?}"
    );
    let file = dir.join("pine.json");
    let info = file.metadata().unwrap();
    assert_eq!(info.mode() & 0o777, 0o640);
    assert_eq!(info.gid(), dir.metadata().unwrap().gid());
    let saved = fs::read_to_string(&file).unwrap();
    assert!(saved.contains("garden") && !saved.contains("omit-me"));
    assert!(saved.contains(r#""state":"waiting""#));
    assert_eq!(receive("other").stderr, b"Snapshot refused\n");
    assert!(!dir.join("other.json").exists());
    assert_eq!(fs::read_to_string(file).unwrap(), saved);
}

#[test]
fn node_sender_stream() {
    run_node("fixtures/ikarus/sender.mjs");
}

#[test]
fn receiver_reveal() {
    run_node("fixtures/ikarus/reveal.mjs");
}

fn run_node(script: &str) {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = sandbox.home().canonicalize().unwrap();
    let status = std::process::Command::new("node")
        .current_dir(ROOT)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", &home)
        .env("IKARUS_TEST_BINARY", SLOP)
        .arg(script)
        .arg(SLOP)
        .arg(home.join("state"))
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn recorded_collection() {
    run_node("fixtures/ikarus/collect.mjs");
}

#[test]
fn platform_from_metrics_and_github() {
    run_node("fixtures/ikarus/platform.mjs");
}

#[test]
fn the_ci_computer_is_there_without_agents_and_metrics() {
    run_node("fixtures/ikarus/runner.mjs");
}

#[test]
fn viewer_and_receiver_reveal() {
    run_node("fixtures/ikarus/show.mjs");
}

#[test]
fn many_connections_at_once_all_get_an_answer() {
    run_node("fixtures/ikarus/connections.mjs");
}

#[test]
fn two_planets_with_one_display_name_stop_the_viewer_with_the_reason() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let out = sandbox
        .command(SLOP)
        .args(["serve", "ikarus", "--port", "0"])
        .env("IKARUS_HOST", "pine")
        .env("IKARUS_STATE_DIR", sandbox.home())
        .env("IKARUS_PLANETS", r#"{"garden":"Ikarus","shed":"Ikarus"}"#)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(error.starts_with("Invalid IKARUS_PLANETS: the planets \"garden\" and \"shed\" have the same display name \"Ikarus\"."), "{error}");
}

#[test]
fn refuse_unselected_or_malformed_input_without_replacing_state() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let dir = sandbox.home().join("state");
    fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("pine.json");
    fs::write(&dest, "previous").unwrap();
    let valid = fs::read(Path::new(ROOT).join("fixtures/ikarus/pine.json")).unwrap();
    let reject = |command: &str, senders: &str, bytes: &[u8]| {
        let input = sandbox.home().join("input");
        fs::write(&input, bytes).unwrap();
        let out = sandbox
            .command(SLOP)
            .arg("receive")
            .arg(&dir)
            .arg("pine")
            .env("IKARUS_SENDERS", senders)
            .env("SSH_ORIGINAL_COMMAND", command)
            .stdin(Stdio::from(fs::File::open(input).unwrap()))
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(out.stderr, b"Snapshot refused\n");
        assert!(out.stdout.is_empty());
        assert_eq!(fs::read(&dest).unwrap(), b"previous");
    };
    reject("snapshot", "removed", &valid);
    reject("snapshot pine", "pine", &valid);
    reject("snapshot-stream", "pine", valid.trim_ascii_end());
    reject("snapshot-stream", "pine", &vec![b'x'; 512 * 1024 + 1]);
    reject("snapshot-stream", "pine", b"ShowResult bad invalid\n");
    let other = dir.join("previous");
    fs::rename(&dest, &other).unwrap();
    std::os::unix::fs::symlink(&other, &dest).unwrap();
    reject("snapshot", "pine", &valid);
    assert!(dest.is_symlink());
}

fn history(home: &Path, id: u32, rows: &[Value]) {
    let dir = home.join(".claude/projects/demo");
    fs::create_dir_all(&dir).unwrap();
    let mut file =
        fs::File::create(dir.join(format!("0596001f-db98-4c8f-952e-{id:012}.jsonl"))).unwrap();
    for (i, row) in rows.iter().enumerate() {
        let mut row = row.clone();
        row["timestamp"] = format!("2025-01-01T00:00:{i:02}Z").into();
        writeln!(file, "{row}").unwrap();
    }
}

fn finished(sandbox: &Sandbox) -> (bool, String, usize) {
    let out = sandbox
        .command(SLOP)
        .args(["spine-timing", "--since", "2025-01-01T00:00:00Z"])
        .output()
        .unwrap();
    let count = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["entered"]["finalize"].is_u64())
        .count();
    let error = String::from_utf8(out.stderr).unwrap();
    (out.status.success(), error, count)
}

#[test]
fn every_harvest_counts_and_a_stop_does_not() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    let logs = home.join(".local/state/slop/retirement");
    fs::create_dir_all(&logs).unwrap();
    let user = |text: &str| json!({"type":"user","message":{"content":text}});
    let call = |name: &str, input: Value| json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":name,"input":input}]}});
    let typed =
        user("<command-message>harvest</command-message>\n<command-name>/harvest</command-name>");
    let mail = user("You have 1 orchestration message.");
    let skill = call("Skill", json!({"skill":"harvest"}));
    let dock = user("<command-message>dock</command-message>\n<command-name>/dock</command-name>");
    let asked = user("$dock");
    let docking = call("Skill", json!({"skill":"dock"}));
    let removed = "workspace removed, branches kept:";
    let stopped = "session stopped, workspace kept:";
    for (id, start, last) in [
        (1, Some(typed), Some(removed)),
        (2, Some(mail), Some(removed)),
        (3, Some(skill), Some(removed)),
        (4, None, Some(stopped)),
        (5, None, None),
        (6, Some(dock), Some(removed)),
        (7, Some(asked), Some(removed)),
        (8, Some(docking), Some(removed)),
    ] {
        let ws = home.join(format!("demo/.worktrees/task-{id}"));
        let mut rows = vec![json!({"type":"user","cwd":ws,"message":{"content":"Mode: spine"}})];
        rows.push(call("Bash", json!({"command":"slop deliver"})));
        rows.extend(start);
        if let Some(last) = last {
            let flag = if last == stopped { " --stop-only" } else { "" };
            rows.push(call(
                "Bash",
                json!({"command":format!("cd /demo && slop workspace remove --self{flag} -- {} <<'END'\nreport\nEND", ws.display())}),
            ));
            fs::write(
                logs.join(format!(".tmp{id}.log")),
                format!("**Result** done\n\n{last} {}\n", ws.display()),
            )
            .unwrap();
        }
        history(home, id, &rows);
    }
    assert_eq!(finished(&sandbox), (true, String::new(), 6));
}

#[test]
fn history_is_complete_or_an_error() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    let logs = home.join(".local/state/slop/retirement");
    fs::create_dir_all(&logs).unwrap();
    let filler = json!({"type":"user","isMeta":true,"message":{"content":"x".repeat(7 << 20)}});
    for id in 1..=3 {
        let ws = home.join(format!("demo/.worktrees/task-{id}"));
        let mut rows = vec![json!({"type":"user","cwd":ws,"message":{"content":"Mode: spine"}})];
        rows.extend(std::iter::repeat_n(filler.clone(), 7));
        history(home, id, &rows);
        let line = format!("workspace removed, branches kept: {}\n", ws.display());
        fs::write(logs.join(format!("{id}.log")), line).unwrap();
    }
    let error = "Session history incomplete";
    let (ok, stderr, count) = finished(&sandbox);
    // A slow machine may reach the time limit. It must say so.
    assert!(
        ok && count == 3 || !ok && stderr.contains(error),
        "{ok} {count} {stderr}"
    );
    // A session that is no worker launch costs nothing, even when it cannot be read to its end.
    for id in 1..=3 {
        history(home, id, &[]);
    }
    history(
        home,
        4,
        &[
            json!({"type":"user","cwd":home,"message":{"content":"hello"}}),
            json!({"type":7}),
        ],
    );
    assert_eq!(finished(&sandbox), (true, String::new(), 0));
    history(
        home,
        5,
        &[
            json!({"type":"user","cwd":home.join("demo"),"message":{"content":"Mode: spine"}}),
            json!({"type":7}),
        ],
    );
    let (ok, stderr, _) = finished(&sandbox);
    assert!(!ok && stderr.contains(error), "{ok} {stderr}");
}

#[test]
fn more_than_two_hundred_tasks_are_all_listed() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    let logs = home.join(".local/state/slop/retirement");
    fs::create_dir_all(&logs).unwrap();
    for id in 1..=201 {
        let ws = home.join(format!("demo/.worktrees/task-{id}"));
        let row = json!({"type":"user","cwd":ws,"message":{"content":"Mode: spine"}});
        history(home, id, &[row]);
        let line = format!("workspace removed, branches kept: {}\n", ws.display());
        fs::write(logs.join(format!("{id}.log")), line).unwrap();
    }
    assert_eq!(finished(&sandbox), (true, String::new(), 201));
}

/// A busy machine can hold the command back. The test stops it for longer than the four seconds of the live call.
#[test]
fn history_has_more_time_than_the_live_call() {
    let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
    let home = &sandbox.home().canonicalize().unwrap();
    let ws = home.join("demo/.worktrees/task-1");
    let mut rows = vec![json!({"type":"user","cwd":ws,"message":{"content":"Mode: spine"}})];
    let filler = json!({"type":"user","isMeta":true,"message":{"content":"x".repeat(7 << 20)}});
    rows.extend(std::iter::repeat_n(filler, 7));
    history(home, 1, &rows);
    let child = sandbox
        .command(SLOP)
        .args(["spine-timing", "--since", "2025-01-01T00:00:00Z"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let signal = |name: &str| {
        let id = child.id().to_string();
        let status = std::process::Command::new("kill")
            .args([name, &id])
            .status();
        assert!(status.unwrap().success());
    };
    thread::sleep(Duration::from_millis(30));
    signal("-STOP");
    thread::sleep(Duration::from_millis(4500));
    signal("-CONT");
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap().lines().count(), 1);
}
