mod reviews;
mod rules;
use super::*;

#[test]
fn high_floors_require_benchmark_and_proof() {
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
echo '{"passed":true}' "#,
    );
    w.slop(&["candidate", "freeze"]);
    assert_eq!(w.slop(&["spine", "gate"])["depth"], "mutation");
    w.fails(DIFF, "bench.json");
    w.slop(&["spine", "bench"]);
    w.slop(DIFF);
    w.fails(DELIVER, "tester.json");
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
fn split_origin_delivers_only_to_saved_push_address() {
    let w = World::new("[profile.default.end_reviewer]\nenabled=false");
    let fork = w.remote.to_str().unwrap();
    let upstream = w.home.join("upstream.git");
    let upstream = upstream.to_str().unwrap();
    w.git(&["clone", "--bare", fork, upstream]);
    let tip = |repo| w.git(&["ls-remote", repo, "refs/heads/feature"]);
    w.git(&["remote", "set-url", "origin", upstream]);
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    let push = |args: &[&str]| w.git(&[&["remote", "set-url", "--push"], args].concat());
    push(&["origin", upstream]);
    w.fails(DELIVER, "origin differs");
    push(&["origin", fork]);
    push(&["--add", "origin", upstream]);
    w.fails(DELIVER, "origin differs");
    push(&["--delete", "origin", upstream]);
    let body = w.home.join("body");
    fs::write(&body, "Text").unwrap();
    fs::set_permissions(&body, fs::Permissions::from_mode(0o600)).unwrap();
    let body = body.to_str().unwrap();
    w.fails(
        &["deliver", "--title", "Test", "--body-file", body],
        "use --push-only",
    );
    w.git(&["-C", fork, "branch", "feature", "main"]);
    w.git(&["-C", fork, "symbolic-ref", "HEAD", "refs/heads/feature"]);
    w.fails(DELIVER, "default branch");
    w.git(&["-C", fork, "symbolic-ref", "HEAD", "refs/heads/main"]);
    w.git(&["-C", fork, "branch", "-D", "feature"]);
    let tree = "main^{tree}";
    let ahead = w.git(&["-C", fork, "commit-tree", "-p", "main", "-m", "Ahead", tree]);
    w.git(&["-C", fork, "update-ref", "refs/heads/main", &ahead]);
    assert_eq!(w.slop(DELIVER)["pushed"], true);
    assert!(tip(fork).starts_with(&w.git(&["rev-parse", "HEAD"])));
    assert_eq!(w.slop(DELIVER)["pushed"], false);
    // The fetch address is not saved, so changing it must not hide a changed rule file.
    w.git(&["remote", "set-url", "origin", "."]);
    fs::write(w.repo.join("AGENTS.md"), "changed").unwrap();
    w.git(&["add", "AGENTS.md"]);
    w.git(&["commit", "-m", "Change configuration"]);
    w.fails(DELIVER, "sync the default branch");
    w.git(&["remote", "set-url", "origin", "alias:"]);
    push(&["--delete", "origin", fork]);
    w.git(&["config", &format!("url.{fork}.pushInsteadOf"), "alias:"]);
    w.git(&["config", &format!("url.{upstream}.insteadOf"), fork]);
    w.fails(DELIVER, "redirect reads");
    // Git reads this address with the settings of a remote that has the same name.
    let named = &format!("file://{fork}");
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["ship_target"]["remote"] = json!(named);
    state::save(&path, &launch).unwrap();
    w.git(&["remote", "set-url", "origin", upstream]);
    push(&["origin", named]);
    w.git(&["config", &format!("remote.{named}.uploadpack"), "false"]);
    w.fails(DELIVER, "redirect reads");
    assert_eq!(tip(upstream), "");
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
    w.fails(PLAN, "unsafe file mode 0644, run chmod 0600");
    w.fails(PLAN, "spine.lock.toml");
}

#[test]
fn github_rechecks_workspace_between_branch_and_pr() {
    for push in [None, Some("feature/x")] {
        github_delivery(push);
    }
}

fn github_delivery(push: Option<&str>) {
    let w = World::new("[profile.default.end_reviewer]\nenabled=false");
    let head = push.unwrap_or("feature");
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["ship_target"]["remote"] = json!("https://github.com/example/demo.git");
    if let Some(push) = push {
        launch["ship_target"]["push"] = json!(push);
    }
    state::save(&path, &launch).unwrap();
    script(
        &w.home.join("bin/git"),
        r#"case "$1" in
remote) echo https://github.com/example/demo.git ;;
push) for ref in "$@"; do :; done; /usr/bin/git push origin "$ref" && touch "$HOME/blocked" ;;
*) exec /usr/bin/git "$@" ;;
esac"#,
    );
    // Like GitHub, this knows the request only under the branch that was pushed.
    script(
        &w.home.join("bin/gh"),
        &r#"for a in "$@"; do case "$a" in --title=*) title=${a#--title=} ;; esac; done
case "$1 $2" in
"repo view") echo '{"nameWithOwner":"example/demo","defaultBranchRef":{"name":"main"}}' ;;
"pr list") if test -f "$HOME/pr" && test "$3 $4" = "--head HEAD_BRANCH"; then
printf '[{"number":1,"state":"OPEN","url":"https://github.com/example/demo/pull/1","headRefOid":"%s","headRefName":"HEAD_BRANCH","baseRefName":"main","headRepository":{"nameWithOwner":"example/demo"},"title":"%s","body":"No review"}]' "$(git rev-parse HEAD)" "$(cat "$HOME/title")"
else echo '[]'; fi ;;
"pr create") test "$3 $4" = "--head HEAD_BRANCH" || exit 1; echo "$title" > "$HOME/title"; echo create >> "$HOME/pr" ;;
"pr edit") test "$3" = 1 || exit 1; echo "$title" > "$HOME/title"; echo edit >> "$HOME/pr" ;;
"pr view") echo '{"mergeable":"MERGEABLE"}' ;;
*) exit 1 ;;
esac"#
        .replace("HEAD_BRANCH", head),
    );
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    let path = w.home.join("body");
    fs::write(&path, "No review").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let deliver = |title| {
        [
            "deliver",
            "--title",
            title,
            "--body-file",
            path.to_str().unwrap(),
        ]
    };
    w.fails(&deliver(" "), "empty PR title");
    w.fails(&deliver("Test"), "workspace check failed");
    assert!(!w.home.join("pr").exists());
    fs::remove_file(w.home.join("blocked")).unwrap();
    assert_eq!(w.slop(&deliver("Test"))["pr_action"], "created");
    assert_eq!(w.slop(&deliver("Test"))["pr_action"], "unchanged");
    assert_eq!(w.slop(&deliver("New title"))["pr_action"], "updated");
    assert_eq!(
        fs::read_to_string(w.home.join("pr")).unwrap(),
        "create\nedit\n"
    );
    let remote = w.remote.to_str().unwrap();
    let sent = w.git(&["ls-remote", remote, "refs/heads/feature*"]);
    assert_eq!(
        sent,
        format!("{}\trefs/heads/{head}", w.git(&["rev-parse", "HEAD"]))
    );
}

#[test]
fn rejects_mismatched_metadata_but_reports_advice() {
    let w = World::new("[profile.default.support]\ntool='claude'");
    let tool = w.home.join("bin/claude");
    w.slop(&["candidate", "freeze"]);
    let mut args = DIFF.to_vec();
    args.extend(["--model", "claude-fable-5-2"]);
    script(
        &tool,
        &claude(
            "claude-opus-5-6",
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
    let verdict = w.slop(&args);
    assert_eq!(verdict["tests"], "failed");
    assert_eq!(verdict["reviewer_passed"], false);
    assert_eq!(verdict["reason"], "Missing case");
    assert_eq!(verdict["scenarios"][0]["status"], "fail");
    assert!(!verdict.to_string().contains("discard"));
    w.slop(&["spine", "gate"]);
    let report = w.slop(DELIVER);
    assert_eq!(report["pushed"], true);
    assert_eq!(report["review"], "advisory review ran");
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    assert_eq!(w.slop(&["deliver", "--check"])["review"], "not recorded");
    script(
        &tool,
        &claude(
            "claude-fable-5-2",
            json!({"passed":true,"reasons":["Fixed"],"scenarios":[{"id":"retry","status":"pass"}]})
                .to_string()
                .into(),
        ),
    );
    let result = w.slop(&args);
    assert_eq!(result["model"], "claude-fable-5-2");
    assert_eq!(result["tests"], "passed");
    assert_eq!(result["reasons"][0], "Fixed");
    assert_eq!(result["scenarios"][0]["status"], "pass");
    assert_eq!(w.slop(&args), result);
    script(
        &tool,
        &claude(
            "claude-fable-5-2",
            json!({"passed":true,"scenarios":[{"id":"retry","status":"could_not_run"}]}),
        ),
    );
    let unrun = w.slop(&args);
    assert_eq!(unrun["tests"], "not run");
    assert_ne!(unrun["passed"], true);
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
fn evidence_survives_overflow_without_replay() {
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
    assert_eq!(pass["tests"], "incomplete");
    for key in ["scenarios", "guide_findings", "findings", "reasons"] {
        assert_eq!(pass[key][8], "ninth");
        assert_eq!(
            pass[key][9],
            format!("{}password=[REDACTED]", "fine ".repeat(150))
        );
        assert_eq!(pass["omitted"][key], 1);
    }
    assert_eq!(pass["incomplete_evidence"], true);
    script(&tool, "exit 1");
    w.fails(PLAN, "reviewer command failed");
    report["passed"] = json!(false);
    report["scenarios"][8] = json!({"id":"ninth failure","status":"failed"});
    emit(&report);
    let fail = w.slop(PLAN);
    assert_eq!(fail["scenarios"][8]["id"], "ninth failure");
    assert!(!fail.to_string().contains("hidden"));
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
    let failed: Value = state::load(&w.dir.join("gate.json")).unwrap();
    assert_ne!(failed["code"], 0);
    w.fails(DELIVER, "failed gate");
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
fn gate_setup_is_checked_when_the_slot_file_is_ignored() {
    let w = World::new(
        "mutation={setup=['sh','-c','. \"$HOME/setup\"'],command=['sh','-c','grep -qx SLOT=2 .slot.env && echo ran >> \"$HOME/ran\"'],timeout_s=10}\n[profile.default]\nstability='high'",
    );
    // The launcher hides the slot file in the workspace, but copies see only `.gitignore`.
    fs::write(w.repo.join(".git/info/exclude"), ".slot.env\n").unwrap();
    let slot = w.repo.join(".slot.env");
    fs::write(&slot, "SLOT=2\n").unwrap();
    fs::set_permissions(&slot, fs::Permissions::from_mode(0o600)).unwrap();
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["allocation"] = json!(".slot.env");
    state::save(&path, &launch).unwrap();
    let (setup, ran) = (w.home.join("setup"), w.home.join("ran"));
    let gate = ["spine", "gate"];
    // The check sets its own index, so this monitor writes only while the check runs.
    let monitor = r#"printf '#!/bin/sh\ntest -z "$GIT_INDEX_FILE" || echo SLOT=9 > .slot.env\nexit 1\n' > .git/monitor
chmod +x .git/monitor
git config core.fsmonitor "$PWD/.git/monitor""#;
    let encoding = "*.env working-tree-encoding=UTF-16\n";
    for (rules, attributes) in [
        ("*.log\n", ""),
        ("*.log\n", encoding),
        ("*.log\n.slot.env\n", encoding),
    ] {
        fs::write(w.repo.join(".gitignore"), rules).unwrap();
        fs::write(w.repo.join(".gitattributes"), attributes).unwrap();
        w.git(&["add", ".gitignore", ".gitattributes"]);
        w.git(&["commit", "-m", "Set file rules"]);
        w.slop(&["candidate", "freeze"]);
        for prepare in ["echo built > setup.log", monitor] {
            fs::write(&setup, prepare).unwrap();
            assert_eq!(w.slop(&gate)["code"], 0, "{rules}{attributes}{prepare}");
            fs::remove_file(&ran).unwrap();
        }
        for (change, why) in [
            ("echo SLOT=9 > .slot.env", "changed the slot allocation"),
            ("echo two > change", "changed the frozen tree"),
            ("echo new > injected", "changed the frozen tree"),
            ("echo new > '.slot.en[v]'", "changed the frozen tree"),
        ] {
            fs::write(&setup, change).unwrap();
            w.fails(&gate, why);
            assert!(!ran.exists(), "{rules}{change}");
        }
    }
    script(
        &w.home.join("bin/git"),
        r#"case " $* " in *" ls-files --others "*) exit 128 ;; esac
exec /usr/bin/git "$@""#,
    );
    fs::write(&setup, "").unwrap();
    w.fails(&gate, "git failed (128)");
    assert!(!ran.exists());
}

#[test]
fn frozen_copies_keep_remote_branches() {
    // The second reading follows a fetch, which must change nothing. The old protocol shows Git the
    // task branch of the source, which must not become the default branch.
    let w = World::new(
        r#"mutation={command=['sh','-c','show() { for r in main master HEAD; do git rev-parse -q --verify origin/$r || echo none; done; git symbolic-ref -q refs/remotes/origin/HEAD || echo unnamed; }; show > "$HOME/seen"; git remote >> "$HOME/seen"; git -c protocol.version=0 fetch -q origin || exit 1; show > "$HOME/again"; git remote >> "$HOME/again"'],timeout_s=10}
[profile.default]
stability='high'
"#,
    );
    let seen = || {
        w.slop(&["candidate", "freeze"]);
        assert_eq!(w.slop(&["spine", "gate"])["code"], 0);
        let read = |name| fs::read_to_string(w.home.join(name)).unwrap();
        assert_eq!(read("seen"), read("again"));
        read("seen").strip_suffix("origin\n").unwrap().to_owned()
    };
    // Without remote branches a comparison must stop, not use the local ones.
    assert_eq!(seen(), "none\nnone\nnone\nunnamed\n");
    w.git(&["remote", "remove", "origin"]);
    assert_eq!(seen(), "none\nnone\nnone\nunnamed\n");
    let old = w.git(&["rev-parse", "main"]);
    let commit = |parent: &str| w.git(&["commit-tree", "-p", parent, "-m", "Next", "main^{tree}"]);
    let published = commit(&old);
    let unpushed = commit(&published);
    let master = commit(&unpushed);
    let track = |name: &str, id: &str| {
        w.git(&["update-ref", &format!("refs/remotes/origin/{name}"), id]);
    };
    w.git(&["remote", "add", "origin", w.remote.to_str().unwrap()]);
    track("main", &published);
    track("master", &master);
    let without_default = format!("{published}\n{master}\nnone\nunnamed\n");
    assert_eq!(seen(), without_default);
    // A pushed task branch must not become the default branch of the copy.
    track("feature", &w.git(&["rev-parse", "HEAD"]));
    assert_eq!(seen(), without_default);
    // The default branch that Git gives a clone must not block this name.
    let topic = "refs/remotes/origin/HEAD/topic";
    w.git(&["symbolic-ref", topic, "refs/remotes/origin/main"]);
    assert_eq!(seen(), without_default);
    w.git(&["symbolic-ref", "-d", topic]);
    w.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ]);
    let expected = format!("{published}\n{master}\n{published}\nrefs/remotes/origin/main\n");
    for local in [&old, &unpushed] {
        w.git(&["branch", "-f", "main", local]);
        assert_eq!(seen(), expected, "{local}");
    }
    // Here only the remote branch reaches this shallow boundary.
    fs::write(w.repo.join(".git/shallow"), format!("{published}\n")).unwrap();
    w.git(&["branch", "-f", "main", &old]);
    assert_eq!(seen(), expected);
    // The default branch can belong to another remote, and the copy has only `origin`.
    w.git(&["update-ref", "refs/remotes/upstream/dev", &unpushed]);
    w.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/upstream/dev",
    ]);
    assert_eq!(
        seen(),
        format!("{published}\n{master}\n{unpushed}\nunnamed\n")
    );
    // Git allows a name that is not UTF-8. One file per branch would mix up `Main` and `main` on
    // macOS, and Git sorts the names itself when this file has no header.
    fs::remove_file(w.repo.join(".git/shallow")).unwrap();
    w.git(&["pack-refs", "--all"]);
    let packed = w.repo.join(".git/packed-refs");
    let refs = fs::read_to_string(&packed).unwrap();
    let (_, refs) = refs.split_once('\n').unwrap();
    let mut refs = format!("{refs}{old} refs/remotes/origin/Main\n{unpushed} ").into_bytes();
    refs.extend(b"refs/remotes/origin/\xff\n");
    fs::write(packed, refs).unwrap();
    let default = b"ref: refs/remotes/origin/\xff\n";
    fs::write(w.repo.join(".git/refs/remotes/origin/HEAD"), default).unwrap();
    assert_eq!(
        seen(),
        format!("{published}\n{master}\n{unpushed}\nunnamed\n")
    );
}

#[test]
fn quality_check_in_a_frozen_copy_reads_new_commits() {
    let command = format!(
        r#"mutation={{command=['sh','-c','"{}" quality --inventory > "$HOME/found" 2>&1'],timeout_s=60}}
[profile.default]
stability='high'
"#,
        binary().display()
    );
    let w = World::new(&command);
    let patterns = w.home.join(".config/slopmeister/private-patterns");
    fs::create_dir_all(patterns.parent().unwrap()).unwrap();
    fs::write(&patterns, "SYNTHETIC_99\n").unwrap();
    fs::set_permissions(patterns, fs::Permissions::from_mode(0o600)).unwrap();
    w.git(&["update-ref", "refs/remotes/origin/main", "main"]);
    w.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ]);
    // The task branch is on `origin` too. It must not hide its own commits from the check.
    w.git(&["update-ref", "refs/remotes/origin/feature", "HEAD"]);
    w.slop(&["candidate", "freeze"]);
    assert_eq!(w.slop(&["spine", "gate"])["code"], 0);
    // Only the history still has the planted text.
    for text in ["SYNTHETIC_99", "one"] {
        fs::write(w.repo.join("change"), text).unwrap();
        w.git(&["commit", "-am", "Change text"]);
    }
    w.slop(&["candidate", "freeze"]);
    w.fails(&["spine", "gate"], "gate exit 1");
    let planted = w.git(&["rev-parse", "--short", "HEAD~1"]);
    let found = fs::read_to_string(w.home.join("found")).unwrap();
    assert!(
        found.contains(&format!("commit:{planted}:1: private")),
        "{found}"
    );
}

#[test]
fn a_partial_source_needs_only_the_files_of_its_own_branches() {
    let w = World::new(
        r#"mutation={command=['sh','-c','cat change; git rev-parse -q --verify origin/main > "$HOME/seen" || echo none > "$HOME/seen"; test ! -e "$HOME/compare" || git diff --quiet origin/main'],timeout_s=10}
[profile.default]
stability='high'
"#,
    );
    // Like after a fetch in a partial clone, a file of `origin/main` is not on the disk.
    w.git(&["checkout", "-q", "main"]);
    fs::write(w.repo.join("later"), "later").unwrap();
    w.git(&["add", "later"]);
    let tree = w.git(&["write-tree"]);
    let later = w.git(&["commit-tree", "-p", "main", "-m", "Later", &tree]);
    let blob = w.git(&["rev-parse", ":later"]);
    w.git(&["rm", "-qf", "later"]);
    w.git(&["checkout", "-q", "feature"]);
    w.git(&["update-ref", "refs/remotes/origin/main", &later]);
    w.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ]);
    let pack = w.repo.join(".git/objects/pack");
    fs::create_dir_all(&pack).unwrap();
    fs::write(pack.join("pack-partial.promisor"), "").unwrap();
    w.slop(&["candidate", "freeze"]);
    assert_eq!(w.slop(&["spine", "gate"])["code"], 0);
    let seen = || fs::read_to_string(w.home.join("seen")).unwrap();
    assert_eq!(seen(), format!("{later}\n"));
    fs::remove_file(
        w.repo
            .join(format!(".git/objects/{}/{}", &blob[..2], &blob[2..])),
    )
    .unwrap();
    assert_eq!(w.slop(&["spine", "gate"])["code"], 0);
    assert_eq!(seen(), "none\n");
    fs::write(w.home.join("compare"), "").unwrap();
    w.fails(&["spine", "gate"], "gate exit 128");
}

#[test]
fn frozen_copies_ignore_git_settings_of_the_user() {
    let w = World::new(
        r#"mutation={command=['sh','-c','git rev-parse origin/main origin/HEAD > "$HOME/seen"; cat change >> "$HOME/seen"; git cat-file -e "$(cat "$HOME/foreign")" && echo foreign >> "$HOME/seen"; true'],timeout_s=10}
[profile.default]
stability='high'
"#,
    );
    let main = w.git(&["rev-parse", "main"]);
    let head = "refs/remotes/origin/HEAD";
    w.git(&["update-ref", "refs/remotes/origin/main", &main]);
    w.git(&["symbolic-ref", head, "refs/remotes/origin/main"]);
    let at = |name: &str| w.home.join(name).to_str().unwrap().to_owned();
    let (other, bundle) = (at("other"), at("bundle"));
    w.git(&["init", "--quiet", "-b", "main", &other]);
    let git = |args: &[&str]| w.git(&[&["-C", &other], args].concat());
    git(&["commit", "--quiet", "--allow-empty", "-m", "Foreign"]);
    git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&["bundle", "create", "--quiet", &bundle, "main"]);
    fs::write(w.home.join("foreign"), git(&["rev-parse", "HEAD"])).unwrap();
    fs::write(w.home.join("attributes"), "change filter=demo\n").unwrap();
    let rewrite = format!("url.{other}.insteadOf");
    let source = w.repo.to_str().unwrap().to_owned();
    let refs = "+refs/heads/*:refs/remotes/origin/*";
    let named = ("clone.defaultRemoteName", "upstream");
    let file = w.home.join("gitconfig");
    let own = fs::read(&file).unwrap();
    script(
        &w.home.join("hooks/reference-transaction"),
        "! grep refs/remotes/",
    );
    let hooks = at("hooks");
    let mut wrong = vec![];
    for (settings, change) in [
        (vec![("remote.origin.url", other.as_str())], "one"),
        (vec![named, ("remote.origin.url", &other)], "one"),
        (vec![named, ("remote.origin.fetch", refs)], "one"),
        (vec![(rewrite.as_str(), source.as_str())], "one"),
        (vec![("fetch.bundleURI", bundle.as_str())], "one"),
        (vec![("core.hooksPath", hooks.as_str())], "one"),
        // File filters of the user still shape the files.
        (
            vec![
                ("core.attributesFile", at("attributes").as_str()),
                ("filter.demo.smudge", "sed s/one/filtered/"),
                ("filter.demo.clean", "sed s/filtered/one/"),
            ],
            "filtered",
        ),
    ] {
        fs::write(&file, &own).unwrap();
        for (key, value) in &settings {
            w.git(&["config", "--global", key, value]);
        }
        let _ = fs::remove_file(w.home.join("seen"));
        w.slop(&["candidate", "freeze"]);
        let args = ["--json", "spine", "gate"];
        let out = w.cmd(binary()).args(args).output().unwrap();
        let seen = fs::read_to_string(w.home.join("seen")).unwrap_or_default();
        if !out.status.success() || seen != format!("{main}\n{main}\n{change}") {
            let reply = String::from_utf8_lossy(&out.stdout).into_owned();
            wrong.push((settings[0].0.to_owned(), settings.len(), seen, reply));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // Git may refuse a source of another user, so the clone gets the folders that this user trusts.
    fs::write(&file, &own).unwrap();
    for dir in ["/first", "", "~/a \"b\" \\c", "/line\nbreak", "*"] {
        w.git(&["config", "--global", "--add", "safe.directory", dir]);
    }
    w.git(&["config", "safe.directory", "/repository"]);
    let list = w.home.join("trusted");
    script(
        &w.home.join("bin/git"),
        r#"[ "$1" != clone ] || /usr/bin/git config --global -z --list > "$HOME/trusted"
exec /usr/bin/git "$@""#,
    );
    assert_eq!(w.slop(&["spine", "gate"])["code"], 0);
    let expected = ["/first", "", "~/a \"b\" \\c", "/line\nbreak", "*"];
    let expected = expected.map(|dir| format!("safe.directory\n{dir}\0"));
    assert_eq!(fs::read_to_string(list).unwrap(), expected.concat());
}

#[test]
fn damage_in_a_frozen_copy_leaves_the_source_unchanged() {
    fn objects(dir: &Path, found: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                objects(&path, found);
            } else {
                found.insert(path.clone(), fs::read(path).unwrap());
            }
        }
    }
    let w = World::new(
        r#"mutation={command=['sh','-ec','test "$(git log --format=%s origin/main..HEAD)" = "Make change"; test "$(cat extra)" = new; chmod -R u+w .git; find .git/objects -type f -exec sh -c "echo damaged > \"\$1\"" sh {} ";"; rm -r .git/objects; echo ran >> "$HOME/damaged"'],timeout_s=10}
[profile.default]
stability='high'
"#,
    );
    w.git(&["fetch", "origin"]);
    fs::write(w.repo.join("extra"), "new\n").unwrap();
    let shallow = w.repo.join(".git/shallow");
    for source in ["full", "shallow"] {
        if source == "shallow" {
            fs::write(&shallow, w.git(&["rev-parse", "HEAD"]) + "\n").unwrap();
        }
        w.slop(&["candidate", "freeze"]);
        let (mut before, mut after) = Default::default();
        objects(&w.repo.join(".git/objects"), &mut before);
        assert_eq!(w.slop(&["spine", "gate"])["code"], 0, "{source}");
        objects(&w.repo.join(".git/objects"), &mut after);
        assert!(before == after, "the gate changed a {source} source");
    }
    // A partial clone lacks history, so no copy may reach the gate.
    fs::remove_file(shallow).unwrap();
    let marker = w.repo.join(".git/objects/pack/pack-partial.promisor");
    fs::write(marker, "").unwrap();
    let tree = w.git(&["rev-parse", "main^{tree}"]);
    let object = format!(".git/objects/{}/{}", &tree[..2], &tree[2..]);
    fs::remove_file(w.repo.join(object)).unwrap();
    w.fails(&["spine", "gate"], "gate checkout");
    let ran = fs::read_to_string(w.home.join("damaged")).unwrap();
    assert_eq!(ran, "ran\nran\n");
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
        "modelUsage":{"claude-opus-5-6":{"outputTokens":42},"helper":{"outputTokens":3}},
        "result":"```json\n{\"passed\":true}\n```"});
    let settings = json!({"type":"control_response","response":{"request_id":"settings",
        "subtype":"success","response":{"applied":{"model":"claude-opus-5-6","effort":"high"}}}});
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
    assert_eq!(w.slop(&end)["model"], "claude-opus-5-6");
}
