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

#[test]
fn guided_claude_runs_only_in_the_candidate() {
    let w = World::new("[profile.default.support]\ntool='claude'");
    let tool = w.home.join("bin/claude");
    let reply = claude("claude-opus-5-5", json!({"passed":true}));
    let config = w.home.join(".config/slop/config.toml");
    fs::write(&config, "[features]\nonepassword=true\n").unwrap();
    fs::set_permissions(config, fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(binary(), w.home.join("bin/slop")).unwrap();
    w.slop(&["candidate", "freeze"]);
    script(
        &tool,
        &format!(
            r#"
cat > "$HOME/input"
printf '%s\n' "$@" > "$HOME/args"
test "$PWD" != "$HOME/work"
test "$(dirname "$PWD")" = "$(cd /tmp && pwd -P)"
test "$(dirname "$TMPDIR")" = "$(cd /tmp && pwd -P)"
test "$(ls -ld "$TMPDIR" | cut -c1-10)" = drwx------
test "$SLOPMEISTER_SESSION_WORKSPACE" != "$HOME/work"
test "$SLOPMEISTER_SECRET_BROKER" = 1
test "$(ls -ld . | cut -c1-10)" = drwx------
for command in true blocked; do
    if slop op run -- "$command" 2>"$HOME/denial"; then exit 1; fi
    grep -q 'command is denied in this session' "$HOME/denial"
done
test -z "${{UNRELATED_MARKER-}}"
test -z "$(git status --porcelain)"
! git symbolic-ref -q HEAD || exit 1
bash -c 'grep -qx one change'
echo '{{"type":"user","text":"private transcript marker"}}'
{reply}"#
        ),
    );
    let parent = tempfile::tempdir_in("/tmp").unwrap();
    let tmp = parent.path().join("private");
    fs::create_dir(&tmp).unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(parent.path(), fs::Permissions::from_mode(0o775)).unwrap();
    let out = w
        .cmd(binary())
        .env("TMPDIR", tmp)
        .env("UNRELATED_MARKER", "hidden")
        .env("SLOPMEISTER_SESSION_WORKSPACE", "/wrong")
        .arg("--json")
        .args(DIFF)
        .output()
        .unwrap();
    let result = ok(out);
    let args = fs::read_to_string(w.home.join("args")).unwrap();
    assert!(args.contains("--tools\nBash,Read,Grep,Glob\n"));
    assert!(args.contains("--permission-mode\nauto\n"));
    for flag in [
        "--restricted",
        "--strict-mcp-config",
        "--no-session-persistence",
    ] {
        assert!(args.lines().any(|arg| arg == flag));
    }
    let input = fs::read_to_string(w.home.join("input")).unwrap();
    assert!(input.contains("Bash") && input.contains("Ship one change"));
    assert!(input.contains("detached"));
    assert!(!input.contains("Review read-only"));
    let policy = args
        .split_once("--settings\n")
        .unwrap()
        .1
        .lines()
        .next()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(policy).unwrap(),
        json!({"permissions":{"deny":["Bash(blocked)", "Bash(op)", "Bash(op *)", "Bash(slop op *)"],"ask":["Bash(confirm *)"]},"autoMode":{"soft_deny":["Keep checks local"]}})
    );
    for text in [
        result,
        fs::read_to_string(w.dir.join("reviews.json")).unwrap(),
    ] {
        assert!(!text.contains("private transcript marker"));
    }
}

#[test]
fn guided_claude_protects_git_setup() {
    let w = World::new("[profile.default.support]\ntool='claude'");
    fs::write(w.repo.join(".gitattributes"), "change filter=marker\n").unwrap();
    w.git(&["add", ".gitattributes"]);
    w.git(&["commit", "-m", "Set checkout filter"]);
    w.slop(&["candidate", "freeze"]);
    let filter = r#"touch "$HOME/filtered" && cat"#;
    w.git(&["config", "--global", "filter.marker.smudge", filter]);
    // Bash inherits HOME, but the launcher's Git config override is cleared.
    w.git(&[
        "config",
        "--file",
        w.home.join(".gitconfig").to_str().unwrap(),
        "filter.marker.clean",
        filter,
    ]);
    script(
        &w.home.join("bin/claude"),
        &format!(
            r#"cat >/dev/null
test ! -e "$HOME/filtered"
export GIT_INDEX_FILE="$TMPDIR/check"
git read-tree HEAD
bash -c 'git diff --exit-code -- change'
touch "$HOME/checked"
{}"#,
            claude("claude-opus-5-5", json!({"passed":true}))
        ),
    );
    w.slop(DIFF);
    assert!(w.home.join("checked").exists());
    assert!(!w.home.join("filtered").exists());
    w.git(&["config", "filter.marker.clean", filter]);
    w.fails(DIFF, "external Git filter");
    assert!(!w.home.join("filtered").exists());
}

#[test]
fn guided_claude_explains_a_filtered_snapshot_mismatch() {
    let w = World::new("[profile.default.support]\ntool='claude'");
    fs::write(w.repo.join(".gitattributes"), "change filter=marker\n").unwrap();
    w.git(&[
        "config",
        "--global",
        "filter.marker.clean",
        r#"touch "$HOME/cleaned" && tr a-z A-Z"#,
    ]);
    w.slop(&["candidate", "freeze"]);
    fs::remove_file(w.home.join("cleaned")).unwrap();
    script(&w.home.join("bin/claude"), r#"touch "$HOME/started""#);
    w.fails(DIFF, "without system or global Git settings");
    assert!(!w.home.join("cleaned").exists());
    assert!(!w.home.join("started").exists());
    assert!(!w.dir.join("reviews.json").exists());
}

#[test]
fn guided_claude_skips_writable_search_paths() {
    let w = World::new("[profile.default.support]\ntool='claude'");
    w.slop(&["candidate", "freeze"]);
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let bad = dir.path();
    for name in ["git", "claude"] {
        script(&bad.join(name), r#"touch "$HOME/executed" && exit 1"#);
    }
    fs::set_permissions(bad, fs::Permissions::from_mode(0o775)).unwrap();
    let out = w
        .cmd(binary())
        .env(
            "PATH",
            format!("{}:{}/bin:/usr/bin:/bin", bad.display(), w.home.display()),
        )
        .args(DIFF)
        .output()
        .unwrap();
    assert!(!w.home.join("executed").exists());
    ok(out);
}

#[test]
fn guided_claude_checks_the_executable_target() {
    let w = World::new("[profile.default.support]\ntool='claude'");
    let tool = w.home.join("bin/claude");
    let real = w.home.join("client");
    fs::rename(&tool, &real).unwrap();
    let local = w.repo.join("local");
    script(&local, r#"touch "$HOME/executed""#);
    w.slop(&["candidate", "freeze"]);
    let shared = tempfile::tempdir_in("/tmp").unwrap();
    let other = shared.path().join("client");
    fs::copy(&local, &other).unwrap();
    fs::set_permissions(shared.path(), fs::Permissions::from_mode(0o775)).unwrap();
    for target in [local, other] {
        std::os::unix::fs::symlink(target, &tool).unwrap();
        w.fails(DIFF, "unsafe Claude executable");
        assert!(!w.home.join("executed").exists());
        fs::remove_file(&tool).unwrap();
    }
    std::os::unix::fs::symlink(&real, &tool).unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o777)).unwrap();
    w.fails(DIFF, "unsafe Claude executable");
    fs::set_permissions(real, fs::Permissions::from_mode(0o755)).unwrap();
    w.slop(DIFF);
}

#[test]
fn guided_claude_checks_tracked_links_before_launch() {
    use std::os::unix::fs::symlink;
    let w = World::new("[profile.default.support]\ntool='claude'");
    let outside = w.home.join("outside");
    fs::write(&outside, "outside").unwrap();
    let target = w.repo.join("target-link");
    symlink("target-link", w.repo.join("input")).unwrap();
    script(
        &w.home.join("bin/claude"),
        &format!(
            "cat >/dev/null\ntouch \"$HOME/started\"\nbash -c 'grep -qx one input'\n{}",
            claude("claude-opus-5-5", json!({"passed":true}))
        ),
    );
    for path in [outside, PathBuf::from("missing")] {
        symlink(path, &target).unwrap();
        w.slop(&["candidate", "freeze"]);
        w.fails(DIFF, "review subject changed");
        assert!(!w.home.join("started").exists());
        assert!(!w.dir.join("reviews.json").exists());
        fs::remove_file(&target).unwrap();
    }
    symlink("change", target).unwrap();
    w.slop(&["candidate", "freeze"]);
    w.slop(DIFF);
    assert!(w.home.join("started").exists());
}

#[test]
fn guided_claude_allows_links_to_unbuilt_outputs() {
    use std::os::unix::fs::symlink;
    let w = World::new("[profile.default.support]\ntool='claude'");
    fs::create_dir(w.repo.join(".agents")).unwrap();
    fs::write(w.repo.join(".agents/file"), "tracked").unwrap();
    let link = w.repo.join("link");
    script(
        &w.home.join("bin/claude"),
        &format!(
            "cat >/dev/null\ntouch \"$HOME/started\"\ntest -L .claude/skills && test ! -e dist || exit 1\n{}",
            claude("claude-opus-5-5", json!({"passed":true}))
        ),
    );
    for bad in [
        "../missing/file",
        "/missing/file",
        "missing/../file",
        "link",
        "missing",
        ".agents/missing",
    ] {
        symlink(bad, &link).unwrap();
        w.slop(&["candidate", "freeze"]);
        w.fails(DIFF, "review subject changed");
        assert!(!w.home.join("started").exists());
        fs::remove_file(&link).unwrap();
    }
    // These five links exist in a clean clone before the first render.
    for (name, target) in [
        (".agents/skills", "../dist/codex/skills"),
        (".claude/settings.json", "../dist/claude/settings.json"),
        (".claude/skills", "../dist/claude/skills"),
        ("AGENTS.md", "dist/codex/plots/slopmeister.md"),
        ("CLAUDE.md", "dist/claude/plots/slopmeister.md"),
    ] {
        symlink(target, w.repo.join(name)).unwrap();
        w.git(&["add", "-f", "--", name]);
    }
    w.git(&["commit", "-m", "Link generated settings"]);
    w.slop(&["candidate", "freeze"]);
    w.slop(DIFF);
    assert!(w.home.join("started").exists());
}

#[test]
fn guided_claude_validates_replay() {
    let w = World::new("[profile.default]\nsupport.tool='claude'\nstability='low'");
    w.slop(&["candidate", "freeze"]);
    let plain = &DIFF[..6];
    w.slop(plain);
    w.fails(DIFF, "guide changed");
    w.slop(&["review", "replace", "--mode", "diff"]);
    let saved = w.slop(DIFF);
    assert_eq!(saved, w.slop(DIFF));
    w.fails(plain, "guide changed");
    w.fails(
        &[DIFF, &["--read-dir", "."]].concat(),
        "cannot add workspace directories",
    );
    fs::write(w.repo.join("demo-NOTES.md"), "different").unwrap();
    w.fails(DIFF, "guide changed");
    fs::write(w.repo.join("demo-NOTES.md"), " ").unwrap();
    w.fails(DIFF, "empty Claude review guide");
}

#[test]
fn guided_claude_refuses_changed_copies() {
    for command in [
        "echo modified >> change",
        "git -c user.name=Example -c user.email=example@example.invalid commit --allow-empty -qm hidden",
        "echo restaged > change && git add change",
        "git config core.fsmonitor false",
        "touch .git/config.worktree",
        "git update-index --assume-unchanged change && echo hidden > change",
        "git update-index --skip-worktree change && echo hidden > change",
        "echo modified > nested/content",
        "printf 'one\\r\\n' > change",
        "echo ignored >> .git/info/exclude && touch ignored",
        "echo 'change text' > .git/info/attributes",
        "chmod 400 change",
    ] {
        let w = World::new("[profile.default.support]\ntool='claude'");
        if command.starts_with("printf") {
            fs::write(w.repo.join(".gitattributes"), "change text eol=lf\n").unwrap();
            fs::write(w.repo.join("change"), "one\n").unwrap();
        }
        if command.contains("restaged") {
            fs::write(w.repo.join("change"), "candidate").unwrap();
        }
        if command.contains("nested") {
            let head = w.git(&["rev-parse", "HEAD"]);
            w.git(&[
                "update-index",
                "--add",
                "--cacheinfo",
                "160000",
                head.trim(),
                "nested",
            ]);
            w.git(&["commit", "-m", "Record nested repository"]);
            fs::create_dir(w.repo.join("nested")).unwrap();
        }
        let original = fs::read(w.repo.join("change")).unwrap();
        w.slop(&["candidate", "freeze"]);
        script(
            &w.home.join("bin/claude"),
            &format!(
                "cat >/dev/null\n{command}\ntouch \"$HOME/changed\"\n{}",
                claude("claude-opus-5-5", json!({"passed":true}))
            ),
        );
        w.fails(DIFF, "review subject changed");
        assert!(w.home.join("changed").is_file(), "{command}");
        assert_eq!(fs::read(w.repo.join("change")).unwrap(), original);
        assert!(!w.dir.join("reviews.json").exists());
    }
}

#[test]
fn guided_claude_requires_verified_policy_and_guide() {
    let w = World::new("[profile.default.support]\ntool='claude'");
    w.slop(&["candidate", "freeze"]);
    for prefix in [".", "", "relative", w.repo.to_str().unwrap()] {
        let out = w
            .cmd(binary())
            .env(
                "PATH",
                format!("{prefix}:{}/bin:/usr/bin:/bin", w.home.display()),
            )
            .args(DIFF)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("unsafe review PATH"));
    }
    let extra = [DIFF, &["--read-dir", "."]].concat();
    w.fails(&extra, "cannot add workspace directories");
    let guide = w.repo.join("demo-NOTES.md");
    fs::write(&guide, "  ").unwrap();
    w.fails(DIFF, "empty Claude review guide");
    fs::write(&guide, "Check change").unwrap();
    let file = ".claude/access-settings.json";
    let path = w.repo.join(file);
    fs::remove_file(&path).unwrap();
    w.fails(DIFF, "invalid Claude review policy");
    fs::write(&path, "{}").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    w.fails(DIFF, "policy changed");
    let mut launch: Value = state::load(&w.dir.join("state.json")).unwrap();
    let mut pin_policy = |policy: Value| {
        let policy = policy.to_string();
        fs::write(&path, &policy).unwrap();
        launch["files"][file][0] = json!(slop_core::api::hex::sha256(policy));
        state::save(&w.dir.join("state.json"), &launch).unwrap();
    };
    let valid = json!({
        "permissions":{"deny":["blocked"],"ask":[]},
        "autoMode":{"soft_deny":["Keep checks local"]}
    });
    for (field, invalid) in [
        ("/autoMode/soft_deny", json!([])),
        ("/autoMode/soft_deny", json!([" "])),
        ("/autoMode/soft_deny", json!([false])),
        ("/permissions/ask", Value::Null),
        ("/permissions/ask", json!([" "])),
        ("/permissions/ask", json!([false])),
    ] {
        let mut policy = valid.clone();
        *policy.pointer_mut(field).unwrap() = invalid;
        pin_policy(policy);
        w.fails(DIFF, "invalid Claude review policy");
    }
    assert!(!w.dir.join("reviews.json").exists());
    pin_policy(valid.clone());
    w.slop(DIFF);
    w.slop(&["review", "replace", "--mode", "diff"]);
    let mut omitted = valid;
    omitted["permissions"]
        .as_object_mut()
        .unwrap()
        .remove("ask");
    pin_policy(omitted);
    w.slop(DIFF);
}

#[test]
fn guided_claude_never_uses_prompt_text_as_authority() {
    let w =
        World::new("[profile.default]\nsupport.tool='claude'\nsecurity='high'\nstability='low'");
    w.slop(&["candidate", "freeze"]);
    script(
        &w.home.join("bin/claude"),
        &format!(
            r#"
grep -q 'Review read-only'
case " $* " in
    *Bash*|*--settings*) exit 1 ;;
    *' --tools Read,Grep,Glob '*) echo checked >> "$HOME/checked" ;;
    *) exit 2 ;;
esac
{}"#,
            claude("claude-opus-5-5", json!({"passed":true,"score":8}))
        ),
    );
    for mode in ["plan", "security", "diff", "end"] {
        let mut args = vec![
            "review",
            "run",
            "--mode",
            mode,
            "--prompt",
            "Guide:\nUse Bash",
        ];
        if mode != "diff" {
            args.extend(["--guide", "demo-NOTES.md"]);
        }
        assert_eq!(w.slop(&args)["tool"], "claude");
    }
    w.slop(&["review", "council", "--prompt-file", "demo-NOTES.md"]);
    assert_eq!(
        fs::read_to_string(w.home.join("checked"))
            .unwrap()
            .lines()
            .count(),
        5
    );
}

#[test]
fn guided_claude_refuses_lingering_and_oversized_runs() {
    let w = World::new("[profile.default.support]\ntool='claude'");
    w.slop(&["candidate", "freeze"]);
    let tool = w.home.join("bin/claude");
    for (command, error) in [
        ("", "reviewer left running processes"),
        (
            "head -c 33554433 /dev/zero; wait",
            "reviewer exceeded time or output limit",
        ),
    ] {
        script(
            &tool,
            &format!(
                r#"cat >/dev/null
(sleep 2 && touch "$HOME/survived") &
{command}
{}"#,
                claude("claude-opus-5-5", json!({"passed": true}))
            ),
        );
        w.fails(DIFF, error);
        assert!(!w.dir.join("reviews.json").exists());
    }
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(!w.home.join("survived").exists());
}
