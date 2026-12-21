use super::*;
use std::os::unix::fs::MetadataExt;

#[test]
fn legacy_redispatch_confirms_one_worker_and_replays_workspace() {
    let name = "slopmeister-replay";
    let t = World::new(name);
    let ws = &t.ws;
    t.git(&t.repo, &["worktree", "add", "-b", name, path(ws)]);
    let dir = t.config(ws);
    let note = ws.join(format!("{name}-NOTES.md"));
    put(&note, "keep me");
    let rules = ws.join("AGENTS.md");
    put(&rules, "rules");
    let mut files = json!({"AGENTS.md":[sha256("rules"),0o600]});
    for folder in [
        ".codex",
        ".claude",
        ".agents",
        ".claude/skills",
        ".agents/skills",
        ".claude/commands",
        ".claude/agents",
    ] {
        private_dir(&ws.join(folder));
        files[folder] = json!([null, 0o700]);
    }
    put(ws.join(".codex/config.toml"), "");
    files[".codex/config.toml"] = json!([sha256(""), 0o600]);
    let exclude = dir.join("exclude");
    put(&exclude, "");
    t.git(ws, &["config", "core.excludesFile", path(&exclude)]);
    put(dir.join("config-install.py"), "inert");
    put(dir.join("snapshot/manifest.json"), "{}");
    let state = json!({"version":3,"worktree":ws,"directory":false,"plot":"slopmeister","grants":[t.repo,t.root.join("vault")],
        "roots":[".agents",".claude",".codex",".mcp.json","AGENTS.md","AGENTS.override.md","CLAUDE.local.md","CLAUDE.md"],
        "commit":"allow","shipping":"allow","files":files,"baseline":t.git(ws,&["rev-parse","HEAD"]),"exclude_sha256":sha256(""),
        "helper_sha256":sha256("inert"),"snapshot_sha256":sha256("{}"),"unattended":true,"service_actions":[]});
    put(dir.join("state.json"), state.to_string());
    let spine: toml::Table = toml::from_str(include_str!("../../../../assets/spine.toml")).unwrap();
    let light = spine["tier"]["light"]["codex"]["model"].as_str().unwrap();
    let pre = t.launch(&[
        "--redispatch",
        "--tool",
        "codex",
        "--model",
        light,
        "--preflight",
    ]);
    assert_eq!(pre["result"]["worker"]["tier"], "light", "{pre}");
    let reply = t.launch(&[
        "--redispatch",
        "--tool",
        "codex",
        "--model",
        "fixture-model",
    ]);
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    assert!(!t.state.join(format!("{name}.tier")).exists());
    let check = ["workspace", "check", "--verify-only", path(ws)];
    assert_eq!(
        t.ok(&t.home, &check),
        json!({"worktree":ws,"task":name,"verified":true})
    );
    put(&rules, "changed");
    t.error(&t.home, &check, "changed");
    put(&rules, "rules");
    t.ok(&t.home, &check);
    let identity = t.home.join(format!(
        ".local/state/slop/launch/{}.json",
        sha256(path(ws))
    ));
    assert_eq!(
        identity.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(read(&identity)["session_id"], reply["result"]["session"]);
    let stop = |file: &Path| t.launch(&["--tool", "codex", "--abandon", "--handoff", path(file)]);
    assert_eq!(stop(&t.home.join("absent"))["ok"], false);
    assert!(t.state.join("live").exists() && identity.exists());
    let stopped = stop(&note);
    assert_eq!(stopped["result"]["abandoned"], true, "{stopped}");
    assert!(!identity.exists() && !t.state.join("live").exists());
    assert_eq!(text(note), "keep me");
    assert_eq!(
        text(t.state.join("calls"))
            .matches("terminal create")
            .count(),
        1
    );
}

#[test]
fn managed_group_keeps_settings_and_unsaved_work() {
    let name = "slopmeister-group";
    let mut t = World::new(name);
    let (bot, _guard) = manager(&mut t);
    let ws = &t.ws;
    let home = &t.home;
    let repo = &t.repo;
    let second = t.target("companion");
    let new = [
        "launch",
        path(repo),
        "slopmeister",
        name,
        "--tool",
        "codex",
        "--model",
        "fixture-model",
        "--managed-by",
        "bot:sample",
        "--confirm-timeout",
        "3",
    ];
    for extra in [
        &["--repository", path(repo), "--preflight"][..],
        &["--push-branch", path(&second), "feature", "--preflight"],
    ] {
        assert_eq!(t.reply(&bot, &[&new[..], extra].concat())["ok"], false);
        assert!(!ws.exists());
    }
    let effort = "model_reasoning_effort=\"high\"";
    t.ok(
        &bot,
        &[
            &new[..],
            &[
                "--repository",
                path(&second),
                "--push-branch",
                path(&second),
                "feature",
                "--",
                "--no-alt-screen",
                "-c",
                effort,
            ],
        ]
        .concat(),
    );
    let trust: toml::Table = toml::from_str(&text(t.root.join("codex/config.toml"))).unwrap();
    let trusted = &trust["projects"];
    assert_eq!(trusted[path(repo)]["trust_level"].as_str(), Some("trusted"));
    assert!(trusted.get(path(ws)).is_none());
    let roster = bot.join(".slopmeister-tmp/worker-watch/roster.json");
    assert_eq!(read(&roster)["workers"][0]["workspace"], json!(ws));
    let companion = ws.join(".slopmeister-repos/companion");
    for member in [ws, &companion] {
        for name in ["AGENTS.md", "CLAUDE.md"] {
            let rules = text(member.join(name));
            assert!(
                rules.contains("slop cellar status --porcelain -- <path>")
                    && rules.contains("slop cellar commit")
                    && !rules.contains(".vault-git/bin/")
            );
        }
    }
    assert_eq!(
        read(t.config(&companion).join("state.json"))["ship_target"]["push"],
        "feature"
    );
    let status = || {
        t.ok(
            &bot,
            &["workspace", "repository", "status", "--workspace", path(ws)],
        )["repositories"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(status(), 2);
    let extra = t.target("extra");
    let add = [
        "workspace",
        "repository",
        "add",
        "--workspace",
        path(ws),
        "--repo",
        path(&extra),
    ];
    t.ok(&bot, &add);
    assert_eq!(status(), 3);
    assert_eq!(t.reply(&bot, &add)["ok"], false);
    let checkout = t.root.join("private-checkout");
    put(
        checkout.join("plots/slopmeister/target.md"),
        "Updated fixture rules.\n",
    );
    private_dir(&home.join(".config/slop"));
    symlink(checkout, home.join(".config/slop/overlay")).unwrap();
    let settings = ws.join(".claude/access-settings.json");
    let original = settings.metadata().unwrap().ino();
    t.ok(&bot, &[&new[..6], &["--reload"]].concat());
    assert_eq!(settings.metadata().unwrap().ino(), original);
    for tree in [ws, &companion] {
        assert!(text(tree.join("AGENTS.md")).contains("Updated fixture rules."));
    }
    t.ok(&bot, &["workspace", "check", "--verify-only", path(ws)]);
    assert_eq!(
        text(t.state.join("calls"))
            .matches("terminal create")
            .count(),
        1
    );
    t.env.remove("ORCA_AGENT_SESSION_ID");
    let fence = home.join(".local/state/slop/roster.json");
    let state = t.config(ws).join("state.json");
    put(
        &fence,
        json!({"drained":read(&state)["release"],"plots":{},"active":{}}).to_string(),
    );
    let restart =
        |args: &[&str]| t.launch(&[&["--tool", "codex", "--redispatch"][..], args].concat());
    assert!(restart(&[])["error"].as_str().unwrap().contains("drained"));
    fs::remove_file(fence).unwrap();
    assert_eq!(restart(&["--model", "different"])["ok"], false);
    assert_eq!(
        restart(&["--", "-c", "model_reasoning_effort=\"low\""])["ok"],
        false
    );
    assert!(t.state.join("live").exists());
    let old = read(&state)["release"].clone();
    fs::remove_file(home.join(".local/share/slop/current")).unwrap();
    let next = release(
        home,
        b"#!/bin/sh\n# next\nexec \"$TEST_SLOP\" \"$@\"\n",
        true,
    );
    assert_eq!(restart(&["--preflight"])["result"]["release"], old);
    assert_eq!(
        restart(&["--upgrade", "--preflight"])["result"]["release"],
        next
    );
    assert_eq!(read(&state)["release"], old);
    let result = restart(&[
        "--upgrade",
        "--model",
        "fixture-model",
        "--",
        "--no-alt-screen",
        "-c",
        effort,
    ]);
    assert_eq!(result["ok"], true, "{result}");
    let command = text(t.state.join(format!("{name}.command")));
    assert!(
        command.contains("--no-alt-screen")
            && command.contains("fixture-model")
            && command.matches(effort).count() == 1
    );
    for tree in [ws, &companion] {
        assert_eq!(read(t.config(tree).join("state.json"))["release"], next);
        for file in [".codex/hooks.json", ".claude/access-settings.json"] {
            assert!(text(tree.join(file)).contains(&next));
        }
        t.ok(home, &["workspace", "check", "--verify-only", path(tree)]);
    }
    // Without --tool the restart takes the saved Codex tool before checking Codex options.
    let bare = t.launch(&[
        "--redispatch",
        "--model",
        "fixture-model",
        "--",
        "--no-alt-screen",
        "-c",
        effort,
    ]);
    assert_eq!(bare["ok"], true, "{bare}");
    assert_eq!(read(&state)["tool"], "codex");
    assert_eq!(read(&state)["manager_run"], "bot:sample");
    assert_eq!(read(&roster)["workers"].as_array().unwrap().len(), 1);
    let remove = ["workspace", "remove", path(ws)];
    assert_eq!(
        t.reply(home, &[&remove[..], &["--force"]].concat())["ok"],
        false
    );
    assert!(ws.exists());
    let own = ["workspace", "remove", "--self", "--stop-only", path(ws)];
    t.env.insert("ORCA_TERMINAL_HANDLE", "term_other".into());
    t.error(home, &own, "calling worker");
    assert!(t.state.join("live").exists());
    t.env.insert("ORCA_TERMINAL_HANDLE", "term_fixture".into());
    let stopped = t.ok(home, &own);
    assert_eq!(stopped["pending"], true);
    let log = Path::new(stopped["log"].as_str().unwrap());
    for _ in 0..100 {
        if text(log).contains("workspace kept") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(log.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    assert!(
        text(log).contains("Check it.") && text(log).contains("workspace kept"),
        "{}",
        text(log)
    );
    assert!(!t.state.join("live").exists() && companion.exists());
    t.env.remove("ORCA_TERMINAL_HANDLE");
    let unsaved = companion.join("keep.txt");
    put(&unsaved, "unsaved");
    assert_eq!(t.reply(home, &remove)["ok"], false);
    assert!(unsaved.exists());
    fs::remove_file(unsaved).unwrap();
    t.ok(home, &remove);
    assert!(!ws.exists());
    t.git(
        &second,
        &["show-ref", "--verify", &format!("refs/heads/{name}")],
    );
}

#[test]
fn home_chat_reset_keeps_enrolled_workers_and_nudges() {
    let name = "slopmeister-return";
    let mut t = World::new(name);
    let (bot, _guard) = manager(&mut t);
    let roster = bot.join(".slopmeister-tmp/worker-watch/roster.json");
    let worker = json!({"host":"local","workspace":t.ws,"session":"00000000-0000-4000-8000-000000000001","since":1,"nudged":2});
    let peer = json!({"host":"local","workspace":"/another","session":"","since":3,"nudged":4});
    let workers = json!([peer, worker]);
    put(
        &roster,
        json!({"owner":{"workspace":bot,"run":"bot:sample","handle":"previous"},"workers":workers})
            .to_string(),
    );
    t.ok(
        &bot,
        &[
            "launch",
            path(&t.repo),
            "slopmeister",
            name,
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--managed-by",
            "bot:sample",
            "--confirm-timeout",
            "3",
        ],
    );
    assert_eq!(read(&roster)["owner"]["handle"], "chat");
    assert_eq!(read(&roster)["workers"], workers);
}

#[test]
fn managed_pending_recovery_keeps_owner_pin_and_one_terminal() {
    for abandon in [true, false] {
        let name = "slopmeister-pending";
        let mut t = World::new(name);
        let (bot, _guard) = manager(&mut t);
        t.env.insert("TEST_MODEL", "not-ready".into());
        let base = ["launch", path(&t.repo), "slopmeister", name];
        let managed = [&base[..], &["--managed-by", "bot:sample"]].concat();
        t.error(
            &bot,
            &[
                &managed[..],
                &[
                    "--tool",
                    "codex",
                    "--model",
                    "fixture-model",
                    "--confirm-timeout",
                    "1",
                ],
            ]
            .concat(),
            "delivery unconfirmed",
        );
        let identity = t.home.join(format!(
            ".local/state/slop/launch/{}.json",
            sha256(path(&t.ws))
        ));
        assert!(!identity.exists());
        t.error(
            &bot,
            &[&managed[..], &["--redispatch", "--tool", "claude"]].concat(),
            "pinned worker mismatch",
        );
        let note = t.ws.join(format!("{name}-NOTES.md"));
        put(&note, "resume from here");
        let action = if abandon {
            vec!["--abandon", "--handoff", path(&note)]
        } else {
            vec!["--confirm", "--confirm-timeout", "2"]
        };
        t.error(
            &bot,
            &[&base[..], &["--managed-by", "bot:other"], &action].concat(),
            "manager mismatch",
        );
        t.error(
            &t.home,
            &[&base[..], &action].concat(),
            "unverified manager workspace or chat",
        );
        assert!(t.state.join("live").exists() && !identity.exists());
        let args = [&managed[..], &action].concat();
        if abandon {
            assert_eq!(t.ok(&bot, &args)["abandoned"], true);
            assert!(!t.state.join("live").exists());
            assert_eq!(text(note), "resume from here");
        } else {
            let roster = bot.join(".slopmeister-tmp/worker-watch/roster.json");
            put(
                &roster,
                json!({"owner":{"workspace":bot,"run":"bot:sample","handle":"old"},"workers":[]})
                    .to_string(),
            );
            let file = t
                .root
                .join("codex/sessions/rollout-00000000-0000-4000-8000-000000000001.jsonl");
            put(&file, text(&file).replace("not-ready", "fixture-model"));
            let mut confirmed = t.ok(&bot, &args);
            assert_eq!(confirmed["confirmed"], true);
            assert_eq!(read(&identity)["session_id"], confirmed["session"]);
            assert_eq!(read(&roster)["owner"]["handle"], "chat");
            let saved = read(&roster);
            assert_eq!(saved["workers"].as_array().unwrap().len(), 1);
            let mut repeated = t.ok(&bot, &args);
            // Each confirmation measures its own readiness check.
            for reply in [&mut confirmed, &mut repeated] {
                assert!(reply["readiness_ms"].take().is_u64());
            }
            assert_eq!(repeated, confirmed);
            assert_eq!(read(roster), saved);
        }
        assert_eq!(
            text(t.state.join("calls"))
                .matches("terminal create")
                .count(),
            1
        );
    }
}

#[test]
fn workspace_remove_explains_detached_nested_and_removes_readonly() {
    struct RestoreMode(PathBuf, u32);
    impl Drop for RestoreMode {
        fn drop(&mut self) {
            if self.0.symlink_metadata().is_ok() {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(self.1));
            }
        }
    }

    let name = "slopmeister-remove-cases";
    let t = World::new(name);
    let reply = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    fs::remove_file(t.state.join("live")).unwrap();

    let remove = ["workspace", "remove", path(&t.ws)];
    let meta = t.repo.join(".git/worktrees").join(name);
    assert!(meta.exists());

    // Case 1a: detached HEAD explains the expected branch and switch command without losing metadata.
    t.git(&t.ws, &["checkout", "--quiet", "--detach", "HEAD"]);
    let detached = t.error(&t.home, &remove, "detached");
    let err = detached["error"].as_str().unwrap();
    assert!(!err.contains("git failed (128)"), "{detached}");
    assert!(
        err.contains(name) && err.contains(&format!("switch {name}")),
        "{detached}"
    );
    assert!(t.ws.exists() && meta.exists());

    // Case 1b: another checked-out branch also explains how to switch back.
    t.git(&t.ws, &["checkout", "--quiet", "-b", "other-branch"]);
    let wrong = t.error(&t.home, &remove, "other-branch");
    let err = wrong["error"].as_str().unwrap();
    assert!(
        err.contains(name) && err.contains(&format!("switch {name}")),
        "{wrong}"
    );
    assert!(t.ws.exists() && meta.exists());
    t.git(&t.ws, &["checkout", "--quiet", name]);

    // Case 2: nested checkout refusal names the nested path (even with --force) and leaves both intact.
    let nested = t.ws.join("nested-sub");
    fs::create_dir_all(&nested).unwrap();
    t.git(&nested, &["init", "-q"]);
    let force_remove = ["workspace", "remove", path(&t.ws), "--force"];
    let nested_err = t.error(
        &t.home,
        &force_remove,
        "nested checkout must be removed separately",
    );
    assert!(
        nested_err["error"]
            .as_str()
            .unwrap()
            .contains(path(&nested)),
        "{nested_err}"
    );
    assert!(nested.join(".git").exists() && meta.exists());
    fs::remove_dir_all(&nested).unwrap();

    // Case 3: locked worktree refuses before mutating permissions and names worktree unlock.
    t.git(&t.repo, &["worktree", "lock", path(&t.ws)]);
    let locked = t.error(&t.home, &remove, "worktree unlock");
    assert!(
        locked["error"].as_str().unwrap().contains(path(&t.ws)),
        "{locked}"
    );
    assert!(t.ws.exists() && meta.exists());
    t.git(&t.repo, &["worktree", "unlock", path(&t.ws)]);

    // Case 4: read-only unsaved user file is still protected before any chmod or deletion.
    let unsaved_dir = t.ws.join("user-ro");
    let unsaved_file = unsaved_dir.join("notes.txt");
    put(&unsaved_file, "keep me");
    fs::set_permissions(&unsaved_file, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&unsaved_dir, fs::Permissions::from_mode(0o555)).unwrap();
    let restore_unsaved = RestoreMode(unsaved_dir.clone(), 0o700);
    t.error(&t.home, &remove, "workspace contains unsaved work");
    assert_eq!(
        unsaved_dir.symlink_metadata().unwrap().mode() & 0o777,
        0o555
    );
    assert!(unsaved_file.exists() && meta.exists());
    drop(restore_unsaved);
    fs::remove_dir_all(&unsaved_dir).unwrap();

    // Case 5: read-only delivered dir/file removes cleanly without leaving metadata-less directory,
    // and never follows symlinks to outside read-only directories.
    let outside = t.root.join("outside-ro");
    fs::create_dir_all(&outside).unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o555)).unwrap();
    let _restore_outside = RestoreMode(outside.clone(), 0o700);
    let ro = t.ws.join(".claude/.cc-writes/ro");
    let delivered = ro.join("delivered");
    put(&delivered, "x");
    fs::set_permissions(&delivered, fs::Permissions::from_mode(0o444)).unwrap();
    symlink(&outside, t.ws.join(".slopmeister-tmp/outside-link")).unwrap();
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
    let _restore_ro = RestoreMode(ro, 0o700);

    let removed = t.ok(&t.home, &remove);
    assert_eq!(removed["removed"], true, "{removed}");
    assert!(!t.ws.exists(), "worktree directory remained");
    assert!(!meta.exists(), "worktree git metadata remained");
    assert_eq!(
        outside.symlink_metadata().unwrap().mode() & 0o777,
        0o555,
        "symlink target permissions were mutated"
    );
}

#[test]
fn fresh_launch_retries_selector_not_found() {
    let name = "slopmeister-race";
    let mut t = World::new(name);
    let (bot, _guard) = manager(&mut t);
    t.env.insert("TEST_ORCA_SELECTOR_MISSES", "2".into());
    let reply = t.ok(
        &bot,
        &[
            "launch",
            path(&t.repo),
            "slopmeister",
            name,
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--set",
            "security=normal",
            "--managed-by",
            "bot:sample",
            "--confirm-timeout",
            "5",
        ],
    );
    assert_eq!(reply["confirmed"], true, "{reply}");
    assert_eq!(reply["terminal"], "term_fixture", "{reply}");
    let calls = text(t.state.join("calls"));
    assert_eq!(calls.matches("terminal create").count(), 3, "{calls}");
    assert_eq!(calls.matches("worktree list").count(), 2, "{calls}");
    assert!(t.state.join("live").exists());
    let roster = bot.join(".slopmeister-tmp/worker-watch/roster.json");
    assert_eq!(read(&roster)["workers"][0]["workspace"], json!(t.ws));
}

#[test]
fn post_write_start_failure_names_state_and_retry() {
    // 1. Stdin managed launch failure names what exists and prints exact --redispatch retry without --set.
    {
        let name = "slopmeister-retry-stdin";
        let mut t = World::new(name);
        let (bot, _guard) = manager(&mut t);
        t.env
            .insert("TEST_ORCA_CREATE_FAIL", "unreadable_reply".into());
        let failed = t.error(
            &bot,
            &[
                "launch",
                path(&t.repo),
                "slopmeister",
                name,
                "--tool",
                "codex",
                "--model",
                "fixture-model",
                "--set",
                "security=normal",
                "--managed-by",
                "bot:sample",
                "--confirm-timeout",
                "3",
            ],
            "orca terminal create failed (unreadable_reply)",
        );
        let msg = failed["error"].as_str().unwrap();
        for expected in [
            "exists:",
            path(&t.ws),
            "state.json",
            "pending.json",
            "no terminal observed in Orca",
            "retry: slop launch",
            "--redispatch",
            "--tool codex",
            "--managed-by bot:sample",
            "< <kickoff-file>",
        ] {
            assert!(msg.contains(expected), "missing {expected:?} in {msg}");
        }
        assert!(!msg.contains("--set"), "pinned-only flag leaked: {msg}");
        assert!(!t.state.join("live").exists());

        // Execute the exact printed retry command (replacing `< <kickoff-file>` with stdin pipe).
        let retry_str = msg.split_once("retry: ").unwrap().1;
        let retry_args: Vec<&str> = retry_str
            .strip_suffix(" < <kickoff-file>")
            .unwrap()
            .strip_prefix("slop ")
            .unwrap()
            .split_whitespace()
            .collect();
        t.env.remove("TEST_ORCA_CREATE_FAIL");
        let recovered = t.ok(&bot, &retry_args);
        assert_eq!(recovered["confirmed"], true, "{recovered}");
        assert!(t.state.join("live").exists());
    }

    // 2. Non-retryable execution_failed does not retry terminal create and preserves --note retry.
    {
        let name = "slopmeister-retry-note";
        let mut t = World::new(name);
        put(
            t.home
                .join(".config/slop/overlay/plots/slopmeister/plot.toml"),
            PLOT.replace("tasks = \"github\"", "tasks = \"vault\""),
        );
        put(
            t.root.join("vault/task.md"),
            "Mode: freeform\n\nRun from note.\n",
        );
        t.env
            .insert("TEST_ORCA_CREATE_FAIL", "execution_failed".into());
        let failed = t.error(
            &t.home,
            &[
                "launch",
                path(&t.repo),
                "slopmeister",
                name,
                "--tool",
                "codex",
                "--model",
                "fixture-model",
                "--note",
                "task.md",
                "--confirm-timeout",
                "3",
            ],
            "orca terminal create failed (execution_failed)",
        );
        let msg = failed["error"].as_str().unwrap();
        assert_eq!(
            text(t.state.join("calls"))
                .matches("terminal create")
                .count(),
            1,
            "non-retryable error must not retry terminal create"
        );
        assert!(msg.contains("no terminal observed in Orca"), "{msg}");
        assert!(msg.contains("--note task.md"), "{msg}");

        let retry_str = msg.split_once("retry: ").unwrap().1;
        let retry_args: Vec<&str> = retry_str
            .strip_prefix("slop ")
            .unwrap()
            .split_whitespace()
            .collect();
        t.env.remove("TEST_ORCA_CREATE_FAIL");
        let recovered = t.ok(&t.home, &retry_args);
        assert_eq!(recovered["confirmed"], true, "{recovered}");
    }

    // 3. Timeout (exit 124) where a terminal appears in Orca leaves `.orca` and `pending.json` unbound and asks to inspect Orca.
    {
        let name = "slopmeister-retry-timeout";
        let mut t = World::new(name);
        t.env
            .insert("TEST_ORCA_CREATE_FAIL", "timeout_with_terminal".into());
        let failed = t.error(
            &t.home,
            &[
                "launch",
                path(&t.repo),
                "slopmeister",
                name,
                "--tool",
                "codex",
                "--model",
                "fixture-model",
                "--confirm-timeout",
                "3",
            ],
            "orca terminal create failed (timeout)",
        );
        let msg = failed["error"].as_str().unwrap();
        assert_eq!(
            text(t.state.join("calls"))
                .matches("terminal create")
                .count(),
            1
        );
        assert!(
            msg.contains("terminal term_fixture observed in Orca (not bound)")
                && msg.contains("inspect Orca terminals")
                && !msg.contains("--confirm")
                && !msg.contains("--redispatch"),
            "{msg}"
        );
        assert!(
            !t.state.join(format!("{name}.orca")).exists(),
            "must not adopt unverified terminal into .orca"
        );
        assert!(
            read(t.config(&t.ws).join("pending.json"))
                .get("terminal")
                .is_none(),
            "must not bind unverified terminal into pending.json"
        );
    }

    // 4. Post-confirmation watch::enroll failure must suggest --confirm, never --redispatch.
    {
        let name = "slopmeister-post-confirm";
        let mut t = World::new(name);
        let (bot, _guard) = manager(&mut t);
        let control =
            slop_core::api::lock::Lock::acquire(&bot.join(".slopmeister-tmp/worker-watch/control"))
                .unwrap();
        let failed = t.error(
            &bot,
            &[
                "launch",
                path(&t.repo),
                "slopmeister",
                name,
                "--tool",
                "codex",
                "--model",
                "fixture-model",
                "--managed-by",
                "bot:sample",
                "--confirm-timeout",
                "3",
            ],
            "watch control busy or unsafe",
        );
        let msg = failed["error"].as_str().unwrap();
        assert!(
            msg.contains("terminal term_fixture confirmed")
                && msg.contains("--confirm")
                && msg.contains("--managed-by bot:sample")
                && !msg.contains("--redispatch"),
            "{msg}"
        );
        drop(control);
        let retry_str = msg.split_once("retry: ").unwrap().1;
        let retry_args: Vec<&str> = retry_str
            .strip_prefix("slop ")
            .unwrap()
            .split_whitespace()
            .collect();
        let confirmed = t.ok(&bot, &retry_args);
        assert_eq!(confirmed["confirmed"], true, "{confirmed}");
        assert_eq!(
            text(t.state.join("calls"))
                .matches("terminal create")
                .count(),
            1
        );
    }
}

#[test]
fn wrong_input_refuses_before_workspace_creation() {
    let name = "slopmeister-wrong";
    let mut t = World::new(name);
    // 1. Invalid --set value refuses before creating workspace or branch.
    let bad_set = t.launch(&["--tool", "codex", "--set", "security="]);
    assert_eq!(bad_set["ok"], false, "{bad_set}");
    assert!(!t.ws.exists());
    assert!(
        t.git(&t.repo, &["branch", "--list", name]).is_empty(),
        "branch must not be created on refusal"
    );

    // 2. Unreachable Orca refuses before creating workspace or branch.
    let saved_orca = t
        .env
        .insert("PLOT_SESSION_ORCA", "/nonexistent-orca".into());
    let no_orca = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert!(
        no_orca["ok"] == false
            && no_orca["error"]
                .as_str()
                .is_some_and(|e| e.contains("Orca")),
        "{no_orca}"
    );
    assert!(!t.ws.exists());
    assert!(t.git(&t.repo, &["branch", "--list", name]).is_empty());
    t.env.insert("PLOT_SESSION_ORCA", saved_orca.unwrap());

    // 3. Malformed Orca repo list (missing `repos` array) refuses before creating workspace or branch.
    let bad_orca = t.root.join("bad-repo-list-orca");
    executable(&bad_orca, "#!/bin/sh\necho '{\"ok\":true,\"result\":{}}'\n");
    let saved_orca = t.env.insert("PLOT_SESSION_ORCA", path(&bad_orca).into());
    let malformed = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert!(
        malformed["ok"] == false
            && malformed["error"]
                .as_str()
                .is_some_and(|e| e.contains("unreadable Orca repositories")),
        "{malformed}"
    );
    assert!(!t.ws.exists());
    assert!(t.git(&t.repo, &["branch", "--list", name]).is_empty());
    t.env.insert("PLOT_SESSION_ORCA", saved_orca.unwrap());

    // 4. Conflicting live terminal record refuses before creating workspace or branch.
    put(t.state.join(format!("{name}.orca")), "term_fixture\n");
    put(t.state.join("live"), "");
    let active = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert!(
        active["ok"] == false
            && active["error"]
                .as_str()
                .is_some_and(|e| e.contains("workspace already active")),
        "{active}"
    );
    assert!(!t.ws.exists());
    assert!(t.git(&t.repo, &["branch", "--list", name]).is_empty());
}

#[test]
fn busy_owner_roster_retries_before_refusal() {
    let name = "slopmeister-roster";
    let t = World::new(name);
    let state_dir = t.home.join(".local/state/slop");
    private_dir(&state_dir);
    let lock_path = state_dir.join("roster.lock");

    // Transiently held exclusive roster lock is retried inside the launcher and succeeds.
    let held = slop_core::api::lock::Lock::acquire(&lock_path).unwrap();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(250));
        drop(held);
    });
    let ok = t.launch(&["--tool", "codex", "--preflight"]);
    releaser.join().unwrap();
    assert_eq!(ok["ok"], true, "{ok}");
    assert!(!t.ws.exists());

    // Persistently held exclusive roster lock refuses cleanly after retry window without creating anything.
    let _held = slop_core::api::lock::Lock::acquire(&lock_path).unwrap();
    let refused = t.launch(&["--tool", "codex", "--preflight"]);
    assert!(
        refused["ok"] == false
            && refused["error"]
                .as_str()
                .is_some_and(|e| e.contains("owner roster busy or unsafe")),
        "{refused}"
    );
    assert!(!t.ws.exists());
}
