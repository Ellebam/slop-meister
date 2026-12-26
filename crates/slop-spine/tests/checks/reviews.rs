use super::*;

const END: &[&str] = &["review", "run", "--mode", "end", "--prompt", "Final check"];

#[test]
fn diff_guide_notes() {
    let w = World::new("");
    fs::write(
        w.repo.join("demo-NOTES.md"),
        "### Scenario retry: Repeat gate\ntest -f change",
    )
    .unwrap();
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    script(
        &w.home.join("bin/codex"),
        &format!(
            r#"{CODEX}
while test "$1" != --output-schema; do shift; done
cp "$2" "$HOME/schema"
cat >/dev/null
echo '{{"passed":true,"scenarios":[{{"id":"retry","status":"could_not_run","reason":"read-only"}}],"guide_findings":[{{"scenario":"retry","problem":"Stale scratch path","raw":"discard"}}]}}'"#
        ),
    );
    let review = w.slop(DIFF);
    let schema: Value = serde_json::from_slice(&fs::read(w.home.join("schema")).unwrap()).unwrap();
    assert!(schema["properties"]["guide_findings"].is_object());
    assert_eq!(review["guide_findings"][0]["problem"], "Stale scratch path");
    assert!(!review.to_string().contains("discard"));
    assert_eq!(review["tests"], "not run");
    assert_eq!(review["scenarios"][0]["reason"], "read-only");
    let check = w.slop(&["deliver", "--check"]);
    assert_eq!(check["workspaces"][0]["tests"]["gate"], "passed");
    assert_eq!(check["ready"], true);
}

#[test]
fn diff_rejects_bad_evidence() {
    let w = World::new("[profile.default.support]\ntool='claude'");
    w.slop(&["candidate", "freeze"]);
    for (mut reply, diagnostic) in [
        (
            json!({"scenarios":[{"id":"retry","status":"pass"},{"id":" retry ","status":"pass"}]}),
            "duplicate scenario",
        ),
        (json!({"reason":{"text":"hidden"}}), "reason"),
        (json!({"reasons":["one", false]}), "reason"),
        (
            json!({"scenarios":[{"id":"retry","status":"pass","reason":null}]}),
            "reason",
        ),
        (json!({"findings":[{"reason":42}]}), "reason"),
        (
            json!({"scenarios":[{"id":"retry","status":["FAKE"]}]}),
            "invalid scenario status, expected text (cause=invalid_evidence",
        ),
    ] {
        reply["passed"] = true.into();
        script(
            &w.home.join("bin/claude"),
            &claude("claude-opus-5-6", reply),
        );
        w.fails(DIFF, diagnostic);
    }
}

#[test]
fn diff_requires_named_scenarios() {
    let w = World::new("");
    w.slop(&["candidate", "freeze"]);
    let reply = |scenarios: Value| {
        script(
            &w.home.join("bin/codex"),
            &format!(
                "{CODEX}\necho '{}'",
                json!({"passed":true,"scenarios":scenarios})
            ),
        );
    };
    reply(json!([{"id":"free_test","status":"pass"},{"id":"retry","status":"pass"}]));
    for (guide, why) in [
        ("No checks", "scenario"),
        (
            "### Scenario retry: One\n### Scenario  retry : Two",
            "scenario",
        ),
        (
            "### Scenario retry: One\n### scenario offline: Two",
            "guide line 2 ",
        ),
    ] {
        fs::write(w.repo.join("demo-NOTES.md"), guide).unwrap();
        w.fails(DIFF, why);
    }
    fs::write(
        w.repo.join("demo-NOTES.md"),
        "### Scenario retry: One\n### Scenario offline: Two",
    )
    .unwrap();
    assert_eq!(w.slop(DIFF)["tests"], "incomplete");
    for (status, tests) in [("pass", "passed"), ("fail", "failed")] {
        w.forget();
        reply(
            json!([{"id":"free_test","status":"pass"},{"id":"retry","status":"pass"},{"id":"offline","status":status}]),
        );
        assert_eq!(w.slop(DIFF)["tests"], tests);
    }
}

#[test]
fn diff_compares_a_masked_scenario_id() {
    let w = World::new("");
    w.slop(&["candidate", "freeze"]);
    // The first ID stays readable. The output hides the others, and both look the same there.
    let [plain, first, second] = [
        "coverageofcombinedrepositorygatepass",
        "ghp_FAKEone",
        "ghp_FAKEtwo",
    ];
    let guide = format!(
        "### Scenario {plain}: One\n### Scenario {first}: Two\n### Scenario {second}: Three"
    );
    fs::write(w.repo.join("demo-NOTES.md"), guide).unwrap();
    for (ids, tests) in [
        (vec!["free_test", plain, first, second], "passed"),
        (vec!["free_test", plain, first], "incomplete"),
    ] {
        let rows: Vec<_> = ids
            .iter()
            .map(|id| json!({"id":id,"status":"pass"}))
            .collect();
        script(
            &w.home.join("bin/codex"),
            &format!(
                "{CODEX}\necho '{}'",
                json!({"passed":true,"scenarios":rows})
            ),
        );
        let review = w.slop(DIFF);
        assert_eq!(review["tests"], tests, "{review}");
        assert_eq!(review["scenarios"][1]["id"], plain);
        assert_eq!(review["scenarios"][2]["id"], "[REDACTED]");
        assert!(!review.to_string().contains("FAKE"), "{review}");
    }
}

#[test]
fn failure_log_masks_a_key_over_several_plain_lines() {
    let w = World::new("[profile.default]\nsupport.tool='agy'");
    let key = |kind: &str| format!("-----{kind} PRIVATE KEY-----");
    fs::write(
        w.home.join("lines"),
        format!(
            "{}\nFAKEone\n\n{{\"event\":\"tool\"}}\nFAKEtwo\n{}\npassword: |\n  FAKEthree\n{}\n  FAKEfour\nbuild stopped\n",
            key("BEGIN"),
            key("END"),
            r#"{"event":"error","error":"quota used"}"#
        ),
    )
    .unwrap();
    script(
        &w.home.join("bin/agy"),
        "cat >/dev/null\ncat \"$HOME/lines\"\nexit 1",
    );
    w.fails(PLAN, "cause=command_failed");
    let log: Value = state::load(&w.dir.join("review-failure-plan.json")).unwrap();
    let tail = log["stdout_tail"].as_str().unwrap();
    assert!(!tail.contains("FAKE"), "{tail}");
    assert!(tail.ends_with("build stopped\nquota used"), "{tail}");
}

#[test]
fn diff_asks_for_a_free_test_before_the_guide() {
    let w = World::new("");
    w.slop(&["candidate", "freeze"]);
    let reply = |scenarios: Value| {
        script(
            &w.home.join("bin/codex"),
            &format!(
                r#"{CODEX}
cat > "$HOME/input"
path=$(sed -n 's/.* the guide at \([^ ]*\) .*/\1/p' "$HOME/input")
cat "$path" > "$HOME/guide"
echo "$PWD/$path" > "$HOME/path"
ls -ld . "$path" | cut -c1-10 > "$HOME/mode"
test ! -e "$HOME/stop" || exit 1
echo '{}'"#,
                json!({"passed":true,"scenarios":scenarios})
            ),
        );
    };
    let home = |name: &str| fs::read_to_string(w.home.join(name)).unwrap();
    let guide = "## Plan\nShip one change\n### Scenario retry: Known limit\n";
    fs::write(w.repo.join("demo-NOTES.md"), guide).unwrap();

    // The prompt of the worker names no free test. Without its result nothing passed.
    reply(json!([{"id":"retry","status":"pass"}]));
    assert_eq!(w.slop(DIFF)["tests"], "incomplete");
    let input = home("input");
    let free = input.find("free_test").expect("no free test in the prompt");
    assert!(free < input.find("Check change").unwrap());
    assert!(!input.contains("Known limit"), "{input}");
    assert_eq!(home("guide"), guide);
    assert_eq!(home("mode"), "drwx------\n-rw-------\n");
    assert!(!Path::new(home("path").trim()).exists());
    fs::write(w.home.join("stop"), "").unwrap();
    w.fails(DIFF, "cause=command_failed");
    assert!(!Path::new(home("path").trim()).exists());
    fs::remove_file(w.home.join("stop")).unwrap();
    reply(json!([{"id":"free_test","status":"could_not_run"},{"id":"retry","status":"pass"}]));
    assert_eq!(w.slop(DIFF)["tests"], "incomplete");
    reply(json!([{"id":"free_test","status":"pass"},{"id":"retry","status":"pass"}]));
    assert_eq!(w.slop(DIFF)["tests"], "passed");

    // Only the exact statement in the plan exempts a change.
    reply(json!([{"id":"retry","status":"pass"}]));
    for (line, tests) in [
        ("Live check: none: no device here", "incomplete"),
        ("Live check: none: no observable behavior", "passed"),
        (
            "Live check: none: no observable behavior\nLive check: run it",
            "incomplete",
        ),
    ] {
        fs::write(
            w.repo.join("demo-NOTES.md"),
            format!("# Demo\n## Plan\nShip one change\n{line}\n### Scenario retry: Known limit\n"),
        )
        .unwrap();
        w.forget();
        assert_eq!(w.slop(DIFF)["tests"], tests, "{line}");
        assert_eq!(home("input").contains("free_test"), tests != "passed");
    }
    assert_eq!(home("guide"), home("work/demo-NOTES.md"));
}

#[test]
fn diff_never_writes_the_guide_through_a_link() {
    let w = World::new("");
    w.slop(&["candidate", "freeze"]);
    let (other, template) = (w.home.join("other"), w.home.join("template"));
    fs::write(&other, "keep").unwrap();
    fs::create_dir(&template).unwrap();
    std::os::unix::fs::symlink(&other, template.join("support-guide.md")).unwrap();
    let config = w.home.join("gitconfig");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        format!("{text}\n[init]\ntemplateDir = {}\n", template.display()),
    )
    .unwrap();
    w.fails(DIFF, "File exists");
    assert_eq!(fs::read_to_string(&other).unwrap(), "keep");
}

#[test]
fn separate_reviews() {
    let w = World::new("[profile.default]\nsupport.tool='claude'\nend_reviewer.tool='agy'");
    for (tool, reply) in [
        ("claude", claude("claude-opus-5-6", json!({"passed":true}))),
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
    assert_eq!(a["tests"], "not run");
    assert_eq!(w.slop(DELIVER)["pushed"], true);
    let b = w.slop(&end);
    assert_eq!(b["tool"], "agy");
    assert_eq!(b["subject"], c["id"]);
    assert_eq!(a["subject"], b["subject"]);
    assert_eq!(b["head"], w.git(&["rev-parse", "HEAD"]));
    assert_eq!(w.slop(&support), a);
    assert_eq!(w.slop(&end), b);
    w.forget();
    assert_eq!(
        fs::read_to_string(w.home.join("calls")).unwrap(),
        "claude\nagy\nclaude\nagy\n"
    );
    end.extend(["--candidate", "wrong"]);
    w.fails(&end, "candidate differs");
    fs::write(w.repo.join("change"), "ci fix").unwrap();
    w.git(&["commit", "-am", "Fix CI"]);
    let fix = w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    assert_eq!(w.slop(&support)["subject"], fix["id"]);
    assert_eq!(w.slop(DELIVER)["pushed"], true);
    let final_review = w.slop(END);
    assert_eq!(final_review["subject"], fix["id"]);
    assert_eq!(final_review["head"], w.git(&["rev-parse", "HEAD"]));
    assert_eq!(
        fs::read_to_string(w.home.join("calls")).unwrap(),
        "claude\nagy\nclaude\nagy\nclaude\nagy\n"
    );
}

#[test]
fn every_reviewer_needs_a_checked_workspace() {
    for tool in ["claude", "codex", "agy"] {
        let w = World::new(&format!("[profile.default]\nsupport.tool='{tool}'"));
        let client = w.home.join("bin").join(tool);
        let reply = fs::read_to_string(&client).unwrap();
        let counted = reply.replacen(
            "cat >/dev/null",
            "cat >/dev/null\necho >> \"$HOME/calls\"",
            1,
        );
        slop_testkit::api::write_program(&client, counted, 0o700);
        w.slop(&["candidate", "freeze"]);
        fs::write(w.home.join("blocked"), "").unwrap();
        w.fails(DIFF, "workspace check failed");
        assert!(!w.home.join("calls").exists(), "{tool}");

        fs::remove_file(w.home.join("blocked")).unwrap();
        assert_eq!(w.slop(DIFF)["tool"], tool);
        assert!(w.home.join("calls").exists(), "{tool}");
    }
}

#[test]
fn same_tool_support_and_optional_end_routes() {
    for profile in [
        "",
        "[profile.default.end_reviewer]\ntool='same'\ntier='default'",
    ] {
        let w = World::new(profile);
        w.slop(&["candidate", "freeze"]);
        w.slop(&["spine", "gate"]);
        let diff = w.slop(DIFF);
        assert_eq!(diff["tool"], "codex");
        assert_eq!(w.slop(DELIVER)["pushed"], true);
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
    let diff = w.slop(DIFF);
    assert_eq!(diff["subject"], candidate["id"]);
    assert_eq!(diff["head"], head);
    w.slop(DELIVER);
    script(
        &w.home.join("bin/claude"),
        &format!(
            r#"cat >/dev/null
test "$(cat change)" = verified
{}"#,
            claude("claude-opus-5-6", json!({"passed":true}))
        ),
    );
    let result = w.slop(END);
    assert_eq!(result["head"], head);
    assert_eq!(result["subject"], candidate["id"]);
    fs::write(w.repo.join("change"), "different").unwrap();
    w.fails(DIFF, "does not match frozen candidate");
    w.git(&["commit", "-am", "Change after freeze"]);
    w.fails(DIFF, "does not match frozen candidate");
}

#[test]
fn follow_up_on_verified_squash_only() {
    let w = World::new("[profile.default.end_reviewer]\nenabled=false");
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["ship_target"]["remote"] = json!("https://github.com/example/demo.git");
    state::save(&path, &launch).unwrap();
    let shared = w.repo.join(".gitignore");
    let rules = fs::read_to_string(&shared).unwrap();
    let common = format!("{rules}1\n2\n3\n4\n5\n6\n7\n8\n9\n");
    fs::write(&shared, &common).unwrap();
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
push) for ref in "$@"; do :; done; exec /usr/bin/git push origin "$ref" ;;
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
    fs::write(&body, "Follows #7").unwrap();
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
    let open = json!({"number":8,"state":"OPEN","headRefOid":head,"headRefName":"feature","baseRefName":"main","headRepository":row["headRepository"],"title":"Next","url":"https://github.com/example/demo/pull/8","body":"Follows #7"});
    fs::write(w.home.join("open.json"), json!([row, open]).to_string()).unwrap();
    // A local view of the prior branch must not change the recorded squash.
    w.git(&["replace", &prior, &forged]);
    assert_eq!(w.slop(&args)["pr_action"], "created");
    assert!(w.home.join("create").exists());
    assert!(
        w.git(&["ls-remote", "origin", "refs/heads/feature"])
            .starts_with(&w.git(&["rev-parse", "HEAD"]))
    );
}

#[test]
fn requested_neon_keeps_the_pinned_end_review() {
    use slop_core::api::paths::private_group;
    use std::os::unix::fs::MetadataExt;
    let w = World::new("");
    let candidate = w.slop(&["candidate", "freeze"]);
    let mut run = END.to_vec();
    run.extend([
        "--direction",
        "codex-to-agy",
        "--candidate",
        candidate["id"].as_str().unwrap(),
    ]);
    for direction in ["codex-to-codex", "claude-to-agy"] {
        w.fails(
            &[END, &["--direction", direction]].concat(),
            "direction differs",
        );
    }
    let pinned = w.slop(END);
    assert_eq!(pinned["tool"], "claude");
    let settings = w.home.join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(&settings, r#"{"useG1Credits":true}"#).unwrap();
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();
    w.fails(&run, "paid credits");
    // agy writes this file again under umask 002. Only the login's own group may keep write.
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o664)).unwrap();
    let own = private_group(fs::metadata(&settings).unwrap().gid());
    let refusal = "unsafe file mode 0664, run chmod 0644";
    w.fails(&run, if own { "paid credits" } else { refusal });
    fs::write(&settings, "{}").unwrap();
    if !own {
        w.fails(&run, refusal);
        fs::set_permissions(&settings, fs::Permissions::from_mode(0o644)).unwrap();
    }
    let neon = w.slop(&run);
    assert_eq!(neon["model"], "gemini-4-neon-high");
    w.forget();
    assert_eq!(w.slop(&run), neon);
    assert_eq!(w.slop(END), pinned);
    assert!(!w.dir.join("reviews.json").exists());
}

#[test]
fn diff_failure_names_cause_log_and_stage() {
    use std::os::unix::fs::MetadataExt;
    let w = World::new("[profile.default]\nsupport.tool='agy'\nend_reviewer.enabled=false");
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    script(
        &w.home.join("bin/agy"),
        r#"cat >/dev/null
echo '{"event":"init","init":{"model":"gemini-4-neon-high"}}'
printf '%s\n' '{"event":"result","result":{"status":"SUCCESS","response":"Completed simulator checks with outputTokens=42 and Bearer topsecret-999 at https://example.invalid/run"}}'"#,
    );
    let out = w.cmd(binary()).arg("--json").args(DIFF).output().unwrap();
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(1), "{reply}");
    let err = reply["error"].as_str().unwrap();
    let log_path = w.dir.join("review-failure-diff.json");
    assert!(err.contains("invalid reviewer result"), "{err}");
    assert!(err.contains("cause=non_json_verdict"), "{err}");
    assert!(
        err.contains(&log_path.display().to_string()),
        "{err} missing {}",
        log_path.display()
    );
    let meta = fs::symlink_metadata(&log_path).unwrap();
    assert_eq!(meta.mode() & 0o777, 0o600);
    let log: Value = state::load(&log_path).unwrap();
    assert_eq!(log["mode"], "diff");
    assert_eq!(log["tool"], "agy");
    assert_eq!(log["cause"], "non_json_verdict");
    assert!(log["duration_s"].as_u64().is_some(), "{log}");
    let response = log["response"].as_str().unwrap();
    assert!(response.contains("Completed simulator checks"), "{log}");
    assert!(response.contains("outputTokens=42"), "{log}");
    assert!(response.contains("https://example.invalid/run"), "{log}");
    assert!(!response.contains("topsecret-999"), "{log}");
    assert!(response.contains("[REDACTED]"), "{log}");
    let stages: Vec<Value> = state::load(&w.dir.join("stages.json")).unwrap();
    let failed = stages
        .iter()
        .find(|s| s["name"] == "support_review_failed")
        .expect("missing support_review_failed stage");
    assert!(failed["duration_s"].as_u64().is_some(), "{failed}");
    let check = w.slop(&["deliver", "--check"]);
    assert_eq!(check["review"], "not recorded");

    // A second failure overwrites the single per-mode log without creating extra files.
    script(
        &w.home.join("bin/agy"),
        r#"cat >/dev/null
echo '{"event":"init","init":{"model":"gemini-4-neon-high"}}'
printf '%s\n' '{"event":"result","result":{"status":"SUCCESS","response":"{\"passed\":true"}}'"#,
    );
    w.fails(DIFF, "cause=malformed_json");
    let logs: Vec<_> = fs::read_dir(&w.dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("review-failure-")
        })
        .collect();
    assert_eq!(logs.len(), 1);
    let second_log: Value = state::load(&log_path).unwrap();
    assert_eq!(second_log["cause"], "malformed_json");

    // A symlink at the failure log path is refused without overwriting its target.
    let target = w.home.join("sentinel");
    fs::write(&target, "untouched").unwrap();
    fs::remove_file(&log_path).unwrap();
    std::os::unix::fs::symlink(&target, &log_path).unwrap();
    w.fails(DIFF, "log unavailable");
    assert_eq!(fs::read_to_string(&target).unwrap(), "untouched");
    fs::remove_file(&log_path).unwrap();

    // Pre-spawn refusal does not record a failed stage or overwrite the log.
    let stage_count = state::load::<Vec<Value>>(&w.dir.join("stages.json"))
        .unwrap()
        .len();
    let settings = w.home.join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(&settings, r#"{"useG1Credits":true}"#).unwrap();
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();
    w.fails(DIFF, "paid credits");
    assert_eq!(
        state::load::<Vec<Value>>(&w.dir.join("stages.json"))
            .unwrap()
            .len(),
        stage_count
    );
    fs::remove_file(&settings).unwrap();

    // Post-spawn subject change still records a failed stage and overwrites the log.
    script(
        &w.home.join("bin/agy"),
        r#"cat >/dev/null
echo dirty >> change
echo '{"event":"init","init":{"model":"gemini-4-neon-high"}}'
printf '%s\n' '{"event":"result","result":{"status":"SUCCESS","response":"{\"passed\":true,\"score\":8}"}}'"#,
    );
    w.fails(DIFF, "cause=subject_changed");
    let subject_log: Value = state::load(&log_path).unwrap();
    assert_eq!(subject_log["cause"], "subject_changed");
    assert_eq!(
        state::load::<Vec<Value>>(&w.dir.join("stages.json"))
            .unwrap()
            .len(),
        stage_count + 1
    );

    // Prose-wrapped fenced JSON succeeds and records support_review with duration_s.
    script(
        &w.home.join("bin/agy"),
        r#"cat >/dev/null
echo '{"event":"init","init":{"model":"gemini-4-neon-high"}}'
printf '%s\n' '{"event":"result","result":{"status":"SUCCESS","response":"Finished checks.\n```JSON\n{\"passed\":true,\"score\":9,\"scenarios\":[{\"id\":\"free_test\",\"status\":\"pass\"},{\"id\":\"retry\",\"status\":\"pass\"}]}\n```"}}'"#,
    );
    let ok = w.slop(DIFF);
    assert_eq!(ok["reviewer_passed"], true);
    assert_eq!(ok["tests"], "passed");
    let timing = w.slop(&["spine", "timing"]);
    let rows = timing.as_array().unwrap();
    assert!(
        rows.iter().any(|r| r["stage"] == "support_review_failed"),
        "{timing}"
    );
    assert!(
        rows.iter().any(|r| r["stage"] == "support_review"),
        "{timing}"
    );
}

#[test]
fn only_the_stop_codex_reports_counts_as_a_safety_stop() {
    let w = World::new("[profile.default.end_reviewer]\ntool='same'\ntier='default'");
    let head = w.slop(&["candidate", "freeze"]);
    let reply = |lines: &str, end: &str| {
        fs::write(w.home.join("lines"), lines).unwrap();
        script(
            &w.home.join("bin/codex"),
            &format!("cat >/dev/null\n{CODEX}\ncat \"$HOME/lines\" >&2\n{end}"),
        );
    };
    let policy = "ERROR: This content was flagged for possible cybersecurity risk.";
    let used = "tokens used\n12,345\n";
    // A reviewer that quotes the text, a negative verdict and an unknown stop are none.
    for (lines, end, cause) in [
        (
            format!("codex\n{policy}\nERROR: stream disconnected\n{used}"),
            "exit 1",
            "command_failed",
        ),
        (
            format!("codex\nThe source holds {policy}\n{used}"),
            "exit 1",
            "command_failed",
        ),
        (
            "ERROR: This content was refused.\n".into(),
            "exit 1",
            "command_failed",
        ),
        (format!("{policy}\n"), "kill -KILL $$", "command_failed"),
        (format!("{policy}\n"), "echo stopped", "non_json_verdict"),
    ] {
        reply(&lines, end);
        w.fails(END, &format!("cause={cause}"));
    }
    reply(&format!("{policy}\n"), r#"echo '{"passed":false}'"#);
    let negative = w.slop(END);
    assert_eq!(negative["reviewer_passed"], false);
    assert_eq!(negative["first_stop"], Value::Null);

    reply(&format!("{policy}\n{policy}\n{used}"), "exit 1");
    w.fails(END, "cause=safety_stop");
    // The first stop stays, whatever the runs of the other model return before a verdict.
    let mut other = END.to_vec();
    other.extend(["--model", "gpt-6.3-astra", "--effort", "high"]);
    w.fails(&other, "cause=safety_stop");
    reply("ERROR: stream disconnected\n", "exit 1");
    w.fails(&other, "cause=command_failed");
    script(
        &w.home.join("bin/codex"),
        &format!(
            "cat >/dev/null\n{}\necho '{}'",
            CODEX.replace("gpt-6.2-sol", "gpt-6.3-astra"),
            r#"{"passed":true}"#
        ),
    );
    let result = w.slop(&other);
    assert_eq!(result["model"], "gpt-6.3-astra");
    assert_eq!(result["first_stop"]["cause"], "safety_stop");
    assert_eq!(result["first_stop"]["model"], "gpt-6.2-sol");
    assert_eq!(result["subject"], head["id"]);
    // The stop belongs to its own candidate.
    fs::write(w.repo.join("change"), "next").unwrap();
    w.git(&["commit", "-am", "Change more"]);
    w.slop(&["candidate", "freeze"]);
    assert_eq!(w.slop(&other)["first_stop"], Value::Null);
}

#[test]
fn a_stopped_review_leaves_no_reviewer_and_no_copy() {
    use rustix::process::{Pid, Signal, kill_process, test_kill_process_group};
    use std::{os::unix::process::CommandExt, process::Child, time::Duration};
    fn until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..1000 {
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("timed out: {what}");
    }
    // A review whose reviewer waits, with its process group and its copy.
    fn start(w: &World) -> (Child, Pid, PathBuf) {
        let ready = w.home.join("ready");
        let _ = fs::remove_file(&ready);
        script(
            &w.home.join("bin/codex"),
            "cat >/dev/null\necho \"$$ $PWD\" > \"$HOME/new\"\nmv \"$HOME/new\" \"$HOME/ready\"\nsleep 300",
        );
        let mut run = w.cmd(binary());
        run.arg("--json").args(DIFF);
        run.stdout(std::process::Stdio::piped());
        let child = run.spawn().unwrap();
        let record = || state::load::<Value>(&w.dir.join("review-run.json")).ok();
        until("reviewer start", || {
            ready.exists() && record().is_some_and(|r| r["reviewer"].is_array())
        });
        let text = fs::read_to_string(&ready).unwrap();
        let (pid, copy) = text.trim().split_once(' ').unwrap();
        let group = Pid::from_raw(pid.parse().unwrap()).unwrap();
        assert!(Path::new(copy).join("change").exists());
        (child, group, copy.into())
    }
    let running = |group| test_kill_process_group(group).is_ok();
    let kill = |child: &Child, signal| kill_process(Pid::from_child(child), signal).unwrap();
    let [w, other] = [World::new(""), World::new("")];
    for w in [&w, &other] {
        w.slop(&["candidate", "freeze"]);
    }
    let (other_review, other_group, other_copy) = start(&other);
    let record = w.dir.join("review-run.json");

    for signal in [Signal::INT, Signal::TERM] {
        let (review, group, copy) = start(&w);
        kill(&review, signal);
        let out = review.wait_with_output().unwrap();
        let reply = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(reply.contains("cause=interrupted"), "{signal:?} {reply}");
        assert!(!running(group), "{signal:?}");
        assert!(!copy.exists(), "{signal:?}");
        assert!(!record.exists(), "{signal:?}");
    }

    let (mut review, group, copy) = start(&w);
    kill(&review, Signal::KILL);
    review.wait().unwrap();
    assert!(running(group) && copy.exists());
    script(
        &w.home.join("bin/codex"),
        &format!(
            "cat > \"$HOME/prompt\"\nmkdir -p \"$CARGO_TARGET_DIR/cache/in\" || exit 1\nchmod 500 \"$CARGO_TARGET_DIR/cache\"\necho \"$CARGO_TARGET_DIR\" > \"$HOME/built\"\n{CODEX}\necho '{{\"passed\":true}}'"
        ),
    );
    w.slop(DIFF);
    until("old reviewer end", || !running(group));
    assert!(!copy.exists() && !record.exists());
    // A build of the reviewer goes with its copy.
    let built = fs::read_to_string(w.home.join("built")).unwrap();
    let built = Path::new(built.trim());
    assert!(!built.exists());
    let place = format!("inside {}.", built.parent().unwrap().display());
    let prompt = fs::read_to_string(w.home.join("prompt")).unwrap();
    assert!(prompt.contains(&place), "{prompt}");
    for told in [
        "You have 30 minutes. At ",
        "finished programs that the request names and build nothing",
        "End each test that you start after 5 minutes",
    ] {
        assert!(prompt.contains(told), "{told}: {prompt}");
    }

    // Only the recorded process and a real folder in the temporary folder may go.
    let keep = w.home.join("keep");
    fs::create_dir(&keep).unwrap();
    let link = tempfile::tempdir().unwrap();
    let link = link.path().with_extension("link");
    std::os::unix::fs::symlink(&keep, &link).unwrap();
    let mut foreign = Command::new("sleep")
        .arg("300")
        .process_group(0)
        .spawn()
        .unwrap();
    for dir in [&keep, &link] {
        let old = json!({"dir":dir,"reviewer":[foreign.id(),"Thu Jan  1 00:00:00 1970"]});
        state::save(&record, &old).unwrap();
        let out = w.cmd(binary()).arg("--json").args(DIFF).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(said.contains(&dir.display().to_string()), "{said}");
        assert!(keep.is_dir() && dir.symlink_metadata().is_ok());
        assert!(foreign.try_wait().unwrap().is_none());
        assert!(!record.exists());
    }
    foreign.kill().unwrap();
    foreign.wait().unwrap();
    fs::remove_file(link).unwrap();

    assert!(running(other_group) && other_copy.exists());
    kill(&other_review, Signal::TERM);
    other_review.wait_with_output().unwrap();
    assert!(!running(other_group) && !other_copy.exists());
}

#[test]
fn directory_session_runs_explain_plan_and_end_review() {
    let w = World::new("");
    let folder = w.home.join("plain-session");
    let cfg = folder.join(".slopmeister-config");
    fs::create_dir_all(&cfg).unwrap();
    fs::set_permissions(&cfg, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(folder.join(".claude")).unwrap();
    let access = folder.join(".claude/access-settings.json");
    fs::write(
        &access,
        r#"{"permissions":{"deny":["Bash(test-denied *)"]}}"#,
    )
    .unwrap();
    fs::set_permissions(&access, fs::Permissions::from_mode(0o600)).unwrap();
    let notes = folder.join("demo-NOTES.md");
    fs::write(&notes, "").unwrap();
    fs::set_permissions(&notes, fs::Permissions::from_mode(0o600)).unwrap();
    let prompt = folder.join("prompt.md");
    fs::write(&prompt, "Review this planning memo.").unwrap();
    fs::set_permissions(&prompt, fs::Permissions::from_mode(0o600)).unwrap();

    // Reuse the pinned profile and release from World in a non-Git directory session.
    fs::copy(w.dir.join("spine.lock.toml"), cfg.join("spine.lock.toml")).unwrap();
    fs::set_permissions(
        cfg.join("spine.lock.toml"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let repo_state: Value = state::load(&w.dir.join("state.json")).unwrap();
    let dir_state = json!({
        "version": 3,
        "worktree": folder,
        "task": "demo",
        "plot": "code",
        "directory": true,
        "run": "worker",
        "environment": "local",
        "release": repo_state["release"],
        "spine_digest": repo_state["spine_digest"],
        "commit": "-",
        "shipping": "deny",
        "roots": ["AGENTS.md"],
        "allocation": null
    });
    state::save(&cfg.join("state.json"), &dir_state).unwrap();

    let run = |args: &[&str]| {
        let out = w
            .cmd(binary())
            .current_dir(&folder)
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        (out.status.code(), reply)
    };

    let (code, explain) = run(&["spine", "explain"]);
    assert_eq!(code, Some(0), "{explain}");
    assert_eq!(explain["result"]["plot"], "code");

    let (code, plan) = run(&[
        "review",
        "run",
        "--mode",
        "plan",
        "--prompt-file",
        prompt.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{plan}");
    assert_eq!(plan["result"]["mode"], "plan");
    assert_eq!(plan["result"]["reviewer_passed"], true);
    assert!(plan["result"].get("head").is_none());

    let (code, end) = run(&[
        "review",
        "run",
        "--mode",
        "end",
        "--direction",
        "codex-to-agy",
        "--prompt-file",
        prompt.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{end}");
    assert_eq!(end["result"]["mode"], "end");
    assert_eq!(end["result"]["tool"], "agy");
    assert_eq!(end["result"]["reviewer_passed"], true);
    assert!(end["result"].get("head").is_none());

    let (code, end_claude) = run(&[
        "review",
        "run",
        "--mode",
        "end",
        "--prompt-file",
        prompt.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{end_claude}");
    assert_eq!(end_claude["result"]["mode"], "end");
    assert_eq!(end_claude["result"]["tool"], "claude");
    assert_eq!(end_claude["result"]["reviewer_passed"], true);
    assert!(end_claude["result"].get("head").is_none());
    fs::remove_file(cfg.join("stages.json")).unwrap();

    // A ## Plan section in directory notes is included as the plan subject, and notes that others can write are repaired.
    fs::write(&notes, "# Demo\n\n## Plan\nDirectory plan body.\n").unwrap();
    let (code, plan_with_section) = run(&[
        "review",
        "run",
        "--mode",
        "plan",
        "--prompt-file",
        prompt.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{plan_with_section}");
    assert_ne!(
        plan_with_section["result"]["subject"],
        plan["result"]["subject"]
    );
    // The heading counts on line 1 and with CRLF line ends, and gives the same plan.
    for text in [
        "## Plan\nDirectory plan body.\n",
        "# Demo\r\n\r\n## Plan\r\nDirectory plan body.\r\n",
    ] {
        fs::write(&notes, text).unwrap();
        fs::remove_file(cfg.join("stages.json")).unwrap();
        let (code, same) = run(&[
            "review",
            "run",
            "--mode",
            "plan",
            "--prompt-file",
            prompt.to_str().unwrap(),
        ]);
        assert_eq!(code, Some(0), "{same}");
        assert_eq!(
            same["result"]["subject"], plan_with_section["result"]["subject"],
            "{text:?}"
        );
    }
    fs::set_permissions(&notes, fs::Permissions::from_mode(0o664)).unwrap();
    let (code, repaired) = run(&[
        "review",
        "run",
        "--mode",
        "plan",
        "--prompt-file",
        prompt.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{repaired}");
    let mode = fs::metadata(&notes).unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o644);
    fs::set_permissions(&notes, fs::Permissions::from_mode(0o600)).unwrap();

    // Git-dependent commands still refuse cleanly in a directory session.
    let (code, cand_err) = run(&[
        "review",
        "run",
        "--mode",
        "end",
        "--candidate",
        "abc",
        "--prompt-file",
        prompt.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{cand_err}");
    assert!(
        cand_err["error"]
            .as_str()
            .unwrap()
            .contains("Git candidate"),
        "{cand_err}"
    );
    let (code, diff_err) = run(&[
        "review",
        "run",
        "--mode",
        "diff",
        "--prompt-file",
        prompt.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{diff_err}");
    assert!(
        diff_err["error"]
            .as_str()
            .unwrap()
            .contains("Git repository"),
        "{diff_err}"
    );
    let (code, sec_err) = run(&[
        "review",
        "run",
        "--mode",
        "security",
        "--prompt-file",
        prompt.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{sec_err}");
    assert!(
        sec_err["error"]
            .as_str()
            .unwrap()
            .contains("Git repository"),
        "{sec_err}"
    );
    for git_cmd in [
        &["candidate", "freeze"][..],
        &["candidate", "status"][..],
        &["spine", "gate"][..],
        &["deliver", "--check"][..],
    ] {
        let (code, err) = run(git_cmd);
        assert_eq!(code, Some(1), "{git_cmd:?}: {err}");
        assert!(
            err["error"].as_str().unwrap().contains("Git repository"),
            "{git_cmd:?}: {err}"
        );
    }

    // A reviewer that only changes file permissions in a directory session is also rejected.
    script(
        &w.home.join("bin/agy"),
        &format!(
            r#"cat >/dev/null
chmod 644 demo-NOTES.md
{AGY}"#
        ),
    );
    let (code, chmod_tampered) = run(&[
        "review",
        "run",
        "--mode",
        "end",
        "--direction",
        "codex-to-agy",
        "--prompt-file",
        prompt.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{chmod_tampered}");
    assert!(
        chmod_tampered["error"]
            .as_str()
            .unwrap()
            .contains("cause=subject_changed"),
        "{chmod_tampered}"
    );
    fs::set_permissions(&notes, fs::Permissions::from_mode(0o600)).unwrap();

    // A reviewer that edits a file inside the directory session is rejected with subject_changed.
    script(
        &w.home.join("bin/agy"),
        &format!(
            r#"cat >/dev/null
echo tampered >> demo-NOTES.md
{AGY}"#
        ),
    );
    let (code, tampered) = run(&[
        "review",
        "run",
        "--mode",
        "end",
        "--direction",
        "codex-to-agy",
        "--prompt-file",
        prompt.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{tampered}");
    assert!(
        tampered["error"]
            .as_str()
            .unwrap()
            .contains("cause=subject_changed"),
        "{tampered}"
    );

    // An unreadable file in the directory session reports the failing path in its I/O error.
    if rustix::process::getuid().as_raw() != 0 {
        let unreadable = folder.join("unreadable.txt");
        fs::write(&unreadable, "blocked").unwrap();
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        let (code, io_err) = run(&[
            "review",
            "run",
            "--mode",
            "end",
            "--direction",
            "codex-to-agy",
            "--prompt-file",
            prompt.to_str().unwrap(),
        ]);
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o600)).unwrap();
        fs::remove_file(&unreadable).unwrap();
        assert_eq!(code, Some(1), "{io_err}");
        assert!(
            io_err["error"].as_str().unwrap().contains("unreadable.txt"),
            "{io_err}"
        );
    }
}

#[test]
fn git_session_refuses_missing_required_launch_fields() {
    let w = World::new("");
    let state_path = w.dir.join("state.json");
    let original: Value = state::load(&state_path).unwrap();
    for missing in ["baseline", "ship_target", "roots"] {
        let mut edited = original.clone();
        edited.as_object_mut().unwrap().remove(missing);
        state::save(&state_path, &edited).unwrap();
        w.fails(&["spine", "explain"], "invalid session state");
    }
}

#[test]
fn directory_session_readonly_codex_skips_git_repo_check() {
    let w = World::new("[profile.default]\nsupport.tool='codex'");
    let folder = w.home.join("codex-dir-session");
    let cfg = folder.join(".slopmeister-config");
    fs::create_dir_all(&cfg).unwrap();
    fs::set_permissions(&cfg, fs::Permissions::from_mode(0o700)).unwrap();
    fs::copy(w.dir.join("spine.lock.toml"), cfg.join("spine.lock.toml")).unwrap();
    fs::set_permissions(
        cfg.join("spine.lock.toml"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let prompt = folder.join("prompt.md");
    fs::write(&prompt, "Review this memo.").unwrap();
    fs::set_permissions(&prompt, fs::Permissions::from_mode(0o600)).unwrap();
    let repo_state: Value = state::load(&w.dir.join("state.json")).unwrap();
    let dir_state = json!({
        "version": 3,
        "worktree": folder,
        "task": "demo",
        "plot": "code",
        "directory": true,
        "run": "worker",
        "environment": "local",
        "release": repo_state["release"],
        "spine_digest": repo_state["spine_digest"],
        "commit": "-",
        "shipping": "deny",
        "roots": ["AGENTS.md"],
        "allocation": null
    });
    state::save(&cfg.join("state.json"), &dir_state).unwrap();

    let codex_bin = w.home.join("bin/codex");
    let stub = fs::read_to_string(&codex_bin).unwrap();
    script(
        &codex_bin,
        &format!("printf '%s' \"$*\" > \"$HOME/codex-args\"\n{stub}"),
    );
    let config = w.home.join(".config/slop/config.toml");
    for (mode, expect_skip) in [("ask-first", true), ("full", false)] {
        fs::write(&config, format!("permissions.codex.code.mode='{mode}'\n")).unwrap();
        fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
        let out = w
            .cmd(binary())
            .current_dir(&folder)
            .arg("--json")
            .args([
                "review",
                "run",
                "--mode",
                "plan",
                "--prompt-file",
                prompt.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        let args = fs::read_to_string(w.home.join("codex-args")).unwrap();
        assert_eq!(
            args.contains("--skip-git-repo-check"),
            expect_skip,
            "{args}"
        );
        assert_eq!(args.contains("--sandbox read-only"), expect_skip, "{args}");
        assert_eq!(
            args.contains("--dangerously-bypass-approvals-and-sandbox"),
            !expect_skip,
            "{args}"
        );
    }
}

/// Both reviewers note each start and keep what they were given.
fn counting() -> (World, impl Fn() -> String) {
    let w = World::new("");
    let free = json!({"passed":true,"scenarios":[{"id":"free_test","status":"STATUS"}]});
    let codex = format!("{CODEX}\necho '{free}' | sed \"s/STATUS/$(cat \"$HOME/free\")/\"");
    let claude = claude("claude-opus-5-6", json!({"passed":true}));
    for (tool, reply) in [("codex", codex), ("claude", claude)] {
        let note = r#"cat > "$HOME/input"
cp .git/repair.diff "$HOME/repair" 2>/dev/null || :
test ! -e "$HOME/meanwhile" || sh "$HOME/meanwhile"
test ! -e "$HOME/stop" || exit 1"#;
        let text = format!("printf '{tool} ' >> \"$HOME/calls\"\n{note}\n{reply}");
        script(&w.home.join("bin").join(tool), &text);
    }
    fs::write(w.home.join("free"), "pass").unwrap();
    w.slop(&["candidate", "freeze"]);
    let calls = w.home.join("calls");
    (w, move || fs::read_to_string(&calls).unwrap())
}

fn next(w: &World, args: &[&str]) -> String {
    let reply = w.slop(args);
    assert_eq!(reply["started"], false, "{reply}");
    reply["next"].as_str().unwrap().into()
}

#[test]
fn a_review_starts_with_the_effort_option_that_codex_knows() {
    let text = "WARNING: no PATH aliases\nerror: unexpected argument '--effort' found";
    // The option this Codex refuses, its answer, the starts and the failure.
    for (refused, answer, starts, fails) in [
        ("--effort high", text, 2, None),
        ("model_reasoning_effort=", "error: unknown setting", 1, None),
        (
            "exec",
            "error: unexpected argument 'exec' found",
            1,
            Some("cause=command_failed"),
        ),
        ("effort", text, 2, Some("cause=command_failed")),
    ] {
        let (w, calls) = counting();
        let tool = w.home.join("bin/codex");
        let known = fs::read_to_string(&tool).unwrap();
        let check = format!(
            "case \"$*\" in *\"{refused}\"*) printf 'codex ' >> \"$HOME/calls\"; echo \"{answer}\" >&2; exit 2 ;; esac\ncase \"$*\" in *\"--effort high\"*|*\"model_reasoning_effort='high'\"*) ;; *) exit 3 ;; esac\n"
        );
        fs::write(
            &tool,
            known.replacen("set -eu\n", &format!("set -eu\n{check}"), 1),
        )
        .unwrap();
        match fails {
            None => drop(w.slop(DIFF)),
            Some(cause) => w.fails(DIFF, cause),
        }
        assert_eq!(calls(), "codex ".repeat(starts), "{refused}");
        let cost = fs::read_to_string(w.home.join(".local/state/slop/cost.jsonl")).unwrap();
        assert_eq!(cost.lines().count(), 1, "{cost}");
    }
}

#[test]
fn each_stage_gets_two_reviews_and_the_second_sees_the_repair() {
    let (w, calls) = counting();
    let repair = w.home.join("repair");
    // Neither a failed review nor one that could not run the product counts.
    fs::write(w.home.join("stop"), "").unwrap();
    for args in [PLAN, DIFF, END] {
        w.fails(args, "cause=command_failed");
    }
    fs::remove_file(w.home.join("stop")).unwrap();
    for status in ["could_not_run", "not_run", "setup_failed", "pass"] {
        fs::write(w.home.join("free"), status).unwrap();
        assert_eq!(w.slop(DIFF)["scenarios"][0]["status"], status);
    }
    w.slop(PLAN);
    w.slop(END);
    assert!(!repair.exists());
    fs::write(w.repo.join("change"), "two").unwrap();
    w.git(&["commit", "-am", "Repair"]);
    w.slop(&["candidate", "freeze"]);
    w.slop(PLAN);
    for (args, prompt) in [(DIFF, "Check change"), (END, "Final check")] {
        w.slop(args);
        let text = fs::read_to_string(&repair).unwrap();
        assert!(
            text.contains("\n-one\n") && text.contains("\n+two\n"),
            "{text}"
        );
        assert_eq!(text.matches("diff --git").count(), 1, "{text}");
        let input = fs::read_to_string(w.home.join("input")).unwrap();
        assert!(input.contains(".git/repair.diff") && input.contains(prompt));
        assert!(input.contains("not the full test suite"), "{input}");
        fs::remove_file(&repair).unwrap();
    }
    let used = calls();
    for args in [PLAN, DIFF, END] {
        let next = next(&w, args);
        assert!(next.contains("run the affected tests, list what stays open as known limits"));
        assert!(next.contains("do not ship, mail your manager"));
        assert!(next.contains("needs its own workspace"), "{next}");
    }
    assert_eq!(calls(), used);
}

#[test]
fn a_plan_review_names_what_changed_while_it_ran() {
    let (w, _) = counting();
    let notes = w.repo.join("demo-NOTES.md");
    let plan = fs::read_to_string(&notes).unwrap();
    let during = |text: &str| {
        let text = format!("cd '{}'\n{text}\n", w.repo.display());
        fs::write(w.home.join("meanwhile"), text).unwrap();
        let reply = w.slop(PLAN);
        assert_eq!(reply["reviewer_passed"], true, "{reply}");
        reply["changed"].as_str().unwrap_or_default().to_owned()
    };
    // A changed or unreadable plan gives the findings, but such a review does not count.
    for text in [
        "printf '\\n## Plan\\nOther\\n' > demo-NOTES.md",
        "rm demo-NOTES.md",
    ] {
        let line = during(text);
        assert!(line.contains("ran: the plan"), "{line}");
        assert!(line.contains("does not count"), "{line}");
        fs::write(&notes, &plan).unwrap();
    }
    assert_eq!(during("true"), "");
    let line = during("echo two > change; echo new > added; git commit -qm Work change");
    assert!(line.contains("ran: the commit, files (added)"), "{line}");
    assert!(!line.contains("does not count"), "{line}");
    assert!(next(&w, PLAN).contains("run the affected tests"));
    let cost = fs::read_to_string(w.home.join(".local/state/slop/cost.jsonl")).unwrap();
    assert!(!cost.contains("subject_changed"), "{cost}");
}

#[test]
fn the_words_of_the_operator_allow_exactly_one_more_review() {
    let (w, calls) = counting();
    w.fails(
        &[END, &["--allowed-by", " "]].concat(),
        "words of the operator",
    );
    let words = "Yes, review the repair once more";
    let allowed = [END, &["--allowed-by", words]].concat();
    for args in [&allowed[..], END, END, &allowed] {
        assert_eq!(w.slop(args)["reviewer_passed"], true);
    }
    assert!(next(&w, END).contains("--allowed-by"));
    assert_eq!(calls(), "claude ".repeat(4));
    let stages: Vec<Value> = state::load(&w.dir.join("stages.json")).unwrap();
    let last = stages.last().unwrap();
    assert_eq!(last["name"], "end_review");
    assert_eq!(last["allowed_by"], words);
    assert!(last["last_transition_at"].as_i64() > Some(0));
}

#[test]
fn a_security_check_of_one_finding_stays_outside_the_count() {
    let (w, calls) = counting();
    let check = &["review", "run", "--mode", "security", "--prompt", "Check"];
    for args in [check, check, check, DIFF, END] {
        assert_eq!(w.slop(args)["reviewer_passed"], true);
    }
    assert_eq!(calls(), "codex codex codex codex claude ");
}

#[test]
fn a_merged_pull_request_starts_a_new_count() {
    let (w, calls) = counting();
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["ship_target"]["remote"] = json!("https://github.com/example/demo.git");
    state::save(&path, &launch).unwrap();
    // Without an answer about a merge no reviewer starts.
    let gh = |rows: &str| {
        let rows = rows.replace('Y', "-01-01T00:00:00Z");
        script(&w.home.join("bin/gh"), &format!("echo '{rows}'"));
    };
    gh("[]");
    w.slop(END);
    w.slop(END);
    gh("");
    assert!(next(&w, END).contains("GitHub could not be read"));
    for rows in ["[]", r#"[{"mergedAt":"2001Y"}]"#] {
        gh(rows);
        next(&w, END);
    }
    gh(r#"[{"mergedAt":"2099Y"},{"mergedAt":"2001Y"}]"#);
    assert_eq!(w.slop(END)["reviewer_passed"], true);
    assert_eq!(calls(), "claude claude claude ");
    // A changed record never becomes an option of Git.
    let path = w.dir.join("stages.json");
    let mut stages: Vec<Value> = state::load(&path).unwrap();
    let file = w.home.join("file");
    let last = stages.last_mut().unwrap();
    last["trees"] = json!([format!("--output={}", file.display())]);
    last["last_transition_at"] = json!(4_102_444_800_i64);
    state::save(&path, &stages).unwrap();
    w.slop(END);
    assert!(!file.exists());
}

/// A real local board for the Run of this session.
struct Board(std::process::Child, PathBuf);
impl Drop for Board {
    fn drop(&mut self) {
        let _ = self.0.kill();
        self.0.wait().unwrap();
    }
}
const RUN: &str = "run_abcdef";
const PANE: &str = "term_demo";
impl Board {
    fn start(w: &World) -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let config = w.home.join(".config/slop/board.json");
        fs::write(&config, json!({"actions":true,"port":port}).to_string()).unwrap();
        fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(w.repo.join(".git/info/exclude"), ".slopmeister-tmp/\n").unwrap();
        let tmp = w.repo.join(".slopmeister-tmp");
        fs::create_dir(&tmp).unwrap();
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700)).unwrap();
        let route = json!({"handle":PANE,"run_id":RUN});
        state::save(&tmp.join("comm-route.json"), &route).unwrap();
        let mut server = w
            .cmd(binary())
            .args(["serve", "board", "--local"])
            .spawn()
            .unwrap();
        let socket = w.home.join(".local/state/slopmeister/board/agent.sock");
        let limit = std::time::Duration::from_secs(60);
        slop_testkit::api::wait_for_socket(&socket, limit, || server.try_wait().unwrap().is_none());
        Self(server, socket)
    }
    fn actions(&self) -> Vec<Value> {
        use std::io::{BufRead, Write};
        let mut sock = std::os::unix::net::UnixStream::connect(&self.1).unwrap();
        writeln!(sock, "{}", json!({"op":"list","run":RUN,"environment":""})).unwrap();
        let mut line = String::new();
        std::io::BufReader::new(sock).read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        let rows = reply["questions"].as_array().unwrap().iter();
        rows.map(|q| q["actions"][0].clone()).collect()
    }
    /// Answers a question on the page of the board with a note only.
    fn note(&self, w: &World, number: u8) {
        use std::io::{Read, Write};
        let config = fs::read(w.home.join(".config/slop/board.json")).unwrap();
        let config: Value = serde_json::from_slice(&config).unwrap();
        let host = format!("127.0.0.1:{}", config["port"]);
        let send = |head: &str, body: &str| {
            let mut sock = std::net::TcpStream::connect(&host).unwrap();
            let kind = "application/x-www-form-urlencoded";
            write!(sock, "{head} HTTP/1.1\r\nhost: {host}\r\norigin: http://{host}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
            let mut reply = String::new();
            sock.read_to_string(&mut reply).unwrap();
            reply
        };
        let page = send("GET /api/questions", "");
        let token = page.split("\"token\":\"").nth(1).expect(&page);
        let token = token.split('"').next().unwrap();
        let body = format!("token={token}&note=later");
        let reply = send(&format!("POST /api/answer/{number}"), &body);
        assert!(reply.contains("stored"), "{reply}");
    }
}
/// A command in the terminal of the worker.
fn in_pane(w: &World, args: &[&str]) -> Value {
    let mut cmd = w.cmd(binary());
    let out = cmd
        .env("ORCA_TERMINAL_HANDLE", PANE)
        .arg("--json")
        .args(args);
    serde_json::from_slice(&out.output().unwrap().stdout).unwrap()
}
fn end_verdict(w: &World, passed: bool) {
    let reply = claude("claude-opus-5-6", json!({"passed":passed}));
    let reply = format!("printf 'claude ' >> \"$HOME/calls\"\n{reply}");
    script(
        &w.home.join("bin/claude"),
        &format!("cat >/dev/null\n{reply}"),
    );
}

#[test]
fn a_used_up_stage_that_did_not_pass_asks_once_until_delivery() {
    let w = World::new("");
    w.slop(&["candidate", "freeze"]);
    let board = Board::start(&w);
    end_verdict(&w, false);
    in_pane(&w, END);
    assert_eq!(board.actions(), [Value::Null; 0], "one review is left");
    in_pane(&w, END);
    let asked = board.actions();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0]["kind"], "review");
    assert_eq!(
        asked[0]["target"],
        json!({"task":"demo","stage":"end","used":2})
    );
    // The refused try asks nothing new.
    assert_eq!(in_pane(&w, END)["result"]["started"], false);
    assert_eq!(board.actions(), asked);
    // An answer that the worker has not taken yet stays, and the next question still reaches the board.
    board.note(&w, 1);
    let words = ["--allowed-by", "The operator allows one more"];
    let next = in_pane(&w, &[END, &words].concat());
    let line = next["result"]["one_more_review"].as_str().unwrap();
    assert!(line.starts_with("Board question 2 "), "{line}");
    assert_eq!(board.actions().len(), 2);
    w.slop(&["spine", "gate"]);
    let shipped = in_pane(&w, DELIVER);
    assert_eq!(shipped["ok"], true);
    assert_eq!(shipped["result"]["one_more_review"], Value::Null);
    assert_eq!(board.actions(), asked, "delivery takes back the open one");
}

#[test]
fn a_used_up_stage_that_passed_asks_nothing() {
    let w = World::new("");
    w.slop(&["candidate", "freeze"]);
    let board = Board::start(&w);
    end_verdict(&w, false);
    in_pane(&w, END);
    end_verdict(&w, true);
    in_pane(&w, END);
    assert_eq!(in_pane(&w, END)["result"]["started"], false);
    assert_eq!(board.actions(), [Value::Null; 0]);
}

#[test]
fn a_press_on_the_board_allows_one_review_only() {
    let (w, calls) = counting();
    let press = |n: u8| format!("Board question {n}, pressed on the mac");
    w.slop(END);
    w.slop(END);
    w.slop(&[END, &["--allowed-by", &press(7)]].concat());
    for repeated in [press(7), "board question 7, once more".into()] {
        w.fails(
            &[END, &["--allowed-by", &repeated]].concat(),
            "already used",
        );
    }
    // The number belongs to the task, so it opens no other stage.
    w.fails(
        &[DIFF, &["--allowed-by", &press(7)]].concat(),
        "already used",
    );
    w.slop(&[END, &["--allowed-by", &press(77)]].concat());
    assert_eq!(calls(), "claude ".repeat(4));
}

/// The board can be stopped or older than this question. The review stands and the worker sees one line.
#[test]
fn a_board_that_takes_no_question_leaves_the_review_and_the_delivery_alone() {
    let (w, calls) = counting();
    end_verdict(&w, false);
    let board = Board::start(&w);
    let socket = board.1.clone();
    drop(board);
    in_pane(&w, END);
    let review = |why: &str| {
        let reply = in_pane(&w, END);
        assert_eq!(reply["result"]["reviewer_passed"], false, "{why}: {reply}");
        let line = reply["result"]["one_more_review"].as_str();
        let line = line.unwrap_or_else(|| panic!("{why}: {reply}"));
        assert!(line.contains("board did not take") && !line.contains('\n'));
    };
    review("stopped");
    w.forget();
    in_pane(&w, END);
    fs::remove_file(&socket).unwrap();
    let old = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        for stream in old.incoming() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            let mut reader = std::io::BufReader::new(&stream);
            reader.read_line(&mut line).unwrap();
            let _ = writeln!(stream, r#"{{"error":"board refused the request"}}"#);
        }
    });
    review("older");
    // The same board refuses the withdrawal. The delivery goes on and starts no review.
    w.slop(&["spine", "gate"]);
    let before = calls();
    let shipped = in_pane(&w, DELIVER);
    assert_eq!(shipped["result"]["pushed"], true, "{shipped}");
    assert_eq!(calls(), before);
}
