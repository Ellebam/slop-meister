mod pickup;
mod reviews;
use super::*;

#[test]
fn high_floors_require_benchmark_security_review_and_proof() {
    let w = World::new(
        "benchmark={command=['true'],timeout_s=2}\nmutation={command=['test','-f','change'],timeout_s=2}\n[profile.default]\nsecurity='high'\nperformance='high'\nstability='high'\nend_reviewer.tool='same'",
    );
    assert_eq!(w.slop(&["spine", "explain"])["end_review"], "same_tool");
    script(
        &w.home.join("bin/codex"),
        r#"case "$*" in
    *gpt-6.3-astra*) model=gpt-6.3-astra ;;
    *gpt-6.2-sol*) model=gpt-6.2-sol ;;
    *) exit 2 ;;
esac
printf 'OpenAI Codex v0.177.1\n--------\nworkdir: .\nmodel: %s\nreasoning effort: high\n--------\n' "$model" >&2
echo '{"passed":true,"score":8,"security_lens":"clean","acceptance":"proved","findings":[],"guide_findings":[],"scenarios":[{"id":"read","status":"pass","reason":"Read change"},{"id":"extra","status":"pass","reason":"Checked encoding"}]}' "#,
    );
    w.slop(&["candidate", "freeze"]);
    assert_eq!(w.slop(&["spine", "gate"])["depth"], "mutation");
    w.fails(DIFF, "bench.json");
    w.slop(&["spine", "bench"]);
    w.slop(DIFF);
    w.fails(DELIVER, "security");
    w.slop(&["review", "run", "--mode", "security", "--prompt", "Check"]);
    w.fails(DELIVER, "tester.json");
    w.absent();
}
#[test]
fn council_and_review_refuse_paid_or_incomplete_runs() {
    let w = World::new("");
    let args = ["review", "council", "--prompt-file", "demo-NOTES.md"];
    script(
        &w.home.join("bin/codex"),
        &[
            CODEX,
            r#"echo '{"passed":true,"score":8,
        "reason":"Works offline","findings":[{"message":"Guide complete","raw":"discard"}],
        "scenarios":[{"id":"offline","status":"passed","reason":"token=discard"}]}'"#,
        ]
        .join("\n"),
    );
    let result = w.slop(&args);
    assert_eq!(result["agy"]["score"], 8);
    let grade = &result["codex"];
    assert_eq!(grade["reason"], "Works offline");
    assert_eq!(grade["findings"][0]["message"], "Guide complete");
    assert_eq!(grade["scenarios"][0]["status"], "passed");
    assert!(!grade.to_string().contains("discard"));
    let path = w.home.join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, r#"{"useG1Credits":true}"#).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    w.fails(&args, "paid credits");
    script(&w.home.join("bin/codex"), "echo '{}' ");
    w.fails(PLAN, "missing review");
    script(&w.home.join("bin/codex"), "head -c 1100000 /dev/zero");
    w.fails(PLAN, "output");
    assert!(!w.dir.join("reviews.json").exists());
}

#[test]
fn protected_branches_changed_remote_and_config_refuse_push() {
    let w = World::new("[profile.default.end_reviewer]\nenabled=false");
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    let path = w.dir.join("state.json");
    let original: Value = state::load(&path).unwrap();
    for (field, val, reason) in [
        ("push", "main", "main"),
        ("remote", "other", "single remote"),
        ("branch", "other", "current branch"),
    ] {
        let mut edited = original.clone();
        edited["ship_target"][field] = json!(val);
        state::save(&path, &edited).unwrap();
        w.fails(DELIVER, reason);
    }
    state::save(&path, &original).unwrap();
    fs::write(w.repo.join("AGENTS.md"), "changed").unwrap();
    w.git(&["add", "AGENTS.md"]);
    w.git(&["commit", "-m", "Change configuration"]);
    w.fails(DELIVER, "delivered configuration");
    w.absent();
}

#[test]
fn interrupted_and_foreign_session_state_fails_closed() {
    let w = World::new("");
    let lock = w.dir.join("spine.lock.toml");
    let bytes = fs::read(&lock).unwrap();
    fs::write(&lock, "schema=1").unwrap();
    w.fails(PLAN, "digest changed");
    fs::write(&lock, bytes).unwrap();
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o644)).unwrap();
    w.fails(PLAN, "unsafe file");
}

#[test]
fn github_rechecks_workspace_between_branch_and_pr() {
    let w = World::new("[profile.default.end_reviewer]\nenabled=false");
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["ship_target"]["remote"] = json!("https://github.com/example/demo.git");
    state::save(&path, &launch).unwrap();
    script(
        &w.home.join("bin/git"),
        r#"case "$1" in
remote) echo https://github.com/example/demo.git ;;
push) /usr/bin/git "$@" && touch "$HOME/blocked" ;;
*) exec /usr/bin/git "$@" ;;
esac"#,
    );
    script(
        &w.home.join("bin/gh"),
        r#"case "$1 $2" in
"repo view") echo '{"nameWithOwner":"example/demo","defaultBranchRef":{"name":"main"}}' ;;
"pr list") if test -f "$HOME/pr"; then
printf '[{"number":1,"state":"OPEN","url":"https://github.com/example/demo/pull/1","headRefOid":"%s","headRefName":"feature","baseRefName":"main","headRepository":{"nameWithOwner":"example/demo"},"title":"Test","body":"Independent review: N/A - disabled\\n\\nEnd review is disabled."}]' "$(git rev-parse HEAD)"
else echo '[]'; fi ;;
"pr create") echo write >> "$HOME/pr" ;;
"pr view") echo '{"mergeable":"MERGEABLE"}' ;;
*) exit 1 ;;
esac"#,
    );
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    let path = w.home.join("body");
    fs::write(&path, "No review").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let args = [
        "deliver",
        "--title",
        "Test",
        "--body-file",
        path.to_str().unwrap(),
    ];
    w.fails(&args, "independent review");
    w.absent();
    fs::write(&path, "Independent review: N/A - disabled").unwrap();
    w.fails(&args, "workspace check failed");
    assert!(!w.home.join("pr").exists());
    fs::remove_file(w.home.join("blocked")).unwrap();
    assert_eq!(w.slop(&args)["pr_action"], "created");
    assert_eq!(w.slop(&args)["pr_action"], "unchanged");
    assert_eq!(fs::read_to_string(w.home.join("pr")).unwrap(), "write\n");
}

#[test]
fn reset_only_for_a_reviewed_commit_without_origin_head() {
    for uncommitted in [false, true] {
        let w = World::new("");
        w.git(&["remote", "set-head", "origin", "-d"]);
        if uncommitted {
            fs::write(w.repo.join("change"), "not committed").unwrap();
        } else {
            w.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        }
        let replace = ["review", "replace", "--mode", "diff"];
        w.slop(PLAN);
        w.slop(&["candidate", "freeze"]);
        assert_eq!(w.slop(DIFF)["round"], 1);
        w.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        assert_eq!(w.slop(REPLACE)["next_round"], 2);
        assert_eq!(w.slop(&replace)["next_round"], 2);
        assert_eq!(w.slop(DIFF)["round"], 2);
        w.fails(&replace, "round limit");
    }
}

#[test]
fn reset_only_when_default_contains_reviewed_head() {
    let w = World::new("");
    w.slop(&["candidate", "freeze"]);
    w.slop(DIFF);
    w.slop(&["review", "replace", "--mode", "diff"]);
    assert_eq!(w.slop(DIFF)["round"], 2);
    let args = ["review", "replace", "--mode", "diff"];
    w.fails(&args, "round limit");
    w.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    w.slop(&args);
    w.git(&["commit", "--allow-empty", "-m", "Follow up"]);
    w.slop(&["candidate", "freeze"]);
    assert_eq!(w.slop(DIFF)["round"], 1);
    assert_eq!(w.slop(&args)["next_round"], 2);
    assert_eq!(w.slop(&args)["next_round"], 2);
}

#[test]
fn rejects_mismatched_metadata_and_failed_review() {
    let w = World::new("[profile.default.support]\ntool='claude'");
    let tool = w.home.join("bin/claude");
    w.slop(&["candidate", "freeze"]);
    let mut args = DIFF.to_vec();
    args.extend(["--model", "claude-fable-5-2"]);
    script(
        &tool,
        &claude(
            "claude-opus-5-5",
            json!({"passed":true,"model":"claude-fable-5-2","effort":"high"}),
        ),
    );
    w.fails(&args, "model mismatch");
    script(
        &tool,
        &claude(
            "claude-fable-5-2",
            json!({"passed":false,
        "reason":"Missing case","findings":[{"title":"No retry","raw":"discard"}],
        "scenarios":[{"id":"retry","status":"fail","reason":"Bearer discard"}]}),
        ),
    );
    for _ in 0..2 {
        w.fails(&args, "No retry");
    }
    let history = w.dir.join("reviews.json");
    let failed: Value = state::load(&history).unwrap();
    let verdict = &failed["active"]["diff"];
    assert_eq!(verdict["reason"], "Missing case");
    assert_eq!(verdict["scenarios"][0]["status"], "fail");
    assert!(!failed.to_string().contains("discard"));
    w.fails(DELIVER, "failed diff");
    w.absent();
    w.slop(&["review", "replace", "--mode", "diff"]);
    script(
        &tool,
        &claude(
            "claude-fable-5-2",
            json!({"passed":true,"security_lens":"clean","acceptance":"proved","findings":[],"guide_findings":[],"reasons":["Fixed"],"scenarios":[{"id":"retry","status":"pass","reason":"Fixed"},{"id":"read","status":"pass","reason":"Read change"}]})
                .to_string()
                .into(),
        ),
    );
    let result = w.slop(&args);
    assert_eq!(result["model"], "claude-fable-5-2");
    assert_eq!(result["reasons"][0], "Fixed");
    assert_eq!(result["scenarios"][0]["status"], "pass");
    assert_eq!(w.slop(&args), result);
    let saved: Value = state::load(&history).unwrap();
    assert_eq!(saved["rounds"]["diff"][0], *verdict);
    assert_eq!(saved["active"]["diff"], result);
}

#[test]
fn invalid_receipt_does_not_count_as_successful_workspace_check() {
    let w = World::new("[profile.default.end_reviewer]\nenabled=false");
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    fs::write(w.home.join("foreign"), "").unwrap();
    w.fails(DELIVER, "foreign workspace receipt");
    w.absent();
}

#[test]
fn evidence_survives_overflow_and_replay() {
    let w = World::new("");
    let rows = vec!["checked"; 8];
    let mut report = json!({"model":"gpt-6.2-sol","effort":"high","passed":true,
        "scenarios":rows,"findings":rows,"guide_findings":rows,"reasons":rows,"raw":"hidden"});
    for key in ["scenarios", "guide_findings", "findings", "reasons"] {
        let list = report[key].as_array_mut().unwrap();
        list.push(json!("ninth"));
        list.push(json!(r#"quoted " "#.repeat(5000)));
        list.push(json!(format!("{} password=hidden", "fine ".repeat(150))));
    }
    let tool = w.home.join("bin/codex");
    let emit = |v: &Value| {
        fs::write(w.home.join("reply"), v.to_string()).unwrap();
        script(
            &tool,
            &format!(
                r#"{CODEX}
cat "$HOME/reply""#
            ),
        );
    };
    emit(&report);
    let pass = w.slop(PLAN);
    assert_eq!(pass["code"], 0);
    for key in ["scenarios", "guide_findings", "findings", "reasons"] {
        assert_eq!(pass[key][8], "ninth");
        assert_eq!(pass[key][9], "[REDACTED]");
        assert_eq!(pass["omitted"][key], 1);
    }
    assert_eq!(pass["incomplete_evidence"], true);
    script(&tool, "exit 1");
    assert_eq!(w.slop(PLAN), pass);
    w.slop(REPLACE);
    report["passed"] = json!(false);
    report["scenarios"][8] = json!({"id":"ninth failure","status":"failed"});
    emit(&report);
    w.fails(PLAN, "ninth failure");
    script(&tool, "exit 1");
    w.fails(PLAN, "ninth failure");
    let history = fs::read_to_string(w.dir.join("reviews.json")).unwrap();
    assert!(!history.contains("hidden"));
    assert_eq!(
        serde_json::from_str::<Value>(&history).unwrap()["rounds"]["plan"][0],
        pass
    );
}

#[test]
fn frozen_checkouts_use_only_the_recorded_slot() {
    use std::os::unix::fs::symlink;
    let w = World::new(
        "mutation={command=['sh','-c','pwd > \"$HOME/gate-path\" && grep -qx SLOT=2 .slot.env'],timeout_s=10}\n[profile.default]\nstability='high'\nend_reviewer.tool='agy'",
    );
    fs::write(w.repo.join(".git/info/exclude"), ".slot.env\n").unwrap();
    let slot = w.repo.join(".slot.env");
    fs::write(&slot, "SLOT=2\n").unwrap();
    fs::set_permissions(&slot, fs::Permissions::from_mode(0o600)).unwrap();
    w.slop(&["candidate", "freeze"]);
    let gate = ["spine", "gate"];
    w.fails(&gate, "exit 2");
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["allocation"] = json!(".slot.env");
    state::save(&path, &launch).unwrap();
    assert_eq!(w.slop(&gate)["code"], 0);
    script(
        &w.home.join("bin/agy"),
        &format!(
            r#"pwd > "$HOME/review-path"
grep -qx SLOT=2 .slot.env
{AGY}"#
        ),
    );
    w.slop(&["review", "run", "--mode", "end", "--prompt", "Check slot"]);
    for marker in ["gate-path", "review-path"] {
        let cwd = fs::read_to_string(w.home.join(marker)).unwrap();
        assert!(!Path::new(cwd.trim()).exists());
    }
    fs::write(&slot, vec![b'x'; 65537]).unwrap();
    w.fails(&gate, "unsafe slot allocation");
    fs::remove_file(&slot).unwrap();
    w.fails(&gate, "unsafe slot allocation");
    symlink(w.repo.join("demo-NOTES.md"), &slot).unwrap();
    w.fails(&gate, "unsafe slot allocation");
    fs::remove_file(&slot).unwrap();
    fs::write(&slot, "SLOT=2\n").unwrap();
    fs::set_permissions(&slot, fs::Permissions::from_mode(0o600)).unwrap();
    w.git(&["add", "-f", ".slot.env"]);
    w.git(&["commit", "-m", "Supply a conflicting slot file"]);
    w.slop(&["candidate", "freeze"]);
    w.fails(&gate, "cannot stage slot allocation");
}

#[test]
fn cli_telemetry_controls_the_verdict() {
    let w = World::new("");
    let codex = w.home.join("bin/codex");
    let reply = r#"echo '{"model":"gpt-6.2-sol","effort":"high","passed":true}'"#;
    script(&codex, reply);
    w.fails(PLAN, "missing review telemetry");
    assert!(!w.dir.join("reviews.json").exists());
    w.slop(&["candidate", "freeze"]);
    let end = ["review", "run", "--mode", "end", "--prompt", "Check"];
    let claude = w.home.join("bin/claude");
    let output = json!({"type":"result","subtype":"success","is_error":false,
        "modelUsage":{"claude-opus-5-5":{"outputTokens":42},"helper":{"outputTokens":3}},
        "result":"```json\n{\"passed\":true}\n```"});
    let settings = json!({"type":"control_response","response":{"request_id":"settings",
        "subtype":"success","response":{"applied":{"model":"claude-opus-5-5","effort":"high"}}}});
    script(
        &claude,
        &format!(
            r#"echo '{settings}'
printf '{{"type":"user","text":"'
head -c 1100000 /dev/zero | tr '\000' x
echo '"}}'
printf '%s\n' '{output}'"#
        ),
    );
    assert_eq!(w.slop(&end)["model"], "claude-opus-5-5");
}
