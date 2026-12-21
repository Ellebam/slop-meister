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
fn repin_changes_tool_profile_and_gate() {
    let name = "slopmeister-repin";
    let mut t = World::new(name);
    private_dir(&t.root.join("claude/projects"));
    let second = t.target("companion");
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let first = t.launch(&[
        "--tool",
        "codex",
        "--model",
        "gpt-6.2-sol",
        "--repository",
        path(&second),
        "--",
        "--no-alt-screen",
    ]);
    assert_eq!(first["ok"], true, "{first}");

    let ws = &t.ws;
    let companion = ws.join(".slopmeister-repos/companion");
    let note = ws.join(format!("{name}-NOTES.md"));
    put(&note, "keep these notes across tool switch\n");
    put(ws.join("work.txt"), "branch work\n");
    t.git(ws, &["add", "work.txt"]);
    t.git(ws, &["commit", "-qm", "work"]);
    let head = t.git(ws, &["rev-parse", "HEAD"]);
    let old_digest = read(t.config(ws).join("state.json"))["spine_digest"].clone();

    // Update host spine.toml to add a custom gate for slopmeister.
    put(
        t.home.join(".config/slop/spine.toml"),
        "[plot.slopmeister.gate]\ncommand = [\"/usr/bin/true\"]\ntimeout_s = 60\n",
    );

    // Preflight with --repin previews old and new without mutating state or stopping live worker.
    let pre = t.launch(&[
        "--redispatch",
        "--repin",
        "--preflight",
        "--tool",
        "claude",
        "--model",
        "claude-opus-5-6",
        "--set",
        "support.tool=codex",
        "--set",
        "end_reviewer.tool=claude",
        "--",
        "--effort",
        "max",
    ]);
    assert_eq!(pre["ok"], true, "{pre}");
    assert_eq!(pre["result"]["repin"]["changed"], true);
    assert_eq!(pre["result"]["repin"]["old"]["worker"]["tool"], "codex");
    assert_eq!(pre["result"]["repin"]["new"]["worker"]["tool"], "claude");
    assert_eq!(pre["result"]["repin"]["new"]["worker"]["effort"], "max");
    assert_eq!(pre["result"]["repin"]["new"]["support"]["tool"], "codex");
    assert_eq!(
        pre["result"]["repin"]["new"]["end_reviewer"]["tool"],
        "claude"
    );
    assert_eq!(
        pre["result"]["repin"]["new"]["gate"]["command"],
        json!(["/usr/bin/true"])
    );
    assert_eq!(
        read(t.config(ws).join("state.json"))["spine_digest"],
        old_digest
    );
    assert!(t.state.join("live").exists());

    // Actual --redispatch --repin switches to Claude with new model, effort, support, end_reviewer and gate.
    t.env.insert("TEST_TOOL", "claude".into());
    t.env.insert("TEST_MODEL", "claude-opus-5-6".into());
    let repinned = t.launch(&[
        "--redispatch",
        "--repin",
        "--tool",
        "claude",
        "--model",
        "claude-opus-5-6",
        "--set",
        "support.tool=codex",
        "--set",
        "end_reviewer.tool=claude",
        "--",
        "--effort",
        "max",
    ]);
    assert_eq!(repinned["ok"], true, "{repinned}");
    assert_eq!(repinned["result"]["tool"], "claude");
    assert_eq!(
        repinned["result"]["repin"]["old"]["worker"]["tool"],
        "codex"
    );
    assert_eq!(
        repinned["result"]["repin"]["new"]["worker"]["tool"],
        "claude"
    );
    assert_eq!(
        repinned["result"]["repin"]["new"]["worker"]["effort"],
        "max"
    );
    assert_eq!(
        repinned["result"]["repin"]["new"]["support"]["tool"],
        "codex"
    );
    assert_eq!(
        repinned["result"]["repin"]["new"]["end_reviewer"]["tool"],
        "claude"
    );
    assert_eq!(
        repinned["result"]["repin"]["new"]["gate"]["command"],
        json!(["/usr/bin/true"])
    );

    // Branch, notes, state.json, companion state, and slop spine explain reflect the re-pin.
    assert_eq!(t.git(ws, &["branch", "--show-current"]), name);
    assert_eq!(t.git(ws, &["rev-parse", "HEAD"]), head);
    assert_eq!(text(&note), "keep these notes across tool switch\n");

    let primary_state = read(t.config(ws).join("state.json"));
    let new_digest = primary_state["spine_digest"].clone();
    assert_ne!(new_digest, old_digest);
    assert_eq!(primary_state["tool"], "claude");
    assert!(primary_state.get("worker").is_none());
    assert_eq!(primary_state["native"], json!([]));
    assert_eq!(primary_state["repins"].as_array().unwrap().len(), 1);
    assert_eq!(
        primary_state["repins"][0]["old"]["spine_digest"],
        old_digest
    );
    assert_eq!(
        primary_state["repins"][0]["new"]["spine_digest"],
        new_digest
    );

    let comp_state = read(t.config(&companion).join("state.json"));
    assert_eq!(comp_state["spine_digest"], new_digest);
    assert_eq!(comp_state["tool"], "claude");
    assert_eq!(comp_state["native"], json!([]));
    assert!(comp_state.get("worker").is_none());
    assert_eq!(comp_state["repins"].as_array().unwrap().len(), 1);

    for member in [ws, &companion] {
        t.ok(
            &t.home,
            &["workspace", "check", "--verify-only", path(member)],
        );
    }

    let explained = t.ok(ws, &["spine", "explain"]);
    assert_eq!(explained["roles"]["worker"]["tool"], "claude");
    assert_eq!(explained["roles"]["worker"]["effort"], "max");
    assert_eq!(explained["roles"]["support"]["tool"], "codex");
    assert_eq!(explained["roles"]["end_reviewer"]["tool"], "claude");
    assert_eq!(explained["gate"]["command"], json!(["/usr/bin/true"]));
    assert_eq!(explained["repins"].as_array().unwrap().len(), 1);

    // A later plain --redispatch (without --repin) keeps the newly pinned Claude profile.
    let plain = t.launch(&["--redispatch"]);
    assert_eq!(plain["ok"], true, "{plain}");
    assert_eq!(plain["result"]["tool"], "claude");
    assert!(plain["result"].get("repin").is_none());
    assert_eq!(
        read(t.config(ws).join("state.json"))["repins"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // A no-op --repin does not append a duplicate history entry.
    let noop = t.launch(&[
        "--redispatch",
        "--repin",
        "--tool",
        "claude",
        "--model",
        "claude-opus-5-6",
        "--set",
        "support.tool=codex",
        "--set",
        "end_reviewer.tool=claude",
        "--",
        "--effort",
        "max",
    ]);
    assert_eq!(noop["ok"], true, "{noop}");
    assert_eq!(
        read(t.config(ws).join("state.json"))["repins"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn repin_refuses_without_flag_and_invalid_profile() {
    let name = "slopmeister-refuse";
    let mut t = World::new(name);
    private_dir(&t.root.join("claude/projects"));

    // Flag help explicitly states that --repin is operator-ordered.
    let help = t
        .cmd(&t.home, SLOP)
        .args(["launch", "--help"])
        .output()
        .unwrap();
    assert!(help.status.success(), "{help:?}");
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(
        help_text.contains("--repin") && help_text.contains("Operator-ordered"),
        "{help_text}"
    );

    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let first = t.launch(&["--tool", "codex", "--model", "gpt-6.2-sol"]);
    assert_eq!(first["ok"], true, "{first}");

    let ws = &t.ws;
    let note = ws.join(format!("{name}-NOTES.md"));
    put(&note, "untouched notes\n");
    let state_path = t.config(ws).join("state.json");
    let lock_path = t.config(ws).join("spine.lock.toml");
    let initial_state = text(&state_path);
    let initial_lock = text(&lock_path);

    // Without --repin, every profile or worker change is refused before anything changes.
    for (args, expected) in [
        (
            &["--redispatch", "--tool", "claude"][..],
            "pinned worker mismatch",
        ),
        (
            &["--redispatch", "--model", "gpt-6.2-astra"][..],
            "pinned worker mismatch",
        ),
        (
            &["--redispatch", "--profile", "default"][..],
            "cannot change the pinned spine profile",
        ),
        (
            &["--redispatch", "--set", "support.tool=claude"][..],
            "cannot change the pinned spine profile",
        ),
        (
            &["--redispatch", "--kind", "routine"][..],
            "redispatch only supports --tier default <reason>",
        ),
        (
            &["--redispatch", "--tier", "light", "small"][..],
            "redispatch only supports --tier default <reason>",
        ),
        (
            &["--redispatch", "--", "-c", "model_reasoning_effort=\"low\""][..],
            "pinned worker mismatch",
        ),
    ] {
        let reply = t.launch(args);
        assert!(
            reply["ok"] == false
                && reply["error"]
                    .as_str()
                    .is_some_and(|e| e.contains(expected)),
            "{args:?} => {reply}"
        );
    }

    // With --repin, invalid new profiles/tools/gates are refused before anything changes.
    for (args, expected) in [
        (
            &["--redispatch", "--repin", "--profile", "nonexistent"][..],
            "unknown profile",
        ),
        (
            &["--redispatch", "--repin", "--set", "security=bogus"][..],
            "invalid security level",
        ),
        (
            &[
                "--redispatch",
                "--repin",
                "--set",
                "end_reviewer.effort=low",
            ][..],
            "strong model",
        ),
        (
            &[
                "--redispatch",
                "--repin",
                "--tool",
                "codex",
                "--set",
                "worker.tool=claude",
            ][..],
            "profile and client disagree",
        ),
        (
            &["--redispatch", "--repin", "--set", "stability=high"][..],
            "Missing mutation gate",
        ),
        (
            &["--redispatch", "--repin", "--set", "support.tool=bogus"][..],
            "unavailable",
        ),
    ] {
        let reply = t.launch(args);
        assert!(
            reply["ok"] == false
                && reply["error"]
                    .as_str()
                    .is_some_and(|e| e.contains(expected)),
            "{args:?} => {reply}"
        );
    }

    // OpenCode refuses malformed model names and missing provider references before anything changes.
    executable(t.tools.join("opencode"), "#!/bin/sh\nexit 0\n");
    let bad_oc_model = t.launch(&[
        "--redispatch",
        "--repin",
        "--tool",
        "opencode",
        "--model",
        "no-provider-slash",
    ]);
    assert!(
        bad_oc_model["ok"] == false
            && bad_oc_model["error"]
                .as_str()
                .is_some_and(|e| e.contains("OpenCode needs provider/model")),
        "{bad_oc_model}"
    );
    let oc_cfg = t.home.join(".config/opencode/opencode.json");
    put(&oc_cfg, r#"{"apiKey":"{env:MISSING_OPENCODE_KEY}"}"#);
    let missing_oc_ref = t.launch(&["--redispatch", "--repin", "--tool", "opencode"]);
    assert!(
        missing_oc_ref["ok"] == false
            && missing_oc_ref["error"]
                .as_str()
                .is_some_and(|e| e.contains("missing or unsafe OpenCode reference file")),
        "{missing_oc_ref}"
    );
    fs::remove_file(&oc_cfg).unwrap();

    // Paused target tool in models.toml refuses before anything changes.
    let models = t.home.join(".config/slopmeister/models.toml");
    put(
        &models,
        "[pause.claude]\nreason='quota'\nuntil=2099-01-01T00:00:00Z\n",
    );
    let paused = t.launch(&["--redispatch", "--repin", "--tool", "claude"]);
    assert!(
        paused["ok"] == false
            && paused["error"]
                .as_str()
                .is_some_and(|e| e.contains("claude is paused")),
        "{paused}"
    );
    fs::remove_file(&models).unwrap();

    // Foreign agy config refuses before anything changes.
    executable(t.tools.join("agy"), "#!/bin/sh\nexit 0\n");
    put(ws.join("GEMINI.md"), "foreign\n");
    let foreign = t.launch(&["--redispatch", "--repin", "--tool", "agy"]);
    assert!(
        foreign["ok"] == false
            && foreign["error"]
                .as_str()
                .is_some_and(|e| e.contains("foreign agy")),
        "{foreign}"
    );
    fs::remove_file(ws.join("GEMINI.md")).unwrap();

    // Release mismatch refuses --repin without --upgrade, and succeeds with --upgrade.
    fs::remove_file(t.home.join(".local/share/slop/current")).unwrap();
    let next_release = release(
        &t.home,
        b"#!/bin/sh\n# next-for-repin\nexec \"$TEST_SLOP\" \"$@\"\n",
        true,
    );
    let mismatch = t.launch(&["--redispatch", "--repin", "--tool", "claude"]);
    assert!(
        mismatch["ok"] == false
            && mismatch["error"]
                .as_str()
                .is_some_and(|e| e.contains("--repin requires --upgrade")),
        "{mismatch}"
    );

    // Every refusal left live worker, state.json, spine.lock.toml, and notes completely untouched.
    assert!(t.state.join("live").exists());
    assert_eq!(text(&state_path), initial_state);
    assert_eq!(text(&lock_path), initial_lock);
    assert_eq!(text(&note), "untouched notes\n");

    // Weekly and proof role limits refuse disallowed tool/re-pin changes.
    let mut weekly_state = read(&state_path);
    weekly_state["weekly_update"] = json!(true);
    put(&state_path, weekly_state.to_string());
    let weekly_refused = t.launch(&["--redispatch", "--repin", "--upgrade", "--tool", "codex"]);
    assert!(
        weekly_refused["ok"] == false
            && weekly_refused["error"]
                .as_str()
                .is_some_and(|e| e.contains("weekly roles require Claude")),
        "{weekly_refused}"
    );

    let mut proof_state = read(&state_path);
    proof_state["weekly_update"] = json!(false);
    proof_state["run"] = json!("proof");
    put(&state_path, proof_state.to_string());
    let proof_refused = t.launch(&["--redispatch", "--repin", "--upgrade", "--tool", "claude"]);
    assert!(
        proof_refused["ok"] == false
            && proof_refused["error"]
                .as_str()
                .is_some_and(|e| e.contains("cannot re-pin proof or dispatcher session")),
        "{proof_refused}"
    );

    // Restore original state and verify --repin --upgrade succeeds across release bump.
    put(&state_path, &initial_state);
    t.env.insert("TEST_TOOL", "claude".into());
    t.env.insert("TEST_MODEL", "claude-opus-5-6".into());
    let upgraded = t.launch(&[
        "--redispatch",
        "--repin",
        "--upgrade",
        "--tool",
        "claude",
        "--model",
        "claude-opus-5-6",
    ]);
    assert_eq!(upgraded["ok"], true, "{upgraded}");
    assert_eq!(read(&state_path)["release"], next_release);
    assert_eq!(read(&state_path)["tool"], "claude");
}

#[test]
fn repin_picks_up_gate_set_later() {
    let name = "nogate-worker";
    let mut t = World::new(name);
    t.ws = t.repo.join(".worktrees").join(name);
    t.env.insert("TEST_WS", path(&t.ws).into());
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let config = t.home.join(".config/slop");
    put(
        config.join("overlay/plots/nogate/plot.toml"),
        PLOT.replace("shipping = \"allow\"", "shipping = \"deny\""),
    );
    for file in Path::new(ROOT)
        .join("assets/plots/slopmeister")
        .read_dir()
        .unwrap()
    {
        let file = file.unwrap();
        if file.file_name() != "plot.toml" {
            put(
                config.join("overlay/plots/nogate").join(file.file_name()),
                text(file.path()),
            );
        }
    }

    let launch = |args: &[&str]| {
        t.reply(
            &t.home,
            &[
                &[
                    "launch",
                    path(&t.repo),
                    "nogate",
                    name,
                    "--confirm-timeout",
                    "3",
                ][..],
                args,
            ]
            .concat(),
        )
    };

    // Launch without a gate configured for `nogate`.
    let first = launch(&["--tool", "codex", "--model", "gpt-6.2-sol"]);
    assert_eq!(first["ok"], true, "{first}");
    let ws = &t.ws;
    assert!(t.ok(ws, &["spine", "explain"])["gate"].is_null());

    // Add a gate for `nogate` in host spine.toml later.
    put(
        config.join("spine.toml"),
        "[plot.nogate.gate]\ncommand = [\"/usr/bin/true\"]\ntimeout_s = 60\n",
    );

    // Plain --redispatch keeps the original gate-less pin.
    let plain = launch(&["--redispatch"]);
    assert_eq!(plain["ok"], true, "{plain}");
    assert!(t.ok(ws, &["spine", "explain"])["gate"].is_null());

    // --redispatch --repin picks up the gate set later and records old -> new.
    let repinned = launch(&["--redispatch", "--repin"]);
    assert_eq!(repinned["ok"], true, "{repinned}");
    assert!(repinned["result"]["repin"]["old"]["gate"].is_null());
    assert_eq!(
        repinned["result"]["repin"]["new"]["gate"]["command"],
        json!(["/usr/bin/true"])
    );
    let explained = t.ok(ws, &["spine", "explain"]);
    assert_eq!(explained["gate"]["command"], json!(["/usr/bin/true"]));
    assert_eq!(explained["repins"].as_array().unwrap().len(), 1);
    assert!(explained["repins"][0]["old"]["gate"].is_null());
    assert_eq!(
        explained["repins"][0]["new"]["gate"]["command"],
        json!(["/usr/bin/true"])
    );

    // The newly picked-up gate actually runs via `slop spine gate`.
    t.ok(ws, &["candidate", "freeze"]);
    t.ok(ws, &["spine", "gate"]);

    // Also prove a shipping-allowed workspace pinned without a gate refuses plain redispatch
    // and picks up the configured gate with --repin.
    let ship_name = "slopmeister-nogate";
    let mut s = World::new(ship_name);
    s.env.insert("TEST_TOOL", "codex".into());
    s.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let created = s.launch(&["--tool", "codex", "--model", "gpt-6.2-sol"]);
    assert_eq!(created["ok"], true, "{created}");
    let dir = s.config(&s.ws);
    let lock_path = dir.join("spine.lock.toml");
    let state_path = dir.join("state.json");
    let mut locked: toml::Table = toml::from_str(&text(&lock_path)).unwrap();
    locked.remove("gate");
    let stripped = toml::to_string(&locked).unwrap();
    put(&lock_path, &stripped);
    let mut st = read(&state_path);
    st["spine_digest"] = json!(sha256(&stripped));
    put(&state_path, st.to_string());

    let plain_ship = s.launch(&["--redispatch"]);
    assert!(
        plain_ship["ok"] == false
            && plain_ship["error"]
                .as_str()
                .is_some_and(|e| e.contains("Missing standard gate")),
        "{plain_ship}"
    );
    put(
        s.home.join(".config/slop/spine.toml"),
        "[plot.slopmeister.gate]\ncommand = [\"/usr/bin/true\"]\ntimeout_s = 60\n",
    );
    let repin_ship = s.launch(&["--redispatch", "--repin"]);
    assert_eq!(repin_ship["ok"], true, "{repin_ship}");
    assert!(repin_ship["result"]["repin"]["old"]["gate"].is_null());
    assert_eq!(
        repin_ship["result"]["repin"]["new"]["gate"]["command"],
        json!(["/usr/bin/true"])
    );
}

#[test]
fn repin_busy_guard_upgrade_trust_and_opencode_tier_edge_cases() {
    let name = "slopmeister-edge";
    let mut t = World::new(name);
    private_dir(&t.root.join("claude/projects"));
    let second = t.target("companion");
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let first = t.launch(&[
        "--tool",
        "codex",
        "--model",
        "gpt-6.2-sol",
        "--repository",
        path(&second),
    ]);
    assert_eq!(first["ok"], true, "{first}");

    let ws = &t.ws;
    let companion = ws.join(".slopmeister-repos/companion");

    // 1. A busy companion spine.guard must refuse --repin BEFORE stopping the live worker.
    let guard =
        slop_core::api::lock::Lock::acquire(&t.config(&companion).join("spine.guard")).unwrap();
    let busy = t.launch(&[
        "--redispatch",
        "--repin",
        "--tool",
        "claude",
        "--model",
        "claude-opus-5-6",
    ]);
    assert!(
        busy["ok"] == false
            && busy["error"]
                .as_str()
                .is_some_and(|e| e.contains("workspace busy")),
        "{busy}"
    );
    assert!(t.state.join("live").exists());
    assert_eq!(read(t.config(ws).join("state.json"))["tool"], "codex");
    drop(guard);

    // 2. Switch Codex -> Claude, upgrade under Claude, then switch back Claude -> Codex.
    t.env.insert("TEST_TOOL", "claude".into());
    t.env.insert("TEST_MODEL", "claude-opus-5-6".into());
    let to_claude = t.launch(&[
        "--redispatch",
        "--repin",
        "--tool",
        "claude",
        "--model",
        "claude-opus-5-6",
    ]);
    assert_eq!(to_claude["ok"], true, "{to_claude}");

    fs::remove_file(t.home.join(".local/share/slop/current")).unwrap();
    let next_release = release(
        &t.home,
        b"#!/bin/sh\n# upgraded-under-claude\nexec \"$TEST_SLOP\" \"$@\"\n",
        true,
    );
    let upgraded_claude = t.launch(&["--redispatch", "--upgrade"]);
    assert_eq!(upgraded_claude["ok"], true, "{upgraded_claude}");
    assert_eq!(
        read(t.config(ws).join("state.json"))["release"],
        next_release
    );

    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let back_to_codex = t.launch(&[
        "--redispatch",
        "--repin",
        "--tool",
        "codex",
        "--model",
        "gpt-6.2-sol",
    ]);
    assert_eq!(back_to_codex["ok"], true, "{back_to_codex}");
    assert_eq!(read(t.config(ws).join("state.json"))["tool"], "codex");

    // 3. Switching to OpenCode when a stale .tier file exists must not reject confirmation.
    let oc_bin = t.tools.join("opencode");
    executable(
        &oc_bin,
        r#"#!/bin/sh
if [ "$1" = "session" ] && [ "$2" = "list" ]; then
    printf '[{"id":"00000000-0000-4000-8000-000000000002","directory":"%s","created":9999999999999}]\n' "$TEST_WS"
    exit 0
fi
if [ "$1" = "export" ] && [ "$2" = "00000000-0000-4000-8000-000000000002" ]; then
    printf '{"info":{"id":"00000000-0000-4000-8000-000000000002","directory":"%s"},"messages":[{"info":{"role":"user"},"parts":[{"type":"text","text":"Mode: freeform\\n\\nCheck it."}]},{"info":{"role":"assistant","providerID":"p","modelID":"m"}}]}\n' "$TEST_WS"
    exit 0
fi
exit 0
"#,
    );
    put(
        t.state.join(format!("{name}.tier")),
        r#"{"tier":"light","kind":"routine","reason":"","model":"gpt-6.1-terra","branches":["slopmeister-edge"]}"#,
    );
    t.env.insert("TEST_TOOL", "opencode".into());
    let to_oc = t.launch(&[
        "--redispatch",
        "--repin",
        "--tool",
        "opencode",
        "--model",
        "p/m",
    ]);
    assert_eq!(to_oc["ok"], true, "{to_oc}");
    assert_eq!(read(t.config(ws).join("state.json"))["tool"], "opencode");

    // 4. Ordinary OpenCode --redispatch (without --repin) keeps working even if a companion has opencode.json.
    put(companion.join("opencode.json"), "{}");
    let plain_oc = t.launch(&["--redispatch"]);
    assert_eq!(plain_oc["ok"], true, "{plain_oc}");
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
fn upgrade_migrates_long_codex_gate_root() {
    let name = "slopmeister-285-long-codex-name";
    assert!(name.len() > 20);
    let mut t = World::new(name);
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let first = t.launch(&["--tool", "codex"]);
    assert_eq!(first["ok"], true, "{first}");

    let current_gate = slop_spine::receipt::gate_root(&t.home, name).unwrap();
    let suffix = current_gate
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .strip_prefix(".slop-gate-.")
        .unwrap();
    let legacy_gate = t.home.join(format!(".slop-gate-~{suffix}"));
    let current_str = current_gate.to_str().unwrap();
    let legacy_str = legacy_gate.to_str().unwrap();

    // Simulate a workspace created before #299 with the legacy tilde gate root in `.codex/config.toml`.
    let codex_cfg = t.ws.join(".codex/config.toml");
    let before = text(&codex_cfg);
    assert!(before.contains(current_str), "{before}");
    let legacy_cfg = before.replace(current_str, legacy_str);
    assert!(legacy_cfg.contains(legacy_str) && !legacy_cfg.contains(current_str));
    fs::write(&codex_cfg, &legacy_cfg).unwrap();
    let state_path = t.config(&t.ws).join("state.json");
    let mut state = read(&state_path);
    state["files"][".codex/config.toml"][0] =
        json!(slop_core::api::hex::sha256(legacy_cfg.as_bytes()));
    slop_core::api::state::save(&state_path, &state).unwrap();
    t.ok(
        &t.home,
        &["workspace", "check", "--verify-only", path(&t.ws)],
    );

    // Upgrade to a newer release and verify `.codex/config.toml` replaces the tilde gate root.
    fs::remove_file(t.home.join(".local/share/slop/current")).unwrap();
    let next = release(
        &t.home,
        b"#!/bin/sh\n# upgraded-285\nexec \"$TEST_SLOP\" \"$@\"\n",
        true,
    );
    let upgraded = t.launch(&["--tool", "codex", "--redispatch", "--upgrade"]);
    assert_eq!(upgraded["ok"], true, "{upgraded}");
    assert_eq!(read(&state_path)["release"], next);

    let after = text(&codex_cfg);
    let parsed: toml::Value = toml::from_str(&after).unwrap();
    let roots: Vec<&str> = parsed["sandbox_workspace_write"]["writable_roots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let gate_entries: Vec<&str> = roots
        .iter()
        .copied()
        .filter(|r| r.contains(".slop-gate-"))
        .collect();
    assert_eq!(gate_entries, vec![current_str], "{after}");
    assert!(!after.contains(legacy_str), "{after}");
    t.ok(
        &t.home,
        &["workspace", "check", "--verify-only", path(&t.ws)],
    );
}

#[test]
fn launch_succeeds_during_long_workspace_remove_and_short_index_collision() {
    let mut t = World::new("slopmeister-remove-slow");
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let ws_a = t.ws.clone();
    let launched_a = t.launch(&["--tool", "codex"]);
    assert_eq!(launched_a["ok"], true, "{launched_a}");
    // Mark Worker A inactive so `workspace remove` can proceed.
    let _ = fs::remove_file(t.state.join("live"));

    // Locate real `git` before wrapping it in `t.tools/git` to deterministically block `worktree remove`.
    let real_git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git on PATH");
    let marker = t.root.join("removing.marker");
    let fifo = t.root.join("release.fifo");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    executable(
        t.tools.join("git"),
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"worktree\" ] && [ \"$2\" = \"remove\" ] && [ -e \"{}\" ]; then\n  : > \"{}\"\n  read _ < \"{}\"\nfi\nexec \"{}\" \"$@\"\n",
            path(&fifo),
            path(&marker),
            path(&fifo),
            path(&real_git)
        ),
    );

    // Start slow removal of Worker A on a background thread.
    let env_remove = t.env.clone();
    let home_remove = t.home.clone();
    let ws_a_remove = ws_a.clone();
    let remover = std::thread::spawn(move || {
        let out = Command::new(SLOP)
            .env_clear()
            .envs(&env_remove)
            .current_dir(&home_remove)
            .args(["--json", "workspace", "remove", path(&ws_a_remove)])
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("remove output: {out:?}"));
        assert_eq!(v["ok"], true, "{v}");
        v
    });

    // Wait until `workspace remove` is genuinely paused inside `git worktree remove`.
    let wait_start = std::time::Instant::now();
    while !marker.exists() {
        assert!(
            wait_start.elapsed() < std::time::Duration::from_secs(15),
            "timed out waiting for slow git worktree remove to start"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    // Launch Worker B while Worker A's removal is blocked mid-flight.
    let ws_b = t.repo.join(".worktrees/slopmeister-during-remove");
    t.ws = ws_b.clone();
    t.env.insert("TEST_WS", path(&ws_b).into());
    let launched_b = t.launch(&["--tool", "codex"]);
    assert_eq!(launched_b["ok"], true, "{launched_b}");
    t.ok(
        &t.home,
        &["workspace", "check", "--verify-only", path(&ws_b)],
    );

    // Release the FIFO so Worker A's removal finishes cleanly.
    fs::write(&fifo, "go\n").unwrap();
    let removed = remover.join().unwrap();
    assert_eq!(removed["result"]["removed"], true, "{removed}");
    assert!(!ws_a.exists(), "Worker A directory remained");
    fs::remove_file(&fifo).unwrap();
    fs::remove_file(t.tools.join("git")).unwrap();

    let state_dir = t.home.join(".local/state/slop");
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 1);
    let _ = fs::remove_file(t.state.join("live"));

    // Short `launch-index.lock` collision: hold for 250ms and verify Worker C waits and succeeds.
    let lock_path = state_dir.join("launch-index.lock");
    let held = slop_core::api::lock::Lock::acquire(&lock_path).unwrap();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(250));
        drop(held);
    });
    let ws_c = t.repo.join(".worktrees/slopmeister-after-short-lock");
    t.ws = ws_c.clone();
    t.env.insert("TEST_WS", path(&ws_c).into());
    let launched_c = t.launch(&["--tool", "codex"]);
    releaser.join().unwrap();
    assert_eq!(launched_c["ok"], true, "{launched_c}");
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 2);
    let _ = fs::remove_file(t.state.join("live"));

    // Recovery after a deletion whose final `pin::removed` failed: `workspace forget` retires the ref.
    let ws_d = t.repo.join(".worktrees/slopmeister-forget-recover");
    t.ws = ws_d.clone();
    t.env.insert("TEST_WS", path(&ws_d).into());
    let launched_d = t.launch(&["--tool", "codex"]);
    assert_eq!(launched_d["ok"], true, "{launched_d}");
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 3);
    t.git(&t.repo, &["worktree", "remove", "--force", path(&ws_d)]);
    assert!(!ws_d.exists());
    // Orphaned launch ref remains until `workspace forget` retires it.
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 3);
    let forgotten = t.ok(&t.home, &["workspace", "forget", path(&ws_d)]);
    assert_eq!(forgotten["forgotten"], json!(ws_d), "{forgotten}");
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 2);

    // Unsafe symlink at launch-index.lock refuses preflight and fresh launch before creating a worktree.
    fs::remove_file(&lock_path).unwrap();
    let decoy = t.root.join("decoy-lock");
    put(&decoy, "");
    symlink(&decoy, &lock_path).unwrap();
    let ws_e = t.repo.join(".worktrees/slopmeister-unsafe-lock");
    t.ws = ws_e.clone();
    t.env.insert("TEST_WS", path(&ws_e).into());
    let preflight_err = t.launch(&["--tool", "codex", "--preflight"]);
    assert_eq!(preflight_err["ok"], false, "{preflight_err}");
    assert!(
        preflight_err["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("launch index unsafe:")),
        "{preflight_err}"
    );
    let fresh_err = t.launch(&["--tool", "codex"]);
    assert_eq!(fresh_err["ok"], false, "{fresh_err}");
    assert!(
        fresh_err["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("launch index unsafe:")),
        "{fresh_err}"
    );
    assert!(!ws_e.exists(), "unsafe lock created a worktree");
}

#[test]
fn workspace_remove_retry_recovers_absent_companion_reference() {
    let mut t = World::new("slopmeister-companion-remove");
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let companion_repo = t.target("companion");
    let launched = t.launch(&["--tool", "codex", "--repository", path(&companion_repo)]);
    assert_eq!(launched["ok"], true, "{launched}");
    let companion_ws = t.ws.join(".slopmeister-repos/companion");
    assert!(companion_ws.is_dir());
    let state_dir = t.home.join(".local/state/slop");
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 2);
    let _ = fs::remove_file(t.state.join("live"));

    // Inject a failure right after Git deletes the companion worktree so `pin::removed` fails
    // with the companion directory gone and its launch reference still present.
    let real_git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git on PATH");
    let lock_path = state_dir.join("launch-index.lock");
    let decoy = t.root.join("decoy-companion-lock");
    put(&decoy, "");
    let armed = t.root.join("arm-companion-fail");
    put(&armed, "1");
    executable(
        t.tools.join("git"),
        format!(
            "#!/bin/sh\n\"{}\" \"$@\"\nrc=$?\nif [ \"$rc\" -eq 0 ] && [ \"$1\" = \"worktree\" ] && [ \"$2\" = \"remove\" ] && [ -f \"{}\" ]; then\n  rm -f \"{}\" \"{}\"\n  ln -s \"{}\" \"{}\"\nfi\nexit \"$rc\"\n",
            path(&real_git),
            path(&armed),
            path(&armed),
            path(&lock_path),
            path(&decoy),
            path(&lock_path),
        ),
    );

    let first = t.error(
        &t.home,
        &["workspace", "remove", path(&t.ws)],
        "launch index unsafe:",
    );
    assert_eq!(first["ok"], false, "{first}");
    assert!(!companion_ws.exists(), "companion directory should be gone");
    assert!(t.ws.is_dir(), "primary workspace should remain");
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 2);

    // Clear the injected lock fault and retry the exact same `workspace remove <primary>`.
    fs::remove_file(&lock_path).unwrap();
    fs::remove_file(t.tools.join("git")).unwrap();
    let retried = t.ok(&t.home, &["workspace", "remove", path(&t.ws)]);
    assert_eq!(retried["removed"], true, "{retried}");
    assert!(!t.ws.exists(), "primary directory should be removed");
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 0);
    let snap = read(state_dir.join("launch-index.json"));
    assert_eq!(snap["refs"], json!({}));
}

#[test]
fn removed_release_during_launch_rolls_back_only_created_workspace() {
    let name = "slopmeister-removed-release";
    let mut t = World::new(name);
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let releases = t.home.join(".local/share/slop/releases");
    let current_link = t.home.join(".local/share/slop/current");
    let old_id = fs::read_link(&current_link)
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let old_dir = releases.join(&old_id);

    // 1. Fresh worktree launch whose selected release disappears before `Pin::record`:
    // launcher rolls back only the worktree and branch it created, prints no raw deletion
    // commands, and repeating the exact launch succeeds on the replacement release.
    let next_id = release(
        &t.home,
        b"#!/bin/sh\n# replacement-release\nexec \"$TEST_SLOP\" \"$@\"\n",
        false,
    );
    let real_git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git on PATH");
    let armed = t.root.join("arm-remove-release");
    put(&armed, "1");
    executable(
        t.tools.join("git"),
        format!(
            "#!/bin/sh\n\"{}\" \"$@\"\nrc=$?\nif [ \"$rc\" -eq 0 ] && [ \"$1\" = \"worktree\" ] && [ \"$2\" = \"add\" ] && [ -f \"{}\" ]; then\n  rm -f \"{}\"\n  rm -rf \"{}\"\n  ln -sfn \"releases/{}\" \"{}\"\nfi\nexit \"$rc\"\n",
            path(&real_git),
            path(&armed),
            path(&armed),
            path(&old_dir),
            next_id,
            path(&current_link),
        ),
    );

    let failed = t.launch(&["--tool", "codex"]);
    fs::remove_file(t.tools.join("git")).unwrap();
    assert_eq!(failed["ok"], false, "{failed}");
    let err = failed["error"].as_str().unwrap();
    assert!(
        err.contains("selected release was removed during launch")
            && err.contains("unused workspace was removed, repeat the launch")
            && !err.contains("rm -rf")
            && !err.contains("--force")
            && !err.contains("branch -D"),
        "{err}"
    );
    assert!(!t.ws.exists(), "created worktree should be rolled back");
    assert!(
        !t.git(&t.repo, &["branch", "--list", name]).contains(name),
        "created branch should be rolled back"
    );
    assert!(
        !t.state.join("live").exists(),
        "no terminal or session may start on a missing release"
    );
    let state_dir = t.home.join(".local/state/slop");
    assert!(
        !state_dir.join("launch-refs").exists()
            || state_dir.join("launch-refs").read_dir().unwrap().count() == 0
    );

    let recovered = t.launch(&["--tool", "codex"]);
    assert_eq!(recovered["ok"], true, "{recovered}");
    assert_eq!(read(t.config(&t.ws).join("state.json"))["release"], next_id);
    t.ok(
        &t.home,
        &["workspace", "check", "--verify-only", path(&t.ws)],
    );

    // 2. Worktree with a pre-existing branch and local commit:
    // (a) fresh launch on an existing branch fails without deleting the branch;
    // (b) reused worktree (`--redispatch`) hitting removed release at `Pin::record` keeps the
    // worktree, branch, and local commit intact and prints no deletion command.
    let pre_branch = "slopmeister-preexisting-branch";
    t.git(&t.repo, &["checkout", "-b", pre_branch]);
    put(t.repo.join("preexisting.txt"), "keep-me\n");
    t.git(&t.repo, &["add", "preexisting.txt"]);
    t.git(&t.repo, &["commit", "-m", "local commit"]);
    let pre_commit = t.git(&t.repo, &["rev-parse", "HEAD"]);
    t.git(&t.repo, &["checkout", "main"]);
    let pre_fail = t.reply(
        &t.home,
        &[
            "launch",
            path(&t.repo),
            "slopmeister",
            pre_branch,
            "--tool",
            "codex",
        ],
    );
    assert_eq!(pre_fail["ok"], false, "{pre_fail}");
    assert_eq!(t.git(&t.repo, &["rev-parse", pre_branch]), pre_commit);

    put(t.ws.join("local.txt"), "local-work\n");
    t.git(&t.ws, &["add", "local.txt"]);
    t.git(&t.ws, &["commit", "-m", "worker local commit"]);
    let local_commit = t.git(&t.ws, &["rev-parse", "HEAD"]);
    let arm_reuse_wt = t.root.join("arm-reuse-wt");
    put(&arm_reuse_wt, "1");
    executable(
        t.tools.join("lsof"),
        format!(
            "#!/bin/sh\nif [ -f \"{}\" ]; then\n  rm -f \"{}\"\n  rm -rf \"{}\"\nfi\nexit 0\n",
            path(&arm_reuse_wt),
            path(&arm_reuse_wt),
            path(&releases.join(&next_id)),
        ),
    );
    let wt_reuse_fail = t.launch(&["--tool", "codex", "--redispatch"]);
    assert_eq!(wt_reuse_fail["ok"], false, "{wt_reuse_fail}");
    let wt_err = wt_reuse_fail["error"].as_str().unwrap();
    assert!(
        wt_err.contains("selected release was removed during launch")
            && wt_err.contains("existing workspace was kept unchanged")
            && !wt_err.contains("rm -rf")
            && !wt_err.contains("--force")
            && !wt_err.contains("branch -D"),
        "{wt_err}"
    );
    assert!(t.ws.is_dir(), "reused worktree must stay intact");
    assert_eq!(t.git(&t.repo, &["rev-parse", name]), local_commit);

    // 3. Folder session with a pre-existing file:
    // (a) fresh `--directory` refuses `workspace exists` and keeps the file;
    // (b) reused `--directory --redispatch --upgrade` whose target release vanishes mid-upgrade
    // keeps the file and succeeds when repeated on a replacement release;
    // (c) reused `--directory --redispatch` hitting `Pin::record` on a removed release keeps the
    // folder and file unchanged and prints no `rm -rf`.
    let dir_name = "slopmeister-dir-keep";
    let mut d = World::new(dir_name);
    d.env.insert("TEST_TOOL", "codex".into());
    d.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let dir_ws = d.root.join("sessions").join(dir_name);
    d.ws = dir_ws.clone();
    d.env.insert("TEST_WS", path(&dir_ws).to_owned());
    put(dir_ws.join("keep.txt"), "existing-user-file\n");
    let dir_exists = d.reply(
        &d.home,
        &[
            "launch",
            "slopmeister",
            dir_name,
            "--directory",
            "--tool",
            "codex",
        ],
    );
    assert_eq!(dir_exists["ok"], false, "{dir_exists}");
    assert!(
        dir_exists["error"]
            .as_str()
            .unwrap()
            .contains("workspace exists"),
        "{dir_exists}"
    );
    assert_eq!(
        fs::read_to_string(dir_ws.join("keep.txt")).unwrap(),
        "existing-user-file\n"
    );
    fs::remove_dir_all(&dir_ws).unwrap();

    let dir_ok = d.reply(
        &d.home,
        &[
            "launch",
            "slopmeister",
            dir_name,
            "--directory",
            "--tool",
            "codex",
            "--confirm-timeout",
            "3",
        ],
    );
    assert_eq!(dir_ok["ok"], true, "{dir_ok}");
    put(dir_ws.join("keep.txt"), "existing-user-file\n");

    let d_releases = d.home.join(".local/share/slop/releases");
    let d_current = d.home.join(".local/share/slop/current");
    fs::remove_file(&d_current).unwrap();
    let third_id = release(
        &d.home,
        b"#!/bin/sh\n# third-release\nexec \"$TEST_SLOP\" \"$@\"\n",
        true,
    );
    let fourth_id = release(
        &d.home,
        b"#!/bin/sh\n# fourth-release\nexec \"$TEST_SLOP\" \"$@\"\n",
        false,
    );
    let arm_upgrade = d.root.join("arm-upgrade-remove");
    put(&arm_upgrade, "1");
    executable(
        d.tools.join("lsof"),
        format!(
            "#!/bin/sh\nif [ -f \"{}\" ]; then\n  rm -f \"{}\"\n  rm -rf \"{}\"\n  ln -sfn \"releases/{}\" \"{}\"\nfi\nif test -f \"$PLOT_SESSION_STATE_DIR/live\"; then\n  printf 'p%s\\nc%s\\nn%s\\n' \"$TEST_PID\" \"${{TEST_TOOL:-codex}}\" \"$TEST_WS\"\nfi\nexit 0\n",
            path(&arm_upgrade),
            path(&arm_upgrade),
            path(&d_releases.join(&third_id)),
            fourth_id,
            path(&d_current),
        ),
    );
    let upgrade_fail = d.reply(
        &d.home,
        &[
            "launch",
            "slopmeister",
            dir_name,
            "--directory",
            "--tool",
            "codex",
            "--confirm-timeout",
            "3",
            "--redispatch",
            "--upgrade",
        ],
    );
    assert_eq!(upgrade_fail["ok"], false, "{upgrade_fail}");
    assert_eq!(
        fs::read_to_string(dir_ws.join("keep.txt")).unwrap(),
        "existing-user-file\n"
    );
    let upgrade_repeat = d.reply(
        &d.home,
        &[
            "launch",
            "slopmeister",
            dir_name,
            "--directory",
            "--tool",
            "codex",
            "--confirm-timeout",
            "3",
            "--redispatch",
            "--upgrade",
        ],
    );
    assert_eq!(upgrade_repeat["ok"], true, "{upgrade_repeat}");
    assert_eq!(
        fs::read_to_string(dir_ws.join("keep.txt")).unwrap(),
        "existing-user-file\n"
    );
    assert_eq!(
        read(dir_ws.join(".slopmeister-config/state.json"))["release"],
        fourth_id
    );

    let arm_reuse_dir = d.root.join("arm-reuse-dir");
    put(&arm_reuse_dir, "1");
    executable(
        d.tools.join("lsof"),
        format!(
            "#!/bin/sh\nif [ -f \"{}\" ]; then\n  rm -f \"{}\"\n  rm -rf \"{}\"\nfi\nexit 0\n",
            path(&arm_reuse_dir),
            path(&arm_reuse_dir),
            path(&d_releases.join(&fourth_id)),
        ),
    );
    let dir_reuse_fail = d.reply(
        &d.home,
        &[
            "launch",
            "slopmeister",
            dir_name,
            "--directory",
            "--tool",
            "codex",
            "--confirm-timeout",
            "3",
            "--redispatch",
        ],
    );
    assert_eq!(dir_reuse_fail["ok"], false, "{dir_reuse_fail}");
    let dir_err = dir_reuse_fail["error"].as_str().unwrap();
    assert!(
        dir_err.contains("selected release was removed during launch")
            && dir_err.contains("existing workspace was kept unchanged")
            && !dir_err.contains("rm -rf")
            && !dir_err.contains("--force")
            && !dir_err.contains("branch -D"),
        "{dir_err}"
    );
    assert_eq!(
        fs::read_to_string(dir_ws.join("keep.txt")).unwrap(),
        "existing-user-file\n"
    );

    // 4. Fresh `--directory` launch hitting removed release before `Pin::record`:
    // (a) rolls back the freshly created folder, prints "unused workspace was removed, repeat the
    // launch" (no raw deletion commands), and repeating the exact launch succeeds;
    // (b) control: when the folder at that path was replaced with a different inode before
    // rollback, fails with "workspace replaced" and deletes nothing.
    use std::time::{Duration, Instant};
    let fresh_name = "slopmeister-dir-fresh-rb";
    let mut f = World::new(fresh_name);
    f.env.insert("TEST_TOOL", "codex".into());
    f.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let fresh_ws = f.root.join("sessions").join(fresh_name);
    f.ws = fresh_ws.clone();
    f.env.insert("TEST_WS", path(&fresh_ws).to_owned());
    let f_releases = f.home.join(".local/share/slop/releases");
    let f_current = f.home.join(".local/share/slop/current");
    let f_r1 = fs::read_link(&f_current)
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let f_r2 = release(
        &f.home,
        b"#!/bin/sh\n# fresh-dir-r2\nexec \"$TEST_SLOP\" \"$@\"\n",
        false,
    );
    let f_state_dir = f.home.join(".local/state/slop");
    private_dir(&f_state_dir);
    let idx_lock = slop_core::api::lock::Lock::acquire(&f_state_dir.join("launch-index.lock"))
        .expect("acquire launch-index.lock");
    let mut child = Command::new(SLOP)
        .current_dir(&f.home)
        .env_clear()
        .envs(&f.env)
        .args([
            "--json",
            "launch",
            "slopmeister",
            fresh_name,
            "--directory",
            "--tool",
            "codex",
            "--confirm-timeout",
            "3",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(f.kickoff.as_bytes())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !fresh_ws.join(".slopmeister-config/state.json").is_file() {
        assert!(
            Instant::now() < deadline,
            "fresh directory launch never wrote state.json"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    fs::remove_dir_all(f_releases.join(&f_r1)).unwrap();
    fs::remove_file(&f_current).unwrap();
    std::os::unix::fs::symlink(format!("releases/{f_r2}"), &f_current).unwrap();
    drop(idx_lock);
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    let fresh_fail: Value = serde_json::from_slice(&out.stdout).unwrap();
    let fresh_err = fresh_fail["error"].as_str().unwrap();
    assert!(
        fresh_err.contains("selected release was removed during launch")
            && fresh_err.contains("unused workspace was removed, repeat the launch")
            && !fresh_err.contains("rm -rf")
            && !fresh_err.contains("--force")
            && !fresh_err.contains("branch -D"),
        "{fresh_err}"
    );
    assert!(!fresh_ws.exists(), "fresh directory should be rolled back");
    let fresh_repeat = f.reply(
        &f.home,
        &[
            "launch",
            "slopmeister",
            fresh_name,
            "--directory",
            "--tool",
            "codex",
            "--confirm-timeout",
            "3",
        ],
    );
    assert_eq!(fresh_repeat["ok"], true, "{fresh_repeat}");
    assert_eq!(
        read(fresh_ws.join(".slopmeister-config/state.json"))["release"],
        f_r2
    );

    // Control (b): folder replaced between creation and rollback -> "workspace replaced",
    // nothing in the replacement folder is deleted.
    let rep_name = "slopmeister-dir-replaced";
    let rep_ws = f.root.join("sessions").join(rep_name);
    let idx_lock = slop_core::api::lock::Lock::acquire(&f_state_dir.join("launch-index.lock"))
        .expect("acquire launch-index.lock");
    let mut child = Command::new(SLOP)
        .current_dir(&f.home)
        .env_clear()
        .envs(&f.env)
        .args([
            "--json",
            "launch",
            "slopmeister",
            rep_name,
            "--directory",
            "--tool",
            "codex",
            "--confirm-timeout",
            "3",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(f.kickoff.as_bytes())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !rep_ws.join(".slopmeister-config/state.json").is_file() {
        assert!(
            Instant::now() < deadline,
            "replaced directory launch never wrote state.json"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let moved_aside = f.root.join("sessions/moved-aside-dir");
    fs::rename(&rep_ws, &moved_aside).unwrap();
    private_dir(&rep_ws);
    put(rep_ws.join("sentinel.txt"), "do-not-delete\n");
    fs::remove_dir_all(f_releases.join(&f_r2)).unwrap();
    drop(idx_lock);
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    let rep_fail: Value = serde_json::from_slice(&out.stdout).unwrap();
    let rep_err = rep_fail["error"].as_str().unwrap();
    assert!(
        rep_err.contains("selected release was removed during launch")
            && rep_err.contains("workspace replaced"),
        "{rep_err}"
    );
    assert_eq!(
        fs::read_to_string(rep_ws.join("sentinel.txt")).unwrap(),
        "do-not-delete\n"
    );
}

#[test]
fn rollback_worktree_preserves_new_file_and_new_commit() {
    use std::time::{Duration, Instant};

    // Case 1: file added inside the new worktree during the index-lock wait must stay intact.
    let name1 = "slopmeister-rb-new-file";
    let mut t = World::new(name1);
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let releases = t.home.join(".local/share/slop/releases");
    let current = t.home.join(".local/share/slop/current");
    let r1 = fs::read_link(&current)
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let r2 = release(
        &t.home,
        b"#!/bin/sh\n# rb-r2\nexec \"$TEST_SLOP\" \"$@\"\n",
        false,
    );
    let state_dir = t.home.join(".local/state/slop");
    private_dir(&state_dir);
    let lock = slop_core::api::lock::Lock::acquire(&state_dir.join("launch-index.lock")).unwrap();
    let mut child = Command::new(SLOP)
        .current_dir(&t.home)
        .env_clear()
        .envs(&t.env)
        .args([
            "--json",
            "launch",
            path(&t.repo),
            "slopmeister",
            name1,
            "--tool",
            "codex",
            "--confirm-timeout",
            "3",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(t.kickoff.as_bytes())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !t
        .repo
        .join(".git/worktrees")
        .join(name1)
        .join("slopmeister-config/state.json")
        .is_file()
    {
        assert!(Instant::now() < deadline, "state.json not written");
        std::thread::sleep(Duration::from_millis(10));
    }
    put(t.ws.join("user-added.txt"), "keep-me\n");
    fs::remove_dir_all(releases.join(&r1)).unwrap();
    fs::remove_file(&current).unwrap();
    std::os::unix::fs::symlink(format!("releases/{r2}"), &current).unwrap();
    drop(lock);
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    let reply1: Value = serde_json::from_slice(&out.stdout).unwrap();
    let err1 = reply1["error"].as_str().unwrap();
    assert!(
        err1.contains("automatic cleanup failed")
            && err1.contains("inspect the workspace before retrying"),
        "{err1}"
    );
    assert_eq!(
        fs::read_to_string(t.ws.join("user-added.txt")).unwrap(),
        "keep-me\n"
    );

    // Case 2: commit added on the new branch during the index-lock wait must stay reachable.
    let name2 = "slopmeister-rb-new-commit";
    let ws2 = t.repo.join(".worktrees").join(name2);
    let lock = slop_core::api::lock::Lock::acquire(&state_dir.join("launch-index.lock")).unwrap();
    let mut child = Command::new(SLOP)
        .current_dir(&t.home)
        .env_clear()
        .envs(&t.env)
        .args([
            "--json",
            "launch",
            path(&t.repo),
            "slopmeister",
            name2,
            "--tool",
            "codex",
            "--confirm-timeout",
            "3",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(t.kickoff.as_bytes())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !t
        .repo
        .join(".git/worktrees")
        .join(name2)
        .join("slopmeister-config/state.json")
        .is_file()
    {
        assert!(Instant::now() < deadline, "state.json not written");
        std::thread::sleep(Duration::from_millis(10));
    }
    put(ws2.join("committed.txt"), "keep-commit\n");
    t.git(&ws2, &["add", "committed.txt"]);
    t.git(&ws2, &["commit", "-m", "commit during wait"]);
    let new_commit = t.git(&ws2, &["rev-parse", "HEAD"]);
    fs::remove_dir_all(releases.join(&r2)).unwrap();
    drop(lock);
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    let reply2: Value = serde_json::from_slice(&out.stdout).unwrap();
    let err2 = reply2["error"].as_str().unwrap();
    assert!(
        err2.contains("automatic cleanup failed")
            && err2.contains("inspect the workspace before retrying"),
        "{err2}"
    );
    assert_eq!(t.git(&t.repo, &["rev-parse", name2]), new_commit);
}
