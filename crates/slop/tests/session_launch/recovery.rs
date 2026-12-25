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
    // Mail still goes to the inbox that the Python launcher saved.
    let inbox = t.state.join(format!("{name}.run"));
    put(&inbox, "run_first\n");
    let reply = t.launch(&[
        "--redispatch",
        "--tool",
        "codex",
        "--model",
        "fixture-model",
    ]);
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    assert_eq!(text(inbox), "run_first\n");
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
    let saved = text(&identity);
    let mut foreign = read(&identity);
    foreign["task"] = json!("other");
    put(&identity, foreign.to_string());
    assert_eq!(stop(&note)["error"], "foreign identity");
    put(&identity, saved);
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
            assert!(!rules.contains(".vault-git/bin/"));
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

    // Branch, notes, state.json, companion state, and ikarus spine explain reflect the re-pin.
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
    let no_oc_model = t.launch(&["--redispatch", "--repin", "--tool", "opencode"]);
    assert!(
        no_oc_model["ok"] == false
            && no_oc_model["error"]
                .as_str()
                .is_some_and(|e| e.contains("OpenCode needs a model") && e.contains("--model")),
        "{no_oc_model}"
    );
    let missing_oc_ref = t.launch(&[
        "--redispatch",
        "--repin",
        "--tool",
        "opencode",
        "--model",
        "fixture/model",
    ]);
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

    // The newly picked-up gate actually runs via `ikarus spine gate`.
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
    executable(&oc_bin, OPENCODE);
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

    // A saved number that OpenCode does not make restarts nothing.
    let saved = t.home.join(format!(
        ".local/state/slop/launch/{}.json",
        sha256(path(ws))
    ));
    let good = read(&saved);
    let mut bad = good.clone();
    bad["session_id"] = "ses_../0".into();
    put(&saved, bad.to_string());
    let refused = t.launch(&["--redispatch"]);
    assert_eq!(refused["error"], "unconfirmed task identity", "{refused}");
    put(&saved, good.to_string());

    // 5. A program that cannot run the start command is named before the worker stops.
    installed(&t.home, OLDER);
    let older = t.launch(&["--redispatch", "--upgrade"]);
    assert_eq!(older["ok"], true, "{older}");
    put(t.home.join("older"), "");
    let state = text(t.config(ws).join("state.json"));
    // First the installed program is the old one, then only the one of the workspace.
    for (args, way) in [
        (&["--redispatch", "--upgrade"][..], "`ikarus update`"),
        (&["--redispatch"], "--redispatch --upgrade"),
    ] {
        let refused = t.launch(args);
        assert!(
            refused["error"].as_str().is_some_and(|e| e.contains(way)),
            "{way}: {refused}"
        );
        assert!(t.state.join("live").exists());
        assert_eq!(text(t.config(ws).join("state.json")), state);
        installed(&t.home, "# newer");
    }
    let upgraded = t.launch(&["--redispatch", "--upgrade"]);
    assert_eq!(upgraded["ok"], true, "{upgraded}");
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
            "retry: ikarus launch",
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
            .strip_prefix("ikarus ")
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
        t.refuses_text(&args, "--issue-id <n>");
        assert!(!t.ws.exists());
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

        // There is nothing to confirm, so the reply names the restart at once.
        let confirm = ["launch", path(&t.repo), "slopmeister", name, "--confirm"];
        let refused = t.error(&t.home, &confirm, "has no open terminal");
        let error = refused["error"].as_str().unwrap();
        assert!(error.contains("--redispatch"), "{error}");
        assert!(!error.contains("--confirm"), "{error}");

        let retry_str = msg.split_once("retry: ").unwrap().1;
        let retry_args: Vec<&str> = retry_str
            .strip_prefix("ikarus ")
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
            .strip_prefix("ikarus ")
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

    // Recovery after a deletion whose last step failed: `workspace forget` retires the ref.
    let ws_d = t.repo.join(".worktrees/slopmeister-forget-recover");
    t.ws = ws_d.clone();
    t.env.insert("TEST_WS", path(&ws_d).into());
    let launched_d = t.launch(&["--tool", "codex"]);
    assert_eq!(launched_d["ok"], true, "{launched_d}");
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 2);
    t.git(&t.repo, &["worktree", "remove", "--force", path(&ws_d)]);
    assert!(!ws_d.exists());
    // Orphaned launch ref remains until `workspace forget` retires it.
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 2);
    let forgotten = t.ok(&t.home, &["workspace", "forget", path(&ws_d)]);
    assert_eq!(forgotten["forgotten"], json!(ws_d), "{forgotten}");
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 1);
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

    // Inject a failure right after Git deletes the companion worktree so the removal of its reference fails
    // with the companion directory gone and its launch reference still present.
    let real_git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git on PATH");
    let refs = state_dir.join("launch-refs");
    executable(
        t.tools.join("git"),
        format!(
            "#!/bin/sh\n\"{}\" \"$@\"\nrc=$?\nif [ \"$1 $2\" = \"worktree remove\" ]; then chmod 755 \"{}\"; fi\nexit \"$rc\"\n",
            path(&real_git),
            path(&refs),
        ),
    );

    let first = t.error(
        &t.home,
        &["workspace", "remove", path(&t.ws)],
        "Repeat the command",
    );
    assert_eq!(first["ok"], false, "{first}");
    assert!(!companion_ws.exists(), "companion directory should be gone");
    assert!(t.ws.is_dir(), "primary workspace should remain");
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 2);

    // Clear the injected fault and retry the exact same `workspace remove <primary>`.
    fs::set_permissions(&refs, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_file(t.tools.join("git")).unwrap();
    let retried = t.ok(&t.home, &["workspace", "remove", path(&t.ws)]);
    assert_eq!(retried["removed"], true, "{retried}");
    assert!(!t.ws.exists(), "primary directory should be removed");
    assert_eq!(state_dir.join("launch-refs").read_dir().unwrap().count(), 0);
}

#[test]
fn slot_down_finishes_when_a_reference_cannot_go() {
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
    let refs = t.home.join(".local/state/slop/launch-refs");
    let mode = |mode| fs::set_permissions(&refs, fs::Permissions::from_mode(mode)).unwrap();
    executable(
        t.tools.join("git"),
        format!(
            "#!/bin/sh\n\"{}\" \"$@\"\nrc=$?\nif [ \"$1 $2\" = \"worktree remove\" ]; then chmod 755 \"{}\"; fi\nexit \"$rc\"\n",
            path(&real_git),
            path(&refs)
        ),
    );
    let _ = fs::remove_file(t.state.join("live"));
    // First the reference of the companion stays, then the one of the primary.
    let down = ["slot", "down", &rp, "slopmeister", name];
    t.error(&t.home, &down, "Repeat the command");
    assert!(t.ws.is_dir() && slots.join("slopmeister-slot1").is_dir());
    mode(0o700);
    t.error(&t.home, &down, "Repeat the command");
    assert!(!t.ws.exists() && !slots.join("slopmeister-slot1").exists());
    mode(0o700);
    fs::remove_file(t.tools.join("git")).unwrap();
    t.error(&t.home, &down, "add --slot <n>");
    t.ok(&t.home, &[&down[..], &["--slot", "1"]].concat());
    assert_eq!(refs.read_dir().unwrap().count(), 0);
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
            ".claude/commands/own.md",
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
fn replaced_client_settings_start_no_client_and_no_op_command() {
    let (t, trees) = tracked_pair("slopmeister-replaced-settings");
    let config = t.home.join(".config/slop");
    private_dir(&config);
    put(config.join("config.toml"), "[features]\nonepassword=true\n");
    fs::set_permissions(
        config.join("config.toml"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    // The only `op` on this path is a stub, so no test reaches a real one.
    let bin = t.root.join("op-stub");
    fs::create_dir(&bin).unwrap();
    executable(
        bin.join("op"),
        "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
    );
    let op = |tree: &Path| {
        let mut op = Command::new(SLOP);
        op.env_clear()
            .env("HOME", &t.home)
            .env("PATH", &bin)
            .env("SLOPMEISTER_SECRET_BROKER", "1")
            .env("SLOPMEISTER_SESSION_WORKSPACE", tree);
        op.args(["op", "run", "--", "/bin/echo", "ran"]);
        op.output().unwrap()
    };
    let starts = || {
        text(t.state.join("calls"))
            .matches("terminal create")
            .count()
    };
    for (tree, repo) in trees.iter().zip([t.repo.clone(), t.root.join("companion")]) {
        assert_eq!(op(tree).stdout, b"ran\n");
        // Git writes this relative form with `worktree.useRelativePaths`.
        let pointer = text(tree.join(".git"));
        let up = "../".repeat(tree.components().count() - 1);
        let relative = pointer.replace("gitdir: /", &format!("gitdir: {up}"));
        assert_ne!(pointer, relative);
        fs::write(tree.join(".git"), relative).unwrap();
        assert_eq!(op(tree).stdout, b"ran\n");
        for file in [".claude/settings.json", ".claude/access-settings.json"] {
            let delivered = text(tree.join(file));
            put(repo.join(file), "{\"permissions\":{\"deny\":[]}}\n");
            t.git(&repo, &["add", "-f", file]);
            t.git(&repo, &["commit", "-qm", "settings"]);
            let main = t.git(&repo, &["rev-parse", "HEAD"]);
            t.git(tree, &["merge", "-q", "--ff-only", &main]);
            assert_ne!(text(tree.join(file)), delivered);
            // Git writes this mode with umask 022.
            fs::set_permissions(tree.join(file), fs::Permissions::from_mode(0o644)).unwrap();
            for restart in ["--redispatch", "--reload"] {
                let refused = t.launch(&["--tool", "codex", restart]);
                let error = refused["error"].as_str().unwrap();
                assert!(error.contains(file), "{restart}: {error}");
            }
            assert_eq!(op(tree).status.success(), !file.contains("access"));
            fs::write(tree.join(file), delivered).unwrap();
            fs::set_permissions(tree.join(file), fs::Permissions::from_mode(0o644)).unwrap();
        }
        assert_eq!(op(tree).stdout, b"ran\n");
    }
    assert_eq!(starts(), 1);
}

#[test]
fn workspace_check_accepts_a_tool_folder_that_upstream_emptied() {
    let (t, trees) = tracked_pair("slopmeister-emptied-folder");
    for (tree, repo) in trees.iter().zip([t.repo.clone(), t.root.join("companion")]) {
        let check = ["workspace", "check", path(tree)];
        t.git(&repo, &["rm", "-q", ".claude/commands/own.md"]);
        t.git(&repo, &["commit", "-qm", "drop the command"]);
        let main = t.git(&repo, &["rev-parse", "HEAD"]);
        t.git(tree, &["merge", "-q", "--ff-only", &main]);
        assert!(!tree.join(".claude/commands").exists());
        t.ok(&t.home, &check);
        for lost in ["AGENTS.md", ".agents/skills"] {
            let error = format!("workspace configuration changed: {lost}");
            fs::rename(tree.join(lost), t.root.join("aside")).unwrap();
            t.error(&t.home, &check, &error);
            fs::rename(t.root.join("aside"), tree.join(lost)).unwrap();
        }
        let delivered = text(tree.join("AGENTS.md"));
        fs::write(tree.join("AGENTS.md"), "changed").unwrap();
        t.error(
            &t.home,
            &check,
            "workspace configuration changed: AGENTS.md",
        );
        fs::write(tree.join("AGENTS.md"), delivered).unwrap();
        t.ok(&t.home, &check);
    }
    t.ok(&t.home, &["workspace", "remove", path(&t.ws)]);
    assert!(!t.ws.exists());
}

#[test]
fn workspace_check_and_redispatch_delete_tool_files_that_git_wrote() {
    let (t, trees) = tracked_pair("slopmeister-git-wrote");
    let repos = [t.repo.clone(), t.root.join("companion")];
    let (own, link) = (".claude/commands/own.md", ".claude/extra/link");
    // Its target is a file that the workspace does not have.
    let dangling = ".claude/extra/dangling";
    // The client writes the first file, the launcher the second. Both stay.
    let (local, delivered) = (".claude/settings.local.json", ".claude/settings.json");
    let take = |version: &str| {
        for (repo, tree) in repos.iter().zip(&trees) {
            put(repo.join(own), version);
            fs::create_dir_all(repo.join(".claude/extra")).unwrap();
            let _ = fs::remove_file(repo.join(link));
            symlink("../commands/own.md", repo.join(link)).unwrap();
            let _ = fs::remove_file(repo.join(dangling));
            symlink("../commands/left-out.md", repo.join(dangling)).unwrap();
            put(repo.join(local), format!("{{\"lab\":{version:?}}}\n"));
            put(repo.join(delivered), text(tree.join(delivered)));
            t.git(repo, &["add", "-f", own, link, dangling, local, delivered]);
            t.git(repo, &["commit", "-qm", version]);
            let main = t.git(repo, &["rev-parse", "HEAD"]);
            t.git(tree, &["merge", "-q", "--ff-only", &main]);
            assert_eq!(text(tree.join(own)), version);
            assert_eq!(text(tree.join(local)), text(repo.join(local)));
            let mode = fs::Permissions::from_mode(0o644);
            fs::set_permissions(tree.join(delivered), mode).unwrap();
        }
    };
    let clean = ["workspace", "check", path(&t.ws)];
    let refuses = |error: &str| {
        let before = trees.each_ref().map(|tree| text(tree.join(own)));
        t.error(&t.home, &clean, error);
        let refused = t.launch(&["--tool", "codex", "--redispatch"]);
        assert!(
            refused["error"].as_str().unwrap().contains(error),
            "{refused}"
        );
        assert_eq!(trees.each_ref().map(|tree| text(tree.join(own))), before);
    };
    take("second\n");
    // The last tree is the companion. Its fault must stop the delete in the primary too.
    for tree in &trees {
        fs::write(tree.join(own), "edited\n").unwrap();
        refuses(own);
        t.git(tree, &["update-index", "--no-skip-worktree", own]);
        t.git(tree, &["add", "-f", own]);
        refuses(own);
        t.git(tree, &["reset", "-q", "HEAD", "--", own]);
        fs::write(tree.join(own), "second\n").unwrap();
        fs::set_permissions(tree.join(own), fs::Permissions::from_mode(0o755)).unwrap();
        refuses(own);
        fs::set_permissions(tree.join(own), fs::Permissions::from_mode(0o644)).unwrap();
        symlink(&t.root, tree.join("outside")).unwrap();
        for target in [
            "/etc/hostname",
            "/missing",
            "../../../missing",
            "../../outside/missing",
            "gone/../../../../missing",
        ] {
            fs::remove_file(tree.join(link)).unwrap();
            symlink(target, tree.join(link)).unwrap();
            refuses(link);
            t.git(tree, &["add", "-f", link]);
            t.git(tree, &["commit", "-qm", "foreign link"]);
            refuses(link);
            t.git(tree, &["reset", "-q", "--hard", "HEAD~1"]);
        }
        fs::remove_file(tree.join("outside")).unwrap();
        let delivered = text(tree.join("AGENTS.md"));
        fs::write(tree.join("AGENTS.md"), "tracked\n").unwrap();
        refuses("AGENTS.md. It was delivered. If a merge replaced it, launch a new workspace");
        fs::write(tree.join("AGENTS.md"), delivered).unwrap();
        let lock = t.config(tree).parent().unwrap().join("index.lock");
        put(&lock, "");
        t.error(&t.home, &clean, "git update-index failed");
        assert!(tree.join(own).exists() && tree.join(link).is_symlink());
        fs::remove_file(lock).unwrap();
    }
    let gone = || {
        for tree in &trees {
            assert!(!tree.join(own).exists() && !tree.join(".claude/extra").exists());
            assert!(tree.join(local).exists() && tree.join(delivered).exists());
            assert_eq!(t.git(tree, &["status", "--porcelain"]), "");
            let verify = ["workspace", "check", "--verify-only", path(tree)];
            t.ok(&t.home, &verify);
        }
    };
    for tree in &trees {
        let verify = ["workspace", "check", "--verify-only", path(tree)];
        t.error(&t.home, &verify, ".claude/");
        assert!(tree.join(own).exists());
    }
    t.ok(&t.home, &clean);
    gone();
    take("third\n");
    let started = t.launch(&["--tool", "codex", "--redispatch"]);
    assert_eq!(started["ok"], true, "{started}");
    gone();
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

#[test]
fn an_account_switch_restarts_once_on_the_active_account() {
    let mut t = World::new("slopmeister-switch");
    let [old, new] = ["old", "new"].map(|id| t.root.join("claude-profiles").join(id));
    for dir in [&old, &new] {
        private_dir(&dir.join("projects"));
    }
    t.env.insert("TEST_TOOL", "claude".into());
    t.env.insert("CLAUDE_CONFIG_DIR", path(&old).into());
    t.env.insert("TEST_ACCOUNT", path(&old).into());
    let first = t.launch(&["--tool", "claude", "--model", "fixture-model"]);
    assert_eq!(first["result"]["confirmed"], true, "{first}");

    // Orca gives the tab a new handle and the hook saves its stop. The caller stays on the old account.
    t.env.insert("TEST_ACCOUNT", path(&new).into());
    let id = format!("{}.json", sha256(path(&t.ws).as_bytes()));
    let id = t.home.join(".local/state/slop/launch").join(id);
    let live = t.state.join("live");
    let restart = |change: Value, tab: Value| {
        let mut stop = read(&id);
        stop["terminal"] = json!("moved");
        let stop = stop.as_object_mut().unwrap();
        stop.extend(change.as_object().unwrap().clone());
        put(id.with_extension("stopped"), json!(stop).to_string());
        put(&live, tab.to_string());
        t.launch(&["--redispatch"])
    };
    let idle = json!({"handle":"moved","idle":true});
    let agent = json!({"handle":"moved","idle":true,"agentIdentity":"codex"});
    for (stop, tab) in [
        (json!({"session_id":"other"}), idle.clone()),
        (json!({"terminal":null}), idle.clone()),
        (json!({}), json!({"handle":"foreign","idle":true})),
        (json!({}), json!({"handle":"moved"})),
        (json!({}), agent),
    ] {
        let reply = restart(stop, tab);
        let error = reply["error"].as_str().unwrap_or_default();
        assert!(error.contains("unowned terminal"), "{reply}");
        assert!(error.contains("close it in Orca"), "{reply}");
    }
    let reply = restart(json!({}), idle);
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    let calls = text(t.state.join("calls"));
    assert_eq!(calls.matches("terminal create").count(), 2);
    let command = text(t.state.join("slopmeister-switch.command"));
    assert!(command.contains(&format!("CLAUDE_CONFIG_DIR={} ", path(&new))));
    // Zsh drops commands that a newer bash runs, and the old bash of macOS is no help.
    let bash = ["/opt/homebrew/bin/bash", "/usr/local/bin/bash"];
    match bash.iter().find(|p| Path::new(p).is_file()) {
        Some(bash) => assert!(command.contains(&format!("CLAUDE_CODE_SHELL={bash} "))),
        None => assert!(!command.contains("CLAUDE_CODE_SHELL")),
    }
    assert!(new.join(".claude.json").is_file());
}

/// Writes the plot with this acceptance. No value means `proof`.
fn acceptance(t: &World, plot: &str, value: &str) {
    let table = match value {
        "" => String::new(),
        value => format!("\n[hypergrowth]\nacceptance = \"{value}\"\n"),
    };
    put(
        t.home
            .join(".config/slop/overlay/plots/slopmeister/plot.toml"),
        format!("{plot}{table}"),
    );
}

/// The arguments of the command that a refused reload prints.
fn next_worker(error: &str) -> Vec<String> {
    let command = error
        .split_once("start a new worker with ikarus ")
        .unwrap()
        .1;
    let command = command.strip_suffix(" < <kickoff-file>").unwrap();
    let command = command.replace("<new-name>", "next");
    command.split_whitespace().map(String::from).collect()
}

/// A reload may not change who accepts the work of a running worker, in neither direction.
#[test]
fn a_reload_refuses_a_changed_acceptance() {
    let plot = |t: &World, value: &str| acceptance(t, PLOT, value);
    let line = |value: &str| {
        format!("\nAutopilot (old name Hypergrowth) acceptance for this plot is {value}.\n")
    };
    // The line of versions 1.0.0 and 1.1.0, and the one of the builds between them and the new name.
    let long = |value: &str| {
        format!(
            "\nHypergrowth acceptance for this plot is {value}, as the Hypergrowth rule of the plot-session skill defines it.\n"
        )
    };
    let short = |value: &str| format!("\nHypergrowth acceptance for this plot is {value}.\n");
    // Another text in the delivered agreement, with the hash that the launch would have saved.
    let rewrite = |t: &World, tree: &Path, from: &str, to: &str| {
        let agreement = tree.join("AGENTS.md");
        let changed = text(&agreement).replace(from, to);
        assert_ne!(changed, text(&agreement));
        fs::write(&agreement, &changed).unwrap();
        let state = t.config(tree).join("state.json");
        let mut row = read(&state);
        row["files"]["AGENTS.md"][0] = sha256(&changed).into();
        fs::write(&state, row.to_string()).unwrap();
    };
    let refused = |t: &World, trees: &[PathBuf], old: &str, new: &str| {
        let files = || -> Vec<_> {
            let file = |tree: &PathBuf| {
                let state = t.config(tree).join("state.json");
                [state, tree.join("AGENTS.md"), tree.join("CLAUDE.md")].map(|f| {
                    let meta = f.metadata().unwrap();
                    (meta.ino(), text(f))
                })
            };
            trees.iter().map(file).collect()
        };
        let before = files();
        let reply = t.launch(&["--reload"]);
        let error = reply["error"].as_str().unwrap_or_default().to_owned();
        let want = [format!("has {old} in"), format!("now says {new}.")];
        assert!(want.iter().all(|w| error.contains(w)), "{reply}");
        assert_eq!(files(), before);
        error
    };
    // The last plot has no value, which means `proof`.
    for (old, new) in [("operator", "live"), ("live", "operator"), ("by-risk", "")] {
        let mut t = World::new("slopmeister-acceptance");
        t.env.insert("TEST_TOOL", "codex".into());
        t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
        let second = t.target("second");
        plot(&t, old);
        let first = t.launch(&["--tool", "codex", "--repository", path(&second)]);
        assert_eq!(first["ok"], true, "{first}");
        let trees = [t.ws.clone(), t.ws.join(".slopmeister-repos/second")];
        assert_eq!(t.launch(&["--reload"])["result"]["reloaded"], 2);
        plot(&t, new);
        let named = if new.is_empty() { "proof" } else { new };
        let error = refused(&t, &trees, old, named);
        // Another changed rule does not hide the acceptance.
        let denied = PLOT.replace("shipping = \"allow\"", "shipping = \"deny\"");
        acceptance(&t, &denied, new);
        refused(&t, &trees, old, named);
        plot(&t, new);

        // The command in the message starts a worker with the new value.
        fs::remove_file(t.state.join("live")).unwrap();
        let next = t.repo.join(".worktrees/slopmeister-next");
        t.env.insert("TEST_WS", path(&next).into());
        let args = next_worker(&error);
        t.ok(
            &t.home,
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        for file in ["AGENTS.md", "CLAUDE.md"] {
            assert!(text(next.join(file)).contains(&line(named)));
            assert!(text(trees[0].join(file)).contains(&line(old)));
        }

        // With the old value a reload works again.
        plot(&t, old);
        assert_eq!(t.launch(&["--reload"])["result"]["reloaded"], 2);
        for tree in &trees {
            // One member has another value, a line that no program wrote, or no line at all.
            let foreign = format!("{old}, as another rule defines it");
            for (value, shown) in [
                (line("proof"), "proof"),
                (long("proof"), "proof"),
                (short(&foreign), &foreign),
                ("\nNo value.\n".into(), "unknown"),
            ] {
                rewrite(&t, tree, &line(old), &value);
                let error = refused(&t, &trees, shown, old);
                assert!(error.contains(path(tree)), "{error}");
                rewrite(&t, tree, &value, &line(old));
            }
            // Only this member still has the line of an older version, with the same value.
            rewrite(&t, tree, &line(old), &long(old));
            assert_eq!(t.launch(&["--reload"])["result"]["reloaded"], 2);
            assert!(text(tree.join("AGENTS.md")).contains(&line(old)));
        }
        assert_eq!(t.launch(&["--reload"])["result"]["reloaded"], 2);

        // All members have an older line. The table with the new name and the same value changes
        // nothing.
        let renamed = format!("{PLOT}\n[autopilot]\nacceptance = \"{old}\"\n");
        for (older, rules, value) in [
            (long(old), PLOT, old),
            (long(old), &*renamed, ""),
            (short(old), PLOT, old),
            (short(old), &*renamed, ""),
        ] {
            for tree in &trees {
                rewrite(&t, tree, &line(old), &older);
            }
            plot(&t, new);
            refused(&t, &trees, old, named);
            acceptance(&t, rules, value);
            assert_eq!(t.launch(&["--reload"])["result"]["reloaded"], 2);
            for tree in &trees {
                assert!(text(tree.join("AGENTS.md")).contains(&line(old)));
            }
        }
    }
}

/// The printed command starts the same kind of worker, so it needs its slot, manager and role.
#[test]
fn a_refused_reload_names_a_worker_of_the_same_kind() {
    let line = "Autopilot (old name Hypergrowth) acceptance for this plot is live.";
    let next = |t: &mut World, cwd: &Path, reload: &[&str], old: &str| {
        let error = t.error(cwd, reload, old)["error"].clone();
        fs::remove_file(t.state.join("live")).unwrap();
        t.ws = t.repo.join(".worktrees/slopmeister-next");
        t.env.insert("TEST_WS", path(&t.ws).into());
        let args = next_worker(error.as_str().unwrap());
        t.ok(cwd, &args.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(text(t.ws.join("AGENTS.md")).contains(line));
        read(t.config(&t.ws).join("state.json"))
    };
    let prepare = |name: &str| {
        let mut t = World::new(name);
        t.env.insert("TEST_TOOL", "codex".into());
        t.env.insert("TEST_MODEL", "gpt-6.2-sol".into());
        t
    };

    // A managed worker in a slot.
    let name = "slopmeister-slot-reload";
    let mut t = prepare(name);
    let (bot, _guard) = manager(&mut t);
    t.env
        .insert("SLOT_STATE_DIR", path(&t.home.join("slots")).into());
    let ports = format!("max = 2\n[slots.ports]\nAPP_PORT = {}", free_ports());
    let slots = PLOT.replace("none = true", &ports);
    acceptance(&t, &slots, "operator");
    let repo = path(&t.repo).to_owned();
    let new = ["slot", "up", &repo, "slopmeister", name, "--tool", "codex"];
    t.ok(&bot, &[&new[..], &["--managed-by", "bot:sample"]].concat());
    acceptance(&t, &slots, "live");
    let reload = ["launch", &repo, "slopmeister", name, "--reload"];
    let state = next(&mut t, &bot, &reload, "has operator in");
    assert_eq!(state["allocation"], ".slot.env");
    assert_eq!(state["manager_run"], "bot:sample");

    // A proof session never ships.
    let owner = "slopmeister-owner";
    let mut t = prepare(owner);
    acceptance(&t, PLOT, "operator");
    let first = t.launch(&["--tool", "codex"]);
    assert_eq!(first["ok"], true, "{first}");
    fs::remove_file(t.state.join("live")).unwrap();
    t.env.insert("TEST_OWNER", path(&t.ws).into());
    let name = "slopmeister-proof";
    t.ws = t.repo.join(".worktrees").join(name);
    t.env.insert("TEST_WS", path(&t.ws).into());
    let proof = t.launch(&["--tool", "codex", "--proof-for", owner]);
    assert_eq!(proof["ok"], true, "{proof}");
    acceptance(&t, PLOT, "live");
    let repo = path(&t.repo).to_owned();
    let reload = ["launch", &repo, "slopmeister", name, "--reload"];
    let home = t.home.clone();
    let state = next(&mut t, &home, &reload, "has operator in");
    assert_eq!(state["proof_owner"]["name"], owner);
    assert_eq!(state["shipping"], "deny");
}
