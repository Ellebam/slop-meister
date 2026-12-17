use super::*;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;

const RUN: &str = "run_abcdef";

fn capped() -> World {
    let w = World::new("");
    let records = w.home.join(".slopmeister/checkout/tmp/plot-session");
    fs::create_dir_all(&records).unwrap();
    let route = records.join("demo.run");
    fs::write(&route, RUN).unwrap();
    fs::set_permissions(route, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(w.slop(PLAN)["round"], 1);
    assert_eq!(w.slop(PLAN)["round"], 1);
    w.slop(REPLACE);
    assert_eq!(w.slop(PLAN)["round"], 2);
    w.fails(REPLACE, "round limit");
    w
}

fn pickup(w: &World, run: &str, choice: usize, operations: &[&str]) -> Output {
    // Keep the socket below the platform path limit even in a deeply nested checkout.
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let dir = root.path().join("slopmeister/board");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let listener = UnixListener::bind(dir.join("agent.sock")).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            for op in operations {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let req: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(req["run"], run);
                assert_eq!(req["op"], *op);
                let options = ["One more review round", "Abandon this attempt and restart the task"];
                let reply = json!({"number":37,"state":"answered","title":"Review","options":options,
                    "answer":{"choice":choice,"option":options[choice-1],"note":"","source":"local"}});
                if *op == "remove" {
                    writeln!(stream, "{}", json!({"removed":38})).unwrap();
                } else {
                    writeln!(stream, "{reply}").unwrap();
                }
            }
        });
        let mut cmd = w.cmd(binary());
        if !operations.contains(&"remove") {
            cmd.args(["--json", "board", "pickup", "--once"]);
        } else {
            cmd.args(["--json", "board", "pickup"]);
        }
        let output = cmd
            .env("XDG_STATE_HOME", root.path())
            .args(["--run", run, "--board", "local", "--number", "37"])
            .output()
            .unwrap();
        // Wake a waiting server if the command made fewer requests than expected.
        let _ = std::os::unix::net::UnixStream::connect(dir.join("agent.sock"));
        output
    })
}

#[test]
fn review_replay_and_pickup_are_scoped() {
    let w = capped();
    let mut args = REPLACE.to_vec();
    args.extend(["--board-answer", "37"]);
    w.fails(&args, "pickup-37");
    let path = w.dir.join("pickup-37.json");
    ok(pickup(&w, RUN, 1, &["read", "take"]));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let receipt: Value = state::load(&path).unwrap();
    assert_eq!(receipt["run"], RUN);
    assert_eq!(receipt["round"], 3);
    assert_eq!(receipt["mode"], "plan");
    for (field, value) in [
        ("run", json!("run_123456")),
        ("number", json!(38)),
        ("environment", json!("other")),
        ("task", json!("other")),
        ("round", json!(4)),
        ("mode", json!("diff")),
        ("owner", json!("another session")),
        ("at", json!(1)),
        ("at", json!(i64::MAX)),
    ] {
        let mut bad = receipt.clone();
        bad[field] = value;
        state::save(&path, &bad).unwrap();
        w.fails(&args, "foreign board");
    }
    fs::write(&path, "{").unwrap();
    w.fails(&args, "invalid pickup-37");
    state::save(&path, &receipt).unwrap();
    assert_eq!(w.slop(&args)["next_round"], 3);
    w.fails(&args, "already used");
    assert_eq!(w.slop(PLAN)["round"], 3);
    w.fails(&args, "already used");
    assert_eq!(w.slop(&["spine", "timing", "--live"])[2]["round"], 3);
}

#[test]
fn refusal_does_not_authorize_or_take_an_unusable_answer() {
    let w = capped();
    let refused = |run, why: &str| {
        let out = pickup(&w, run, 1, &["read"]);
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(reply["error"].as_str().unwrap().contains(why), "{reply}");
    };
    ok(pickup(&w, RUN, 2, &["read", "take"]));
    let unconfirmed = pickup(&w, RUN, 1, &["read", "remove"]);
    assert_eq!(unconfirmed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&unconfirmed.stderr).contains("removal was not confirmed"));
    refused("run_123456", "foreign");
    let guard = slop_core::api::lock::Lock::acquire(&w.dir.join("spine.guard")).unwrap();
    refused(RUN, "busy");
    drop(guard);
    w.slop(&["candidate", "freeze"]);
    w.slop(DIFF);
    w.slop(&["review", "replace", "--mode", "diff"]);
    w.slop(DIFF);
    refused(RUN, "ambiguous");
    assert!(!w.dir.join("pickup-37.json").exists());
}
