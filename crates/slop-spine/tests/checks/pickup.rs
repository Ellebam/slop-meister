use super::*;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;

const RUN: &str = "run_abcdef";

fn worker_inbox(w: &World) {
    let records = w.home.join(".slopmeister/checkout/tmp/plot-session");
    fs::create_dir_all(&records).unwrap();
    let route = records.join("demo.run");
    fs::write(&route, RUN).unwrap();
    fs::set_permissions(route, fs::Permissions::from_mode(0o600)).unwrap();
}

fn capped() -> World {
    let w = World::new("");
    worker_inbox(&w);
    assert_eq!(w.slop(PLAN)["round"], 1);
    assert_eq!(w.slop(PLAN)["round"], 1);
    w.slop(REPLACE);
    assert_eq!(w.slop(PLAN)["round"], 2);
    w.fails(REPLACE, "round limit");
    w
}

fn pickup(w: &World, run: &str, choice: usize, operations: &[&str]) -> Output {
    drive(w, run, choice, operations, "", &w.repo, 37)
}

fn drive(
    w: &World,
    run: &str,
    choice: usize,
    operations: &[&str],
    note: &str,
    cwd: &Path,
    number: u64,
) -> Output {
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
                let reply = json!({"number":number,"state":"answered","title":"Review","options":options,
                    "answer":{"choice":choice,"option":options[choice-1],"note":note,"source":"local"}});
                if *op == "remove" {
                    writeln!(stream, "{}", json!({"removed":if run.starts_with("bot:") {37} else {38}})).unwrap();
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
            .current_dir(cwd)
            .env("XDG_STATE_HOME", root.path())
            .args([
                "--run",
                run,
                "--board",
                "local",
                "--number",
                &number.to_string(),
            ])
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
    let subdir = w.repo.join("src");
    fs::create_dir(&subdir).unwrap();
    let sub = drive(&w, RUN, 1, &["read"], "", &subdir, 37);
    assert!(String::from_utf8_lossy(&sub.stdout).contains("workspace root"));
    assert!(!w.dir.join("pickup-37.json").exists());
}

#[test]
fn notes_and_manager_answers_stay_readable_without_a_grant() {
    let w = capped();
    let note = "Only recheck the retry path";
    let out = ok(drive(&w, RUN, 1, &["read", "take"], note, &w.repo, 37));
    assert!(out.contains(note));
    let out = ok(drive(
        &w,
        "bot:Lead",
        1,
        &["read", "remove"],
        "",
        &w.home,
        37,
    ));
    assert!(out.contains("One more review round"));
    assert!(!w.dir.join("pickup-37.json").exists());
}

#[test]
fn a_current_passing_plan_does_not_claim_a_diff_pickup() {
    let w = capped();
    w.slop(&["candidate", "freeze"]);
    w.slop(DIFF);
    let refused = pickup(&w, RUN, 1, &["read"]);
    assert!(String::from_utf8_lossy(&refused.stdout).contains("no capped review"));
    w.slop(&["review", "replace", "--mode", "diff"]);
    script(
        &w.home.join("bin/codex"),
        r#"echo '{"model":"gpt-6.2-sol","effort":"high","passed":false}'"#,
    );
    w.fails(DIFF, "failed diff");
    let notes = w.repo.join("demo-NOTES.md");
    let original = fs::read(&notes).unwrap();
    fs::write(&notes, "# Demo\n## Plan\nChanged\n").unwrap();
    let refused = pickup(&w, RUN, 1, &["read"]);
    assert!(String::from_utf8_lossy(&refused.stdout).contains("ambiguous"));
    fs::write(notes, original).unwrap();
    ok(pickup(&w, RUN, 1, &["read", "take"]));
    assert_eq!(
        w.slop(&[
            "review",
            "replace",
            "--mode",
            "diff",
            "--board-answer",
            "37"
        ])["next_round"],
        3
    );
}

#[test]
fn separate_board_pickups_for_fix_and_end() {
    let w = World::new("[profile.default]\nreview.max_rounds=1");
    worker_inbox(&w);
    w.slop(&["candidate", "freeze"]);
    w.slop(DIFF);
    let end = ["review", "run", "--mode", "end", "--prompt", "Check"];
    w.slop(&end);
    w.git(&["commit", "--allow-empty", "-m", "Fix CI"]);
    w.slop(&["candidate", "freeze"]);
    let mut args = vec!["review", "replace", "--mode", "diff"];
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["manager_run"] = json!("");
    state::save(&path, &launch).unwrap();
    w.fails(&args, "no manager, use --board-answer");
    args.extend(["--manager-answer", "chat"]);
    w.fails(&args, "manager");
    ok(pickup(&w, RUN, 1, &["read", "take"]));
    args[4] = "--board-answer";
    args[5] = "37";
    args[3] = "end";
    w.fails(&args, "foreign board");
    args[3] = "diff";
    assert_eq!(w.slop(&args)["next_round"], 2);
    assert_eq!(w.slop(DIFF)["round"], 2);
    args[3] = "end";
    w.fails(&args, "already used");
    w.fails(&args[..4], "round limit");
    ok(drive(&w, RUN, 1, &["read", "take"], "", &w.repo, 38));
    args[5] = "38";
    assert_eq!(w.slop(&args)["next_round"], 2);
    assert_eq!(w.slop(&end)["round"], 2);
}

#[test]
fn end_pickup_after_operator_commit() {
    for cap in [2, 1] {
        let w = World::new(&format!("[profile.default]\nreview.max_rounds={cap}"));
        worker_inbox(&w);
        let path = w.dir.join("state.json");
        let mut launch: Value = state::load(&path).unwrap();
        launch["commit"] = json!("deny");
        state::save(&path, &launch).unwrap();
        fs::write(w.repo.join("change"), "verified").unwrap();
        w.slop(&["candidate", "freeze"]);
        w.slop(DIFF);
        w.slop(&["spine", "gate"]);
        w.git(&["commit", "-am", "Commit frozen work"]);
        let head = w.git(&["rev-parse", "HEAD"]);
        w.slop(&["candidate", "verify-commit", "--commit", &head]);
        w.slop(DELIVER);
        let end = ["review", "run", "--mode", "end", "--prompt", "Check"];
        let mut args = vec!["review", "replace", "--mode", "end"];
        w.slop(&end);
        if cap == 2 {
            w.slop(&args);
            w.slop(&end);
        }
        w.fails(&args, "round limit");
        ok(pickup(&w, RUN, 1, &["read", "take"]));
        args.extend(["--board-answer", "37"]);
        assert_eq!(w.slop(&args)["next_round"], cap + 1);
        assert_eq!(w.slop(&end)["head"], head);
    }
}
