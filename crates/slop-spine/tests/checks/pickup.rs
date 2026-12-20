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
    drive(w, (run, choice), operations, "", &w.repo, 37, "plan")
}

fn grant(w: &World, mode: &str, number: u64) {
    let output = drive(
        w,
        (RUN, 1),
        &["read", "take", "take"],
        "",
        &w.repo,
        number,
        mode,
    );
    let reply: Value = serde_json::from_str(&ok(output)).unwrap();
    assert_eq!(reply["result"]["acknowledged"], true);
}

fn drive(
    w: &World,
    answer: (&str, usize),
    operations: &[&str],
    note: &str,
    cwd: &Path,
    number: u64,
    mode: &str,
) -> Output {
    let (run, choice) = answer;
    let held = w.home.join("held");
    let status = if operations == ["read"] {
        json!({"question":{"title":"Unbound","context":""}})
    } else if held.exists() {
        state::load(&held).unwrap()
    } else {
        w.slop(&["review", "replace", "--mode", mode, "--status"])
    };
    let mut question = status["question"].clone();
    if operations == ["wrong-role"] {
        question["context"] = question["context"]
            .as_str()
            .unwrap()
            .replace("as support", "as end_reviewer")
            .into();
    }
    // Keep the socket below the platform path limit even in a deeply nested checkout.
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let dir = root.path().join("slopmeister/board");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let listener = UnixListener::bind(dir.join("agent.sock")).unwrap();
    let once = !operations.contains(&"remove") && operations != ["ordinary"];
    std::thread::scope(|scope| {
        scope.spawn(move || {
            for op in operations {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                if line.is_empty() { return; }
                let req: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(req["run"], run);
                let operation = match *op {
                    "ordinary" | "wrong-role" => "read",
                    "lost-ack" => "take",
                    other => other,
                };
                assert_eq!(req["op"], operation);
                let options = ["One more review round", "Abandon this attempt and restart the task"];
                let mut reply = json!({"number":number,"state":"answered","title":question["title"],"context":question["context"],"options":options,
                    "answer":{"choice":choice,"option":options[choice-1],"note":note,"source":"local"}});
                if held.exists() { reply["answer"]["taken_at"] = status["previous"]["at"].clone(); }
                if operation == "take" && choice == 1 && note.is_empty() {
                    if let Some(read) = req["expect"].get("review") {
                        assert_eq!(read, &reply);
                    }
                    reply["answer"]["taken_at"] = status["previous"]["at"].clone();
                    if let Some(ack) = req["expect"].get("review_ack") {
                        assert_eq!(ack, &reply);
                        if *op == "lost-ack" { state::save(&held, &status).unwrap(); return; }
                    }
                }
                if *op == "remove" {
                    writeln!(stream, "{}", json!({"removed":if run.starts_with("bot:") {37} else {38}})).unwrap();
                } else {
                    writeln!(stream, "{reply}").unwrap();
                }
            }
        });
        let mut cmd = w.cmd(binary());
        if once {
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
    let file = w.dir.join("reviews.json");
    let before = fs::read(&file).unwrap();
    let status = w.slop(&["review", "replace", "--mode", "plan", "--status"]);
    assert_eq!(status["next_round"], 3);
    assert_eq!(status["role"], "support");
    assert_eq!(status["current"], true);
    assert!(
        status["question"]["context"]
            .as_str()
            .unwrap()
            .contains(status["subject"].as_str().unwrap())
    );
    assert_eq!(fs::read(file).unwrap(), before);
    let mut args = REPLACE.to_vec();
    args.extend(["--board-answer", "37"]);
    w.fails(&args, "pickup-37");
    let path = w.dir.join("pickup-37.json");
    fs::create_dir(&path).unwrap();
    let failed = pickup(&w, RUN, 1, &["read", "take"]);
    assert!(String::from_utf8_lossy(&failed.stdout).contains("cannot save"));
    fs::remove_dir(&path).unwrap();
    let saved = ok(pickup(&w, RUN, 1, &["read", "take", "lost-ack"]));
    let lost: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(lost["result"]["acknowledged"], false);
    let original = fs::read(&path).unwrap();
    ok(pickup(&w, RUN, 1, &["read", "take", "lost-ack"]));
    assert_eq!(fs::read(&path).unwrap(), original);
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
        ("subject", json!("different")),
        ("target", json!("another")),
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
    grant(&w, "plan", 37);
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
    let unconfirmed = pickup(&w, RUN, 1, &["ordinary"]);
    assert_eq!(unconfirmed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&unconfirmed.stdout).contains("--once"));
    refused("run_123456", "foreign");
    refused(RUN, "target differs");
    let wrong = pickup(&w, RUN, 1, &["wrong-role"]);
    assert!(String::from_utf8_lossy(&wrong.stdout).contains("target differs"));
    let guard = slop_core::api::lock::Lock::acquire(&w.dir.join("spine.guard")).unwrap();
    refused(RUN, "busy");
    drop(guard);
    let subdir = w.repo.join("src");
    fs::create_dir(&subdir).unwrap();
    let sub = drive(&w, (RUN, 1), &["read"], "", &subdir, 37, "plan");
    assert!(String::from_utf8_lossy(&sub.stdout).contains("workspace root"));
    assert!(!w.dir.join("pickup-37.json").exists());
}

#[test]
fn notes_and_manager_answers_stay_readable_without_a_grant() {
    let w = capped();
    let note = "Only recheck the retry path";
    let out = ok(drive(
        &w,
        (RUN, 1),
        &["read", "take"],
        note,
        &w.repo,
        37,
        "plan",
    ));
    assert!(out.contains(note));
    let out = ok(drive(
        &w,
        ("bot:Lead", 1),
        &["read", "remove"],
        "",
        &w.home,
        37,
        "plan",
    ));
    assert!(out.contains("One more review round"));
    assert!(!w.dir.join("pickup-37.json").exists());
}

#[test]
fn capped_diff_and_changed_plan_get_distinct_rounds() {
    let w = capped();
    w.slop(&["candidate", "freeze"]);
    w.slop(DIFF);
    assert!(w.slop(&["review", "replace", "--mode", "diff", "--status"])["question"].is_null());
    w.slop(&["review", "replace", "--mode", "diff"]);
    script(
        &w.home.join("bin/codex"),
        &format!(
            r#"{CODEX}
echo '{{"passed":false}}'"#
        ),
    );
    w.fails(DIFF, "failed diff");
    let notes = w.repo.join("demo-NOTES.md");

    fs::write(&notes, "# Demo\n## Plan\nChanged\n").unwrap();
    grant(&w, "diff", 37);
    grant(&w, "plan", 38);
    let mut replace = [
        "review",
        "replace",
        "--mode",
        "diff",
        "--board-answer",
        "38",
    ];
    w.fails(&replace, "foreign board");
    replace[3] = "plan";
    assert_eq!(w.slop(&replace)["next_round"], 3);
    replace[3] = "diff";
    replace[5] = "37";
    assert_eq!(w.slop(&replace)["next_round"], 3);
    fs::write(&notes, "# Demo\n## Plan\nChanged again\n").unwrap();
    w.fails(PLAN, "not authorized");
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
    launch["manager_run"] = json!("bot:Lead");
    state::save(&path, &launch).unwrap();
    let manager =
        |mode: &str| w.slop(&["review", "replace", "--mode", mode, "--status"])["manager"].clone();
    assert_eq!(manager("diff")["route"], "bot:Lead");
    assert!(
        manager("diff")["reply"]
            .as_str()
            .unwrap()
            .starts_with("Approve diff round 2 ")
    );
    launch["manager_run"] = json!("");
    state::save(&path, &launch).unwrap();
    w.fails(&args, "no manager, use --board-answer");
    args.extend(["--manager-answer", "chat"]);
    w.fails(&args, "manager");
    grant(&w, "diff", 37);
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
    grant(&w, "end", 38);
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
        grant(&w, "end", 37);
        args.extend(["--board-answer", "37"]);
        assert_eq!(w.slop(&args)["next_round"], cap + 1);
        assert_eq!(w.slop(&end)["head"], head);
    }
}

#[test]
fn neon_approval_cannot_replace_the_pinned_reviewer() {
    let w = World::new("[profile.default]\nreview.max_rounds=1");
    worker_inbox(&w);
    w.slop(&["candidate", "freeze"]);
    w.slop(DIFF);
    let end = ["review", "run", "--mode", "end", "--prompt", "Check"];
    let pair = ["--direction", "codex-to-agy"];
    w.slop(&end);
    w.slop(&[&end[..], &pair].concat());
    let replace = ["review", "replace", "--mode", "end"];
    let status = w.slop(&[&replace[..], &pair, &["--status"]].concat());
    state::save(&w.home.join("held"), &status).unwrap();
    grant(&w, "end", 42);
    let approval = ["--board-answer", "42"];
    w.fails(&[&replace[..], &approval].concat(), "foreign board");
    assert_eq!(
        w.slop(&[&replace[..], &pair, &approval].concat())["next_round"],
        2
    );
    assert_eq!(w.slop(&[&end[..], &pair].concat())["round"], 2);
    assert_eq!(w.slop(&end)["round"], 1);
}

#[test]
fn diff_waiver_excludes_mixed_failures_at_the_cap() {
    for (field, problem) in [
        (
            "findings",
            json!([{"severity":"low","title":"Incorrect result"}]),
        ),
        ("security_lens", json!("findings")),
        ("acceptance", json!("unverified")),
        ("status", json!("fail")),
        ("result", json!("fail")),
        ("blocker", json!("setup")),
    ] {
        let w = World::new("");
        worker_inbox(&w);
        let args = reviews::scratch_diff(&w, "Read change.");
        let mut report = clean_diff();
        report["passed"] = false.into();
        report["guide_findings"] =
            json!([{"file":args.last(),"kind":"procedure","scenario":"read","problem":"Order"}]);
        match field {
            "status" | "result" | "blocker" => report["scenarios"][0][field] = problem,
            _ => report[field] = problem,
        }
        reviews::emit(&w, &report);
        let status = ["review", "replace", "--mode", "diff", "--status"];
        w.fails(&args, "failed diff");
        w.slop(&status[..4]);
        w.fails(&args, "failed diff");
        let result = w.slop(&status);
        assert!(result["question"].is_object());
        assert!(result["waiver"].is_null());
        w.fails(DELIVER, "failed diff");
        w.absent();
    }
}

#[test]
fn diff_waiver_requires_verified_answer_for_this_delivery() {
    let w = World::new("");
    worker_inbox(&w);
    let other = World::new("");
    worker_inbox(&other);
    other.git(&["commit", "--allow-empty", "-m", "Second member"]);
    let rows = json!([{"worktree":w.repo},{"worktree":other.repo}]);
    for member in [&w, &other] {
        let path = member.dir.join("state.json");
        let mut launch: Value = state::load(&path).unwrap();
        if member.repo == w.repo {
            launch["repositories"] = rows.clone();
        } else {
            launch["session"] = json!(w.repo);
        }
        state::save(&path, &launch).unwrap();
        state::save(
            &member.home.join("inventory"),
            &json!({"v":1,"ok":true,"exit_code":0,"result":{"repositories":rows}}),
        )
        .unwrap();
    }
    other.slop(&["candidate", "freeze"]);
    other.slop(&["spine", "gate"]);
    let args = reviews::scratch_diff(&w, "Read the file.");
    let mut report = clean_diff();
    report["passed"] = false.into();
    report["guide_findings"] = json!([{"file":args.last(),"kind":"procedure","scenario":"read","problem":"Prefer another order"}]);
    reviews::emit(&w, &report);
    let status = ["review", "replace", "--mode", "diff", "--status"];
    let check = ["deliver", "--check", "--diff-waiver", "43"];
    w.fails(&args, "failed diff");
    assert!(w.slop(&status)["waiver"].is_null());
    // Exercise remote pickup, including the read/take/ack protocol, with a private test peer.
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let home = root.path().canonicalize().unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    let pin = home.join(w.pinned.strip_prefix(&w.home).unwrap());
    fs::create_dir_all(pin.parent().unwrap()).unwrap();
    fs::copy(&w.pinned, pin).unwrap();
    fs::copy(w.home.join("inventory"), home.join("inventory")).unwrap();
    let config = home.join(".config/slop");
    fs::create_dir_all(&config).unwrap();
    state::save(
        &config.join("hosts.json"),
        &json!({"board":{"hosts":{"peer":{}}}}),
    )
    .unwrap();
    let host = config.join("host");
    fs::write(&host, "test").unwrap();
    fs::set_permissions(host, fs::Permissions::from_mode(0o600)).unwrap();
    let ssh = home.join(".ssh");
    fs::create_dir(&ssh).unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
    let route = ssh.join("slopmeister-remote.conf");
    fs::write(&route, "Host peer\n").unwrap();
    fs::set_permissions(route, fs::Permissions::from_mode(0o600)).unwrap();
    script(
        &w.home.join("bin/ssh"),
        r#"
read -r request
id=$(printf '%s' "$request" | sed -n 's/.*"request_id":"\([0-9a-f]*\)".*/\1/p')
case "$request" in
  *review_ack*) test ! -f "$HOME/lost" || exit 1; reply=taken ;;
  *'"op":"take"'*) reply=taken ;;
  *) reply=read ;;
esac
printf '{"v":1,"request_id":"%s","ok":true,"exit_code":0,"result":%s}\n' "$id" "$(cat "$HOME/$reply")"
"#,
    );
    let pickup = |question: &Value| {
        state::save(&home.join("read"), question).unwrap();
        let mut taken = question.clone();
        taken["answer"]["taken_at"] = w.slop(&status)["previous"]["at"].clone();
        state::save(&home.join("taken"), &taken).unwrap();
        w.cmd(binary())
            .env("HOME", &home)
            .env(
                "PLOT_SESSION_STATE_DIR",
                w.home.join(".slopmeister/checkout/tmp/plot-session"),
            )
            .args([
                "--json", "board", "pickup", "--once", "--run", RUN, "--board", "remote",
                "--number", "43",
            ])
            .output()
            .unwrap()
    };
    let refused = |question: &Value, why: &str| {
        let out = pickup(question);
        assert!(!out.status.success());
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(reply["error"].as_str().unwrap().contains(why), "{reply}");
    };
    refused(
        &json!({"state":"answered","number":43,"title":"Waive the remaining test guide objection?","context":"Review diff as support for demo.",
        "options":["Waive this diff review","Keep delivery blocked"],
        "answer":{"choice":1,"option":"Waive this diff review","source":"phone","note":""}}),
        "no capped review",
    );
    w.slop(&status[..4]);
    w.fails(&args, "failed diff");
    let result = w.slop(&status);
    let mut q = result["waiver"].clone();
    assert_eq!(q["options"][0], "Waive this diff review");
    assert!(
        q["context"]
            .as_str()
            .unwrap()
            .contains(&w.git(&["rev-parse", "HEAD"]))
    );
    w.fails(&check, "waiver");
    grant(&w, "diff", 42);
    w.fails(&["deliver", "--check", "--diff-waiver", "42"], "waiver");
    w.absent();

    q["state"] = "answered".into();
    q["number"] = 43.into();
    q["answer"] = json!({"option":q["options"][0],"choice":1,"source":"local","note":""});
    refused(&q, "invalid extra review answer");
    q["answer"]["source"] = "phone".into();
    q["answer"]["note"] = "Only if changed".into();
    refused(&q, "without a note");
    q["answer"]["note"] = "".into();
    let mut wrong = q.clone();
    wrong["context"] = "Review diff as support. Request other".into();
    refused(&wrong, "review target differs");
    w.fails(&check, "waiver");
    fs::write(home.join("lost"), "").unwrap();
    let reply: Value = serde_json::from_str(&ok(pickup(&q))).unwrap();
    assert_eq!(reply["result"]["acknowledged"], false);
    fs::remove_file(home.join("lost")).unwrap();
    q["answer"]["taken_at"] = result["previous"]["at"].clone();
    let recovered: Value = serde_json::from_str(&ok(pickup(&q))).unwrap();
    assert_eq!(recovered["result"]["acknowledged"], true);
    w.fails(DELIVER, "failed diff");
    w.fails(
        &[
            "review",
            "replace",
            "--mode",
            "diff",
            "--board-answer",
            "43",
        ],
        "already used",
    );
    assert_eq!(w.slop(&check)["diff_waiver"], 43);
    w.absent();
    let path = other.dir.join("state.json");
    let original: Value = state::load(&path).unwrap();
    let mut changed = original.clone();
    changed["ship_target"]["push"] = "alternate".into();
    state::save(&path, &changed).unwrap();
    w.fails(&check, "mismatched diff waiver");
    other.fails(&check, "mismatched diff waiver");
    state::save(&path, &original).unwrap();
    let push = ["deliver", "--push-only", "--diff-waiver", "43"];
    assert_eq!(w.slop(&push)["pushed"], true);
    assert_eq!(w.slop(&push)["pushed"], false);
    assert_eq!(other.slop(&push)["pushed"], true);
    assert_eq!(w.slop(&status)["previous"]["code"], 1);
    other.git(&["commit", "--allow-empty", "-m", "New head"]);
    other.slop(&["candidate", "freeze"]);
    other.slop(&["spine", "gate"]);
    w.fails(&check, "review members changed");
    other.fails(&check, "review members changed");
}
