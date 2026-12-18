use super::*;

const END: &[&str] = &["review", "run", "--mode", "end", "--prompt", "Final check"];

#[test]
fn separate_reviews() {
    let w = World::new("[profile.default]\nsupport.tool='claude'\nend_reviewer.tool='agy'");
    for (tool, reply) in [
        ("claude", claude("claude-opus-5-5", json!({"passed":true}))),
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
