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
    t.error(&bot, &add, "--push-branch");
    let retarget = |branch| [&add[..], &["--push-branch", branch]].concat();
    let extra_state = t
        .config(&ws.join(".slopmeister-repos/extra"))
        .join("state.json");
    let mut expected = read(&extra_state);
    t.ok(&bot, &retarget("feature/x"));
    expected["ship_target"]["push"] = "feature/x".into();
    assert_eq!(read(&extra_state), expected);
    assert_eq!(status(), 3);
    let written = extra_state.metadata().unwrap().ino();
    t.ok(&bot, &retarget("feature/x"));
    let refused = |branch, why| {
        let before = fs::read(&extra_state).unwrap();
        t.error(&bot, &retarget(branch), why);
        assert_eq!(fs::read(&extra_state).unwrap(), before);
    };
    refused("main", "unsafe push branch");
    refused("a..b", "git");
    assert_eq!(extra_state.metadata().unwrap().ino(), written);
    let saved = text(&extra_state);
    let mut changed = expected.clone();
    changed["shipping"] = "deny".into();
    put(&extra_state, changed.to_string());
    refused("feature/y", "companion changed");
    put(&extra_state, saved);
    let foreign = t.target("foreign");
    t.git(&foreign, &["branch", name]);
    let mut other = retarget("feature/x");
    other[6] = path(&foreign);
    t.error(&bot, &other, "task branch exists");
    assert_eq!(status(), 3);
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
    assert_eq!(read(&extra_state)["ship_target"]["push"], "feature/x");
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
    // 60 seconds, only against a hang.
    for _ in 0..1200 {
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
        let args = [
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
        ];
        t.error(&t.home, &args, "--issue-id <n>");
        assert!(!t.ws.exists());
        t.kickoff = "";
        let failed = t.error(
            &t.home,
            &args,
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
            wait_start.elapsed() < std::time::Duration::from_secs(60),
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
fn failed_pin_keeps_workspace_branch_and_slot_and_recovers() {
    use std::time::{Duration, Instant};

    let stall_err =
        |t: &World, args: &[&str], wait: &Path, hook: &mut dyn FnMut(&Path)| -> String {
            let lp = t.home.join(".local/state/slop/launch-index.lock");
            private_dir(lp.parent().unwrap());
            let lock = slop_core::api::lock::Lock::acquire(&lp).unwrap();
            let mut cmd = Command::new(SLOP);
            cmd.current_dir(&t.home)
                .env_clear()
                .envs(&t.env)
                .arg("--json")
                .args(args)
                .args(["--tool", "codex", "--confirm-timeout", "3"]);
            let mut child = cmd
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
            let deadline = Instant::now() + Duration::from_secs(60);
            while !wait.is_file() {
                if let Some(st) = child.try_wait().unwrap() {
                    panic!(
                        "launch exited ({st}): {}",
                        String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout)
                    );
                }
                assert!(Instant::now() < deadline, "missing {}", wait.display());
                std::thread::sleep(Duration::from_millis(10));
            }
            hook(&lp);
            drop(lock);
            let out = child.wait_with_output().unwrap();
            assert!(!out.status.success(), "{out:?}");
            serde_json::from_slice::<Value>(&out.stdout).unwrap()["error"]
                .as_str()
                .unwrap()
                .into()
        };
    let break_lock = |lp: &Path| {
        // slop waits for this lock and creates it again when it is missing, so replace it in one step.
        let link = lp.with_extension("link");
        std::os::unix::fs::symlink("/nonexistent-pin-target", &link).unwrap();
        fs::rename(link, lp).unwrap();
    };
    let ok = |t: &World, args: &[&str]| {
        let mut a = args.to_vec();
        if !a.contains(&"--confirm") && a[0] != "workspace" && !(a[0] == "slot" && a[1] == "down") {
            a.extend(["--tool", "codex", "--confirm-timeout", "3"]);
        }
        let v = t.reply(&t.home, &a);
        assert_eq!(v["ok"], true, "{v}");
    };
    let reset_state = |t: &World| {
        let _ = fs::remove_dir_all(&t.state);
        private_dir(&t.state);
    };

    // 1. Fresh worktree (hidden files) & `--directory` + removed release: keep all files, no `--redispatch`.
    let wt_name = "slopmeister-pin-keep-wt";
    let mut t = World::new(wt_name);
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    t.git(&t.repo, &["config", "status.showUntrackedFiles", "no"]);
    let (rels, cur) = (
        t.home.join(".local/share/slop/releases"),
        t.home.join(".local/share/slop/current"),
    );
    let r1 = fs::read_link(&cur)
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let r2 = release(
        &t.home,
        b"#!/bin/sh\n# r2\nexec \"$TEST_SLOP\" \"$@\"\n",
        false,
    );
    let r3 = release(
        &t.home,
        b"#!/bin/sh\n# r3\nexec \"$TEST_SLOP\" \"$@\"\n",
        false,
    );
    let rp = path(&t.repo).to_owned();
    let wt_state = t
        .repo
        .join(".git/worktrees")
        .join(wt_name)
        .join("slopmeister-config/state.json");
    let err = stall_err(
        &t,
        &["launch", &rp, "slopmeister", wt_name],
        &wt_state,
        &mut |_| {
            put(t.ws.join("extra-NOTES.md"), "keep-notes\n");
            put(t.ws.join("hidden.txt"), "keep-hidden\n");
            fs::remove_dir_all(rels.join(&r1)).unwrap();
            fs::remove_file(&cur).unwrap();
            std::os::unix::fs::symlink(format!("releases/{r2}"), &cur).unwrap();
        },
    );
    assert!(
        err.contains("the workspace and branch were kept")
            && err.contains("nothing was deleted")
            && err.contains("cannot continue on this build")
            && !err.contains("--redispatch"),
        "{err}"
    );
    assert_eq!(text(t.ws.join("extra-NOTES.md")), "keep-notes\n");
    assert_eq!(text(t.ws.join("hidden.txt")), "keep-hidden\n");
    assert!(
        t.git(&t.repo, &["branch", "--list", wt_name])
            .contains(wt_name)
    );

    let dir_name = "slopmeister-pin-keep-dir";
    let dir_ws = t.root.join("sessions").join(dir_name);
    t.env.insert("TEST_WS", path(&dir_ws).into());
    let err = stall_err(
        &t,
        &["launch", "slopmeister", dir_name, "--directory"],
        &dir_ws.join(".slopmeister-config/state.json"),
        &mut |_| {
            put(dir_ws.join("user-added.txt"), "keep-dir\n");
            fs::remove_dir_all(rels.join(&r2)).unwrap();
            fs::remove_file(&cur).unwrap();
            std::os::unix::fs::symlink(format!("releases/{r3}"), &cur).unwrap();
        },
    );
    assert!(
        err.contains("the workspace was kept")
            && err.contains("nothing was deleted")
            && err.contains("cannot continue on this build")
            && !err.contains("--redispatch"),
        "{err}"
    );
    assert_eq!(text(dir_ws.join("user-added.txt")), "keep-dir\n");

    // 2. Release-intact pin failures: normal, `--confirm`, `--repository`, `dispatch`, reuse stop, `--directory`, slot.
    let lp = t.home.join(".local/state/slop/launch-index.lock");
    let norm = "slopmeister-pin-cont-wt";
    let norm_ws = t.repo.join(".worktrees").join(norm);
    t.env.insert("TEST_WS", path(&norm_ws).into());
    let norm_state = t
        .repo
        .join(".git/worktrees")
        .join(norm)
        .join("slopmeister-config/state.json");
    let err = stall_err(
        &t,
        &["launch", &rp, "slopmeister", norm],
        &norm_state,
        &mut |p| break_lock(p),
    );
    assert!(
        err.contains("nothing was deleted") && err.contains("--redispatch"),
        "{err}"
    );
    fs::remove_file(&lp).unwrap();
    ok(&t, &["launch", &rp, "slopmeister", norm, "--redispatch"]);

    let refs_dir = t.home.join(".local/state/slop/launch-refs");
    fs::set_permissions(&refs_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let cerr = t.reply(&t.home, &["launch", &rp, "slopmeister", norm, "--confirm"])["error"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::set_permissions(&refs_dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        cerr.contains("existing terminal left unchanged")
            && cerr.contains("--confirm")
            && !cerr.contains("--redispatch")
            && !cerr.contains("no terminal started"),
        "{cerr}"
    );
    ok(&t, &["launch", &rp, "slopmeister", norm, "--confirm"]);

    let stopped = t.root.join("reuse-stopped");
    executable(
        t.tools.join("lsof"),
        format!("#!/bin/sh\ntouch \"{}\"\nexit 0\n", path(&stopped)),
    );
    let err = stall_err(
        &t,
        &["launch", &rp, "slopmeister", norm, "--redispatch"],
        &stopped,
        &mut |p| break_lock(p),
    );
    assert!(
        err.contains("previous worker stopped")
            && err.contains("nothing was deleted")
            && !err.contains("kept unchanged"),
        "{err}"
    );
    fs::remove_file(&lp).unwrap();
    executable(
        t.tools.join("lsof"),
        "#!/bin/sh\nif test -f \"$PLOT_SESSION_STATE_DIR/live\"; then\n  printf 'p%s\\nc%s\\nn%s\\n' \"$TEST_PID\" \"${TEST_TOOL:-codex}\" \"$TEST_WS\"\nfi\nexit 0\n",
    );

    reset_state(&t);
    let comp_repo = t.target("pin-comp");
    let comp = "slopmeister-pin-comp";
    t.env.insert(
        "TEST_WS",
        path(&t.repo.join(".worktrees").join(comp)).into(),
    );
    let err = stall_err(
        &t,
        &[
            "launch",
            &rp,
            "slopmeister",
            comp,
            "--repository",
            path(&comp_repo),
        ],
        &t.repo
            .join(".git/worktrees")
            .join(comp)
            .join("slopmeister-config/state.json"),
        &mut |p| break_lock(p),
    );
    assert!(
        err.contains("requested companions were not attached")
            && err.contains("slop workspace repository add")
            && err.contains(path(&comp_repo)),
        "{err}"
    );
    fs::remove_file(&lp).unwrap();

    let sess_dir = t.root.join("sessions");
    let dlock = slop_core::api::lock::Lock::acquire(&lp).unwrap();
    let dchild = Command::new(SLOP)
        .current_dir(&t.home)
        .env_clear()
        .envs(&t.env)
        .args(["--json", "dispatch", "codex", "pin-test"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let disp_ws = loop {
        if let Some(p) = fs::read_dir(&sess_dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| {
                p.file_name().is_some_and(|n| {
                    n.to_string_lossy()
                        .starts_with("dispatcher-pin-test-codex-")
                }) && p.join(".slopmeister-config/state.json").is_file()
            })
        {
            break p;
        }
        assert!(
            Instant::now() < deadline,
            "dispatcher state.json not written"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    break_lock(&lp);
    drop(dlock);
    let dout = dchild.wait_with_output().unwrap();
    let derr = serde_json::from_slice::<Value>(&dout.stdout).unwrap()["error"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        derr.contains("slop workspace remove")
            && derr.contains("slop dispatch")
            && !derr.contains("slop launch"),
        "{derr}"
    );
    fs::remove_file(&lp).unwrap();
    ok(&t, &["workspace", "remove", path(&disp_ws)]);

    let dir2 = "slopmeister-pin-cont-dir";
    let dir2_ws = t.root.join("sessions").join(dir2);
    t.env.insert("TEST_WS", path(&dir2_ws).into());
    let err = stall_err(
        &t,
        &["launch", "slopmeister", dir2, "--directory"],
        &dir2_ws.join(".slopmeister-config/state.json"),
        &mut |p| break_lock(p),
    );
    assert!(
        err.contains("nothing was deleted") && err.contains("--directory --redispatch"),
        "{err}"
    );
    fs::remove_file(&lp).unwrap();
    ok(
        &t,
        &["launch", "slopmeister", dir2, "--directory", "--redispatch"],
    );

    let slots = t.home.join("slots");
    t.env.insert("SLOT_STATE_DIR", path(&slots).into());
    let base = free_ports();
    put(
        t.home
            .join(".config/slop/overlay/plots/slopmeister/plot.toml"),
        PLOT.replace(
            "none = true",
            &format!("max = 2\n[slots.ports]\nAPP_PORT = {base}"),
        ),
    );
    for (n, sname, slot_up) in [
        ("1", "slopmeister-pin-slot-a", false),
        ("2", "slopmeister-pin-slot-b", true),
    ] {
        reset_state(&t);
        let sws = t.repo.join(".worktrees").join(sname);
        t.env.insert("TEST_WS", path(&sws).into());
        let err = stall_err(
            &t,
            &["slot", "up", &rp, "slopmeister", sname, "--slot", n],
            &sws.join(".slot.env"),
            &mut |p| break_lock(p),
        );
        assert!(
            err.contains("the workspace, branch and slot were kept")
                && err.contains("nothing was deleted")
                && err.contains("--redispatch"),
            "{err}"
        );
        fs::remove_file(&lp).unwrap();
        if slot_up {
            ok(
                &t,
                &[
                    "slot",
                    "up",
                    &rp,
                    "slopmeister",
                    sname,
                    "--slot",
                    n,
                    "--redispatch",
                ],
            );
        } else {
            ok(&t, &["launch", &rp, "slopmeister", sname, "--redispatch"]);
        }
        assert!(slots.join(format!("slopmeister-slot{n}")).is_dir());
    }
    reset_state(&t);
    ok(
        &t,
        &["slot", "down", &rp, "slopmeister", "slopmeister-pin-slot-b"],
    );
    let s3 = "slopmeister-pin-slot-c";
    let sws3 = t.repo.join(".worktrees").join(s3);
    t.env.insert("TEST_WS", path(&sws3).into());
    let _ = stall_err(
        &t,
        &["slot", "up", &rp, "slopmeister", s3, "--slot", "2"],
        &sws3.join(".slot.env"),
        &mut |p| break_lock(p),
    );
    fs::remove_file(&lp).unwrap();
    ok(&t, &["slot", "down", &rp, "slopmeister", s3]);
    assert!(!sws3.exists() && !slots.join("slopmeister-slot2").exists());
}

#[test]
fn slot_down_releases_slot_when_final_index_retire_fails() {
    let name = "slopmeister-slot-retire-fail";
    let mut t = World::new(name);
    let slots = t.home.join("slots");
    t.env.insert("SLOT_STATE_DIR", path(&slots).into());
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let base = free_ports();
    put(
        t.home
            .join(".config/slop/overlay/plots/slopmeister/plot.toml"),
        PLOT.replace(
            "none = true",
            &format!("max = 1\n[slots.ports]\nAPP_PORT = {base}"),
        ),
    );
    let comp = t.target("slot-comp");
    let rp = path(&t.repo).to_owned();
    let up = t.reply(
        &t.home,
        &[
            "slot",
            "up",
            &rp,
            "slopmeister",
            name,
            "--slot",
            "1",
            "--repository",
            path(&comp),
            "--tool",
            "codex",
            "--confirm-timeout",
            "3",
        ],
    );
    assert_eq!(up["ok"], true, "{up}");
    let real_git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .unwrap();
    let lp = t.home.join(".local/state/slop/launch-index.lock");
    let armed = t.root.join("arm-slot-down-index-fail");
    put(&armed, "1");
    executable(
        t.tools.join("git"),
        format!(
            "#!/bin/sh\n\"{}\" \"$@\"\nrc=$?\nif [ \"$rc\" -eq 0 ] && [ \"$1\" = \"worktree\" ] && [ \"$2\" = \"remove\" ] && [ -f \"{}\" ]; then\n  rm -f \"{}\" \"{}\"\n  ln -s /nonexistent-slot-retire \"{}\"\nfi\nexit \"$rc\"\n",
            path(&real_git),
            path(&armed),
            path(&armed),
            path(&lp),
            path(&lp)
        ),
    );
    let _ = fs::remove_file(t.state.join("live"));
    let comp_down = t.reply(&t.home, &["slot", "down", &rp, "slopmeister", name]);
    let cerr = comp_down["error"].as_str().unwrap();
    assert!(
        comp_down["ok"] == false
            && cerr.contains("slop slot down")
            && !cerr.contains("slop workspace remove")
            && t.ws.is_dir()
            && slots.join("slopmeister-slot1").is_dir(),
        "{comp_down}"
    );
    fs::remove_file(&lp).unwrap();
    put(&armed, "1");
    let down = t.reply(&t.home, &["slot", "down", &rp, "slopmeister", name]);
    fs::remove_file(t.tools.join("git")).unwrap();
    let err = down["error"].as_str().unwrap();
    assert!(
        down["ok"] == false
            && err.contains("launch index unsafe:")
            && err.contains("slop workspace forget")
            && !err.contains("slot release also failed"),
        "{down}"
    );
    assert!(!t.ws.exists() && !slots.join("slopmeister-slot1").exists());
    fs::remove_file(&lp).unwrap();
    assert_eq!(
        t.reply(&t.home, &["workspace", "forget", path(&t.ws)])["ok"],
        true
    );
    assert_eq!(
        read(t.home.join(".local/state/slop/launch-index.json"))["refs"],
        json!({})
    );
}

/// A retired workspace with one companion. Both repositories track the same files.
fn tracked_pair(name: &str) -> (World, [PathBuf; 2]) {
    let mut t = World::new(name);
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let companion = t.target("companion");
    for repo in [&t.repo, &companion] {
        for file in [
            "AGENTS.md",
            "edited",
            "same",
            "left/out",
            ".claude/settings.local.json",
        ] {
            put(repo.join(file), "tracked\n");
        }
        t.git(repo, &["add", "-A"]);
        t.git(repo, &["commit", "-qm", "files"]);
    }
    let launched = t.launch(&["--tool", "codex", "--repository", path(&companion)]);
    assert_eq!(launched["ok"], true, "{launched}");
    let _ = fs::remove_file(t.state.join("live"));
    let trees = [
        t.ws.clone(),
        t.ws.join(".slopmeister-repos").join("companion"),
    ];
    (t, trees)
}

/// The file holds an edit that `git status` does not show. Removal must refuse and keep it.
fn keeps_hidden_edit(t: &World, tree: &Path, file: &str, error: &str) {
    let edit = format!("edit of {file}\n");
    if let Some(dir) = tree.join(file).parent() {
        fs::create_dir_all(dir).unwrap();
    }
    // A plain write keeps the mode, so only the content differs.
    fs::write(tree.join(file), &edit).unwrap();
    assert_eq!(t.git(tree, &["status", "--porcelain"]), "");
    let reply = t.error(&t.home, &["workspace", "remove", path(&t.ws)], error);
    assert_eq!(text(tree.join(file)), edit, "{reply}");
}

#[test]
fn workspace_remove_keeps_an_edit_behind_a_git_flag() {
    let (t, trees) = tracked_pair("slopmeister-flagged-edit");
    for tree in &trees {
        for flag in ["assume-unchanged", "skip-worktree"] {
            t.git(tree, &["update-index", &format!("--{flag}"), "edited"]);
            keeps_hidden_edit(&t, tree, "edited", "git status hides: edited");
            put(tree.join("edited"), "tracked\n");
            t.git(tree, &["update-index", &format!("--no-{flag}"), "edited"]);
        }
        // The launch record covers a delivered file.
        let delivered = text(tree.join("AGENTS.md"));
        t.git(tree, &["update-index", "--assume-unchanged", "AGENTS.md"]);
        keeps_hidden_edit(&t, tree, "AGENTS.md", "workspace configuration changed");
        fs::write(tree.join("AGENTS.md"), delivered).unwrap();
        // Sparse checkout never sets this flag, so a missing file is a deletion.
        t.git(tree, &["update-index", "--assume-unchanged", "same"]);
        fs::remove_file(tree.join("same")).unwrap();
        let remove = ["workspace", "remove", path(&t.ws)];
        t.error(&t.home, &remove, "git status hides: same");
        // A flag alone is no edit, and sparse checkout leaves files out.
        t.git(tree, &["update-index", "--assume-unchanged", "same"]);
        put(tree.join("same"), "tracked\n");
        t.git(tree, &["update-index", "--skip-worktree", "left/out"]);
        fs::remove_file(tree.join("left/out")).unwrap();
    }
    t.ok(&t.home, &["workspace", "remove", path(&t.ws)]);
    assert!(!t.ws.exists());
}

#[test]
fn workspace_remove_keeps_edited_tracked_local_settings() {
    let (t, trees) = tracked_pair("slopmeister-local-settings");
    let file = ".claude/settings.local.json";
    for tree in &trees {
        keeps_hidden_edit(&t, tree, file, &format!("git status hides: {file}"));
        put(tree.join(file), "tracked\n");
    }
    t.ok(&t.home, &["workspace", "remove", path(&t.ws)]);
    assert!(!t.ws.exists());
}

#[test]
fn lost_release_folder_still_allows_upgrade_and_removal() {
    let mut t = World::new("slopmeister-lost-release");
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
    let first = t.launch(&["--tool", "codex"]);
    assert_eq!(first["ok"], true, "{first}");
    let state = t.config(&t.ws).join("state.json");
    let data = t.home.join(".local/share/slop");
    let lose = |t: &World, script: &[u8]| {
        let old = read(&state)["release"].as_str().unwrap().to_owned();
        fs::remove_file(data.join("current")).unwrap();
        let next = release(&t.home, script, true);
        let folder = data.join("releases").join(old);
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        (next, folder)
    };
    let (next, old) = lose(&t, b"#!/bin/sh\n# second\nexec \"$TEST_SLOP\" \"$@\"\n");
    let refuses = || {
        let refused = t.launch(&["--tool", "codex", "--redispatch"]);
        let error = refused["error"].as_str().unwrap_or_default();
        assert!(error.contains("binary digest mismatch"), "{refused}");
    };
    refuses();
    executable(old.join("slop"), "#!/bin/sh\n# changed\n");
    refuses();
    fs::remove_dir_all(old).unwrap();
    let upgraded = t.launch(&["--tool", "codex", "--redispatch", "--upgrade"]);
    assert_eq!(upgraded["ok"], true, "{upgraded}");
    assert_eq!(read(&state)["release"], next);

    lose(&t, b"#!/bin/sh\n# third\nexec \"$TEST_SLOP\" \"$@\"\n");
    let _ = fs::remove_file(t.state.join("live"));
    let remove = ["workspace", "remove", path(&t.ws)];
    put(t.ws.join("notes.txt"), "keep me");
    t.error(&t.home, &remove, "unsaved work");
    assert_eq!(text(t.ws.join("notes.txt")), "keep me");
    fs::remove_file(t.ws.join("notes.txt")).unwrap();
    t.ok(&t.home, &remove);
    assert!(!t.ws.exists());
}
