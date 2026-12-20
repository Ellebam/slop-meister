use super::*;

const END: &[&str] = &["review", "run", "--mode", "end", "--prompt", "Final check"];

#[test]
fn separate_reviews() {
    let w = World::new("[profile.default]\nsupport.tool='claude'\nend_reviewer.tool='agy'");
    for (tool, reply) in [
        ("claude", claude("claude-opus-5-5", clean_diff())),
        ("agy", AGY.into()),
    ] {
        script(
            &w.home.join("bin").join(tool),
            &format!(
                r#"cat >/dev/null
echo {tool} >> "$HOME/calls"
{reply}"#
            ),
        );
    }
    let mut support = DIFF.to_vec();
    support.extend(["--direction", "codex-to-claude"]);
    let mut end = END.to_vec();
    end.extend(["--direction", "codex-to-agy"]);
    let c = w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    w.fails(DELIVER, "missing diff");
    w.fails(
        &[
            "review",
            "run",
            "--mode",
            "diff",
            "--direction",
            "codex-to-agy",
        ],
        "direction differs",
    );
    let a = w.slop(&support);
    assert_eq!(a["tool"], "claude");
    assert_eq!(w.slop(DELIVER)["pushed"], true);
    let b = w.slop(&end);
    assert_eq!(b["tool"], "agy");
    assert_eq!(b["subject"], c["id"]);
    assert_eq!(a["subject"], b["subject"]);
    assert_eq!(b["head"], w.git(&["rev-parse", "HEAD"]));
    assert_eq!(w.slop(&support), a);
    assert_eq!(w.slop(&end), b);
    assert_eq!(
        fs::read_to_string(w.home.join("calls")).unwrap(),
        "claude\nagy\n"
    );
    end.extend(["--candidate", "wrong"]);
    w.fails(&end, "candidate differs");
    fs::write(w.repo.join("change"), "ci fix").unwrap();
    w.git(&["commit", "-am", "Fix CI"]);
    let fix = w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    w.fails(DELIVER, "foreign diff");
    w.fails(END, "foreign end");
    w.slop(&["review", "replace", "--mode", "diff"]);
    w.fails(DELIVER, "missing diff");
    assert_eq!(w.slop(&support)["subject"], fix["id"]);
    assert_eq!(w.slop(DELIVER)["pushed"], true);
    w.slop(&["review", "replace", "--mode", "end"]);
    let final_review = w.slop(END);
    assert_eq!(final_review["round"], 2);
    assert_eq!(final_review["subject"], fix["id"]);
    assert_eq!(final_review["head"], w.git(&["rev-parse", "HEAD"]));
    assert_eq!(
        fs::read_to_string(w.home.join("calls")).unwrap(),
        "claude\nagy\nclaude\nagy\n"
    );
}

#[test]
fn same_tool_and_disclosure() {
    for profile in [
        "",
        "[profile.default.end_reviewer]\ntool='same'\ntier='default'",
    ] {
        let w = World::new(profile);
        w.slop(&["candidate", "freeze"]);
        w.slop(&["spine", "gate"]);
        let diff = w.slop(DIFF);
        assert_eq!(diff["tool"], "codex");
        assert_eq!(w.slop(DELIVER)["support_review"], "same_tool");
        let end = w.slop(END);
        assert_eq!(end["mode"], "end");
        assert_eq!(
            end["tool"],
            if profile.is_empty() {
                "claude"
            } else {
                "codex"
            }
        );
        assert_eq!(w.slop(DIFF), diff);
    }
}

#[test]
fn squash_on_moved_base_resets_both_reviews() {
    let w = World::new("[profile.default]\nreview.max_rounds=1");
    let base = "refs/remotes/origin/main";
    w.git(&["update-ref", base, "main"]);
    w.slop(&["candidate", "freeze"]);
    w.slop(DIFF);
    w.slop(END);
    w.git(&["checkout", "main"]);
    fs::write(w.repo.join("other"), "unrelated").unwrap();
    w.git(&["add", "other"]);
    w.git(&["commit", "-m", "Advance base"]);
    w.git(&["update-ref", base, "main"]);
    w.git(&["checkout", "feature"]);
    for mode in ["diff", "end"] {
        w.fails(&["review", "replace", "--mode", mode], "round limit");
    }
    w.git(&["checkout", "main"]);
    w.git(&["merge", "--squash", "feature"]);
    w.git(&["commit", "-m", "Squash feature"]);
    w.git(&["commit", "--allow-empty", "-m", "Later work"]);
    w.git(&["update-ref", base, "main"]);
    w.git(&["checkout", "feature"]);
    for mode in ["diff", "end"] {
        assert_eq!(
            w.slop(&["review", "replace", "--mode", mode])["next_round"],
            1
        );
    }
}

#[test]
fn end_review_checks_the_verified_commit() {
    let w = World::new("");
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["commit"] = json!("deny");
    state::save(&path, &launch).unwrap();
    fs::write(w.repo.join("change"), "verified").unwrap();
    let candidate = w.slop(&["candidate", "freeze"]);
    w.slop(DIFF);
    w.slop(&["spine", "gate"]);
    w.git(&["commit", "-am", "Commit frozen work"]);
    let head = w.git(&["rev-parse", "HEAD"]);
    w.slop(&["candidate", "verify-commit", "--commit", &head]);
    w.slop(DELIVER);
    script(
        &w.home.join("bin/claude"),
        &format!(
            r#"cat >/dev/null
test "$(cat change)" = verified
{}"#,
            claude("claude-opus-5-5", json!({"passed":true}))
        ),
    );
    let result = w.slop(END);
    assert_eq!(result["head"], head);
    assert_eq!(result["subject"], candidate["id"]);
    let squash = w.git(&[
        "commit-tree",
        "HEAD^{tree}",
        "-p",
        "main",
        "-m",
        "Squash verified change",
    ]);
    let saved: Value = state::load(&w.dir.join("reviews.json")).unwrap();
    for tip in [&head, &squash] {
        w.git(&["update-ref", "refs/remotes/origin/main", tip]);
        for mode in ["end", "diff"] {
            assert_eq!(
                w.slop(&["review", "replace", "--mode", mode, "--status"])["next_round"],
                1
            );
            assert_eq!(
                w.slop(&["review", "replace", "--mode", mode])["next_round"],
                1
            );
        }
        state::save(&w.dir.join("reviews.json"), &saved).unwrap();
    }
}

#[test]
fn follow_up_on_verified_squash_only() {
    let w = World::new("[profile.default.end_reviewer]\nenabled=false");
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["ship_target"]["remote"] = json!("https://github.com/example/demo.git");
    state::save(&path, &launch).unwrap();
    let shared = w.repo.join(".gitignore");
    let common = "*-NOTES.md\n1\n2\n3\n4\n5\n6\n7\n8\n9\n";
    fs::write(&shared, common).unwrap();
    w.git(&["commit", "-am", "Prepare shared file"]);
    w.git(&["branch", "-f", "main"]);
    fs::write(&shared, format!("{common}feature\n")).unwrap();
    w.git(&["commit", "-am", "Change last line"]);
    let prior = w.git(&["rev-parse", "HEAD"]);
    w.git(&["checkout", "main"]);
    fs::write(&shared, format!("base\n{common}")).unwrap();
    w.git(&["commit", "-am", "Change first line"]);
    w.git(&["merge", "--squash", "feature"]);
    w.git(&["commit", "-m", "Land change"]);
    let landed = w.git(&["rev-parse", "HEAD"]);
    w.git(&["push", "origin", "main"]);
    w.git(&["checkout", "feature"]);
    w.git(&["rebase", "--onto", "main", &prior]);
    let file = w.home.join("pr.json");
    let row = json!({"number":7,"state":"MERGED","headRefOid":prior,"headRefName":"feature","baseRefName":"main","headRepository":{"nameWithOwner":"example/demo"},"mergedAt":"2026-01-01T00:00:00Z","mergeCommit":{"oid":landed}});
    fs::write(&file, json!([row]).to_string()).unwrap();
    script(
        &w.home.join("bin/git"),
        r#"case "$1" in
remote) echo https://github.com/example/demo.git ;;
merge-tree) test ! -f "$HOME/broken" || exit 128; exec /usr/bin/git "$@" ;;
*) exec /usr/bin/git "$@" ;;
esac"#,
    );
    script(
        &w.home.join("bin/gh"),
        r#"case "$1 $2" in
"repo view") echo '{"nameWithOwner":"example/demo","defaultBranchRef":{"name":"main"}}' ;;
"pr list") if test -f "$HOME/create"; then cat "$HOME/open.json"; else cat "$HOME/pr.json"; fi ;;
"pr view") if test "$3" = 7; then cat "$HOME/pr-view.json"; else echo '{"mergeable":"MERGEABLE"}'; fi ;;
"pr create") touch "$HOME/create" ;;
*) exit 1 ;;
esac"#,
    );
    fs::write(w.home.join("pr-view.json"), row.to_string()).unwrap();
    let body = w.home.join("body");
    fs::write(&body, "Independent review: N/A - disabled\nFollows #7").unwrap();
    fs::set_permissions(&body, fs::Permissions::from_mode(0o600)).unwrap();
    let args = [
        "deliver",
        "--title",
        "Next",
        "--body-file",
        body.to_str().unwrap(),
    ];
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    w.fails(&args, "follow-up");
    w.absent();
    fs::write(w.repo.join("change"), "two").unwrap();
    w.git(&["commit", "-am", "Next change"]);
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    for bad in [
        json!([row, row]),
        json!([{ "state":"CLOSED","number":7,"headRefName":"feature","baseRefName":"main","headRepository":{"nameWithOwner":"example/demo"}}]),
    ] {
        fs::write(&file, bad.to_string()).unwrap();
        w.fails(&args, "ambiguous");
        w.absent();
    }
    for field in ["headRefOid", "mergeCommit", "headRefName"] {
        let mut bad = row.clone();
        bad[field] = json!("wrong");
        fs::write(&file, json!([bad]).to_string()).unwrap();
        w.fails(
            &args,
            if field == "headRefName" {
                "foreign"
            } else {
                "invalid"
            },
        );
        w.absent();
    }
    fs::write(&file, json!([row]).to_string()).unwrap();
    let view = w.home.join("pr-view.json");
    let mut changed = row.clone();
    let forged = w.git(&[
        "commit-tree",
        "main~2^{tree}",
        "-p",
        "main~2",
        "-m",
        "Forged",
    ]);
    changed["headRefOid"] = json!(forged);
    fs::write(&view, changed.to_string()).unwrap();
    w.fails(&args, "merged PR changed");
    w.absent();
    fs::write(&file, json!([changed]).to_string()).unwrap();
    w.fails(&args, "unverified squash");
    w.absent();
    fs::write(&view, row.to_string()).unwrap();
    fs::write(&file, json!([row]).to_string()).unwrap();
    let broken = w.home.join("broken");
    fs::write(&broken, "").unwrap();
    w.fails(&args, "git failed");
    w.absent();
    fs::remove_file(broken).unwrap();
    let head = w.git(&["rev-parse", "HEAD"]);
    let open = json!({"number":8,"state":"OPEN","headRefOid":head,"headRefName":"feature","baseRefName":"main","headRepository":row["headRepository"],"title":"Next","url":"https://github.com/example/demo/pull/8","body":"Independent review: N/A - disabled\nFollows #7\n\nEnd review is disabled."});
    fs::write(w.home.join("open.json"), json!([row, open]).to_string()).unwrap();
    assert_eq!(w.slop(&args)["pr_action"], "created");
    assert!(w.home.join("create").exists());
    assert!(
        w.git(&["ls-remote", "origin", "refs/heads/feature"])
            .starts_with(&w.git(&["rev-parse", "HEAD"]))
    );
}

#[test]
fn requested_neon_keeps_the_pinned_end_review() {
    let w = World::new("");
    let candidate = w.slop(&["candidate", "freeze"]);
    let mut run = END.to_vec();
    run.extend([
        "--direction",
        "codex-to-agy",
        "--candidate",
        candidate["id"].as_str().unwrap(),
    ]);
    let replace = [
        "review",
        "replace",
        "--mode",
        "end",
        "--direction",
        "codex-to-agy",
    ];
    for direction in ["codex-to-codex", "claude-to-agy"] {
        w.fails(
            &[END, &["--direction", direction]].concat(),
            "direction differs",
        );
        w.fails(&[&replace[..5], &[direction]].concat(), "direction differs");
    }
    let pinned = w.slop(END);
    assert_eq!(pinned["tool"], "claude");
    let settings = w.home.join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(&settings, r#"{"useG1Credits":true}"#).unwrap();
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();
    w.fails(&run, "paid credits");
    fs::remove_file(settings).unwrap();
    let neon = w.slop(&run);
    assert_eq!(neon["model"], "gemini-4-neon-high");
    assert_eq!(w.slop(&run), neon);
    let status = [&replace[..], &["--status"]].concat();
    assert_eq!(w.slop(&status)["previous"], neon);
    assert_eq!(w.slop(&replace)["next_round"], 2);
    assert_eq!(w.slop(&status)["current"], false);
    assert_eq!(w.slop(&run)["round"], 2);
    assert_eq!(w.slop(END), pinned);
    let history: Value = state::load(&w.dir.join("reviews.json")).unwrap();
    assert_eq!(history["rounds"]["end:agy"][0], neon);
}

#[test]
fn diff_gate_distinguishes_guide_notes_and_blockers() {
    let w = World::new("");
    let args = scratch_diff(&w, "Check the file.");
    let guide = args.last().unwrap();
    let mut report = json!({"passed":false,"security_lens":"clean","acceptance":"proved",
        "findings":[], "reason":"Guide typo",
        "guide_findings":[{"file":guide,"scenario":"read","kind":"wording","problem":"Typo"}],
        "scenarios":[{"id":"read","status":"pass","reason":"Checked file"},{"id":"extra","status":"pass","reason":"Checked encoding"}]});
    emit(&w, &report);
    let pass = w.slop(&args);
    assert_eq!(pass["code"], 0);
    assert_eq!(pass["guide_findings"][0]["problem"], "Typo");
    assert_eq!(pass["security_lens"], "clean");
    assert_eq!(pass["reviewer_passed"], false);
    assert_eq!(w.slop(&args), pass);
    assert_eq!(w.slop(&["deliver", "--check"])["ready"], true);
    w.slop(&["review", "replace", "--mode", "diff"]);
    report["guide_findings"][0]["file"] = json!("change");
    report["passed"] = json!(true);
    emit(&w, &report);
    w.fails(&args, "failed diff review");
    w.fails(DELIVER, "failed diff");
    w.absent();
}

pub(super) fn scratch_diff(w: &World, body: &str) -> Vec<&'static str> {
    let guide = ".slopmeister-scratch/demo-TEST-GUIDE.md";
    fs::create_dir(w.repo.join(".slopmeister-scratch")).unwrap();
    fs::write(w.repo.join(".git/info/exclude"), ".slopmeister-scratch/\n").unwrap();
    fs::write(
        w.repo.join(guide),
        format!("### Scenario read: Read change\n{body}\n"),
    )
    .unwrap();
    fs::set_permissions(w.repo.join(guide), fs::Permissions::from_mode(0o600)).unwrap();
    let mut args = DIFF.to_vec();
    *args.last_mut().unwrap() = guide;
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    args
}

pub(super) fn emit(w: &World, report: &Value) {
    fs::write(w.home.join("reply"), report.to_string()).unwrap();
    script(
        &w.home.join("bin/codex"),
        &format!(
            r#"{CODEX}
cat > "$HOME/prompt"
cat "$HOME/reply""#
        ),
    );
}

#[test]
fn diff_gate_matches_the_actual_check() {
    let report = json!({"passed":false,"security_lens":"clean","acceptance":"proved",
        "findings":[], "guide_findings":[], "reason":"Read-only sandbox",
        "scenarios":[{"id":"read","status":"could_not_run","blocker":"sandbox","reason":"Cache lock"},{"id":"extra","status":"pass","reason":"Checked encoding"}]});
    let exact = r#"Gate: ["test","-f","change"]"#;
    let w = World::new("");
    let args = scratch_diff(&w, exact);
    emit(&w, &report);
    let pass = w.slop(&args);
    assert_eq!(pass["code"], 0);
    assert_eq!(pass["scenarios"][0]["status"], "could_not_run");
    assert_eq!(pass["scenarios"][0]["blocker"], "sandbox");
    assert_eq!(w.slop(&args), pass);
    assert!(
        fs::read_to_string(w.home.join("prompt"))
            .unwrap()
            .contains(w.repo.to_str().unwrap())
    );
    assert_eq!(w.slop(&["deliver", "--check"])["ready"], true);
    for failure in [
        "different command",
        "additional check",
        "missing",
        "failed",
        "foreign",
        "not sandbox",
        "no independent input",
    ] {
        let w = World::new("");
        let args = scratch_diff(
            &w,
            match failure {
                "different command" => r#"Gate: ["test","-f","other"]"#,
                "additional check" => "Gate: [\"test\",\"-f\",\"change\"]\nAlso check the API.",
                _ => exact,
            },
        );
        let file = w.dir.join("gate.json");
        let mut gate: Value = state::load(&file).unwrap();
        let mut bad = report.clone();
        bad["passed"] = json!(true);
        match failure {
            "missing" => fs::remove_file(file).unwrap(),
            "failed" | "foreign" => {
                if failure == "failed" {
                    gate["code"] = json!(1)
                } else {
                    gate["candidate"] = json!("other")
                }
                state::save(&file, &gate).unwrap();
            }
            "no independent input" => {
                bad["scenarios"].as_array_mut().unwrap().pop();
            }
            "not sandbox" => bad["scenarios"][0]["blocker"] = json!("setup"),
            _ => (),
        }
        emit(&w, &bad);
        w.fails(&args, "failed diff review");
        w.fails(DELIVER, "failed diff");
        w.absent();
    }
}

#[test]
fn diff_gate_requires_a_named_scenario_outside_scratch() {
    let w = World::new("");
    fs::write(w.repo.join("demo-NOTES.md"), "# Plan\nRead change.\n").unwrap();
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    emit(&w, &clean_diff());
    w.fails(DIFF, "failed diff review");
    w.fails(DELIVER, "failed diff");
    w.absent();

    let optional = World::new("[profile.default]\nstability='low'");
    optional.slop(&["candidate", "freeze"]);
    optional.slop(&["spine", "gate"]);
    assert_eq!(optional.slop(&DIFF[..DIFF.len() - 2])["code"], 0);
}

#[test]
fn diff_gate_refuses_contradictory_or_missing_proof() {
    for (field, value) in [
        (
            "findings",
            json!([{"severity":"low","file":"change","title":"Wrong output"}]),
        ),
        ("status", json!("fail")),
        ("id", json!("other")),
        ("result", json!("fail")),
        ("blocker", json!("setup")),
        ("security_lens", json!("findings")),
        ("security_must_fix", json!(true)),
        ("security_lens", Value::Null),
        ("acceptance", json!("unverified")),
        ("findings", Value::Null),
        ("reason", json!("too much ".repeat(6000))),
    ] {
        let w = World::new("");
        let args = scratch_diff(&w, "Read change.");
        let mut report = clean_diff();
        match field {
            "status" | "id" | "result" | "blocker" => report["scenarios"][0][field] = value,
            _ => report[field] = value,
        }
        emit(&w, &report);
        w.fails(&args, "failed diff review");
        w.fails(DELIVER, "failed diff");
        w.absent();
    }
}

#[test]
fn diff_gate_does_not_grandfather_legacy_passes() {
    let w = World::new("");
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    w.slop(DIFF);
    let path = w.dir.join("reviews.json");
    let mut saved: Value = state::load(&path).unwrap();
    let v = saved["active"]["diff"].as_object_mut().unwrap();
    v.remove("reviewer_passed");
    v.remove("security_lens");
    state::save(&path, &saved).unwrap();
    let status = w.slop(&["review", "replace", "--mode", "diff", "--status"]);
    assert_eq!(status["previous"]["code"], 0);
    assert_eq!(status["current"], false);
    w.fails(DIFF, "legacy diff");
    w.fails(DELIVER, "failed diff");
    w.absent();
}
