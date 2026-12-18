use super::*;

const END: &[&str] = &["review", "run", "--mode", "end", "--prompt", "Final check"];

#[test]
fn separate_reviews() {
    let w = World::new("[profile.default]\nsupport.tool='claude'\nend_reviewer.tool='agy'");
    for (tool, model) in [("claude", "claude-opus-5-5"), ("agy", "gemini-4-neon-high")] {
        script(
            &w.home.join("bin").join(tool),
            &format!(
                r#"cat >/dev/null
echo {tool} >> "$HOME/calls"
echo '{{"model":"{model}","effort":"high","passed":true}}'"#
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
        r#"cat >/dev/null
test "$(cat change)" = verified
echo '{"model":"claude-opus-5-5","effort":"high","passed":true}'"#,
    );
    let result = w.slop(END);
    assert_eq!(result["head"], head);
    assert_eq!(result["subject"], candidate["id"]);
    w.git(&["update-ref", "refs/remotes/origin/main", &head]);
    for mode in ["end", "diff"] {
        assert_eq!(
            w.slop(&["review", "replace", "--mode", mode])["next_round"],
            1
        );
    }
}
