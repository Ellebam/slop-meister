use super::*;

#[test]
fn slot_release_checks_allocation_and_worker() {
    let name = "slopmeister-slot";
    let mut t = World::new(name);
    let home = &t.home;
    let ws = &t.ws;
    let slots = home.join("slots");
    t.env.insert("SLOT_STATE_DIR", path(&slots).into());
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    put(
        home.join(".config/slop/overlay/plots/slopmeister/plot.toml"),
        PLOT.replace(
            "none = true",
            &format!("max = 2\n[slots.ports]\nSAMPLE_PORT = {}", port - 2),
        ),
    );
    let target = [path(&t.repo), "slopmeister", name, "--slot", "2"];
    let up = [
        &["slot", "up"][..],
        &target,
        &[
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--confirm-timeout",
            "3",
        ],
    ]
    .concat();
    t.ok(home, &up);
    let data = slots.join("slopmeister-slot2");
    let file = ws.join(".slot.env");
    let allocation = text(&file);
    assert_eq!(allocation, text(data.join(".slot.env")));
    let assigned = format!("SAMPLE_PORT={port}");
    assert!(allocation.lines().any(|line| line == assigned));
    let down = [&["slot", "down"][..], &target].concat();
    assert_eq!(
        t.reply(home, &[&down[..], &["--force"]].concat())["ok"],
        false
    );
    assert!(data.exists());
    fs::remove_file(t.state.join("live")).unwrap();
    fs::write(
        &file,
        allocation.replace(&assigned, &format!("SAMPLE_PORT={}", port - 1)),
    )
    .unwrap();
    assert_eq!(t.reply(home, &down)["ok"], false);
    assert!(ws.exists() && data.exists());
    fs::write(file, allocation).unwrap();
    assert_eq!(
        t.reply(home, &["workspace", "remove", path(ws), "--force"])["ok"],
        false
    );
    t.ok(home, &down);
    assert!(!data.exists() && !ws.exists());
    assert!(
        !home
            .join(format!(
                ".local/state/slop/launch/{}.json",
                sha256(path(ws))
            ))
            .exists()
    );
}

#[test]
fn clients_require_the_rendered_guards() {
    for tool in ["opencode", "agy"] {
        let name = format!("slopmeister-{tool}");
        let mut t = World::new(&name);
        let home = &t.home;
        let overlay = home.join(".config/slop/overlay");
        put(
            overlay.join("plots/slopmeister/plot.toml"),
            PLOT.replace("shipping = \"allow\"", "shipping = \"deny\""),
        );
        t.env.insert("TEST_TOOL", tool.into());
        t.env
            .insert("SLOPMEISTER_PROMPT_ROUTE", "bot:foreign".into());
        executable(
            t.tools.join(tool),
            format!("#!/bin/sh\nexec node \"{ROOT}/fixtures/session/client.cjs\" \"$@\"\n"),
        );
        let args = ["--tool", tool, "--model", "fixture/model"];
        if tool == "opencode" {
            put(
                overlay.join("permissions.toml"),
                include_str!("../../../../assets/permissions.toml").replace(
                    r#""glab auth", "glab config""#,
                    r#""glab auth", "glab config", "fixture blocked""#,
                ),
            );
        } else {
            let preflight = [&args[..], &["--preflight"]].concat();
            let refused = t.launch(&preflight);
            assert!(refused["error"].as_str().unwrap().contains("missing") && !t.ws.exists());
            let paths = slop_core::api::paths::Paths::new(home).unwrap();
            let digest = slop_core::api::release::Digest::try_from("0".repeat(64)).unwrap();
            let dist = slop_setup::api::workspace_tree(&paths, &digest).unwrap();
            // Install writes the agy guard hook together with the Codex config.
            for file in ["agy/settings.json", "codex/config.toml"] {
                put(home.join("dist").join(file), text(dist.join(file)));
            }
            symlink(SLOP, home.join(".local/bin/slop")).unwrap();
            // The real install merge adds its own denies and drops useG1Credits, which launch must accept.
            t.ok(home, &["install"]);
            let settings = home.join(".gemini/antigravity-cli/settings.json");
            let installed = read(&settings);
            assert!(installed.get("useG1Credits").is_none());
            assert!(
                installed["permissions"]["deny"].as_array().unwrap().len()
                    > read(dist.join("agy/settings.json"))["permissions"]["deny"]
                        .as_array()
                        .unwrap()
                        .len()
            );
            let check = t.launch(&preflight);
            assert_eq!(check["ok"], true, "{check}");
            let mut stale = installed.clone();
            stale["permissions"]["deny"]
                .as_array_mut()
                .unwrap()
                .remove(0);
            put(&settings, stale.to_string());
            assert!(
                t.launch(&preflight)["error"]
                    .as_str()
                    .unwrap()
                    .contains("missing required deny")
            );
            for value in [json!(true), json!("false"), Value::Null] {
                let mut paid = installed.clone();
                paid["useG1Credits"] = value;
                put(&settings, paid.to_string());
                assert!(
                    t.launch(&preflight)["error"]
                        .as_str()
                        .unwrap()
                        .contains("credits")
                );
            }
            assert!(!t.ws.exists());
            put(&settings, installed.to_string());
        }
        let reply = t.launch(&args);
        assert!(
            reply["result"]["session"]
                .as_str()
                .is_some_and(|id| id.ends_with("0002")),
            "{tool}: {reply}"
        );
        let mailbox = t.state.join(format!("{name}.run"));
        assert_eq!(text(&mailbox).trim(), "run_fixture");
        assert_eq!(
            mailbox.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        t.ok(home, &["workspace", "check", "--verify-only", path(&t.ws)]);
    }
}

#[test]
fn omitted_tool_preflights_claude() {
    let name = "slopmeister-default";
    let t = World::new(name);
    let home = &t.home;
    put(
        home.join(".config/slop/overlay/plots/slopmeister/plot.toml"),
        PLOT.replace("none = true", "max = 2\n[slots.ports]\nSAMPLE_PORT = 40000"),
    );
    let repo = path(&t.repo);
    for args in [
        &["launch", repo, "slopmeister", name][..],
        &["launch", "slopmeister", name, "--directory"],
        &["slot", "up", repo, "slopmeister", name, "--slot", "1"],
    ] {
        let result = t.ok(home, &[args, &["--preflight"]].concat());
        assert_eq!(result["worker"]["tool"], "claude", "{args:?} {result}");
        assert!(!Path::new(result["workspace"].as_str().unwrap()).exists());
    }
}

#[test]
fn managed_directory_uses_plot_model_and_trusts_hooks_before_open() {
    let spine: toml::Table = toml::from_str(include_str!("../../../../assets/spine.toml")).unwrap();
    let default = spine["tier"]["default"]["claude"]["model"]
        .as_str()
        .unwrap();
    for tool in ["claude", "codex"] {
        let name = "slopmeister-folder";
        let mut t = World::new(name);
        let (bot, _guard) = manager(&mut t);
        t.ws = t.root.join("sessions").join(name);
        t.env.insert("TEST_WS", path(&t.ws).into());
        t.env.insert("TEST_TOOL", tool.into());
        let mut args = vec![
            "launch",
            "slopmeister",
            name,
            "--directory",
            "--managed-by",
            "bot:sample",
            "--confirm-timeout",
            "3",
        ];
        if tool == "claude" {
            private_dir(&t.root.join("claude/projects"));
            t.env.insert("TEST_MODEL", default.into());
        } else {
            args.extend(["--tool", "codex", "--model", "fixture-model"]);
        }
        let reply = t.ok(&bot, &args);
        assert_eq!(reply["confirmed"], true);
        assert_eq!(reply["tool"], tool);
    }
}

#[test]
fn omitted_tool_keeps_profile_refusal() {
    let t = World::new("slopmeister-pinned");
    put(
        t.home.join(".config/slop/spine.toml"),
        "[plot.slopmeister]\nprofile = \"pinned\"\n[profile.pinned.worker]\ntool = \"codex\"\ntier = \"kind\"\n",
    );
    let refused = t.launch(&["--preflight"]);
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|e| e.contains("profile and client disagree")),
        "{refused}"
    );
    let pinned = t.launch(&["--tool", "codex", "--preflight"]);
    assert_eq!(pinned["result"]["worker"]["tool"], "codex", "{pinned}");
    assert!(!t.ws.exists());
}

#[test]
fn trust_and_identity_precede_terminal_creation() {
    for case in ["identity", "hook", "link"] {
        let t = World::new("slopmeister-refuse");
        let tool = if case == "link" { "claude" } else { "codex" };
        let expected = match case {
            "identity" => {
                let launch = t.home.join(".local/state/slop/launch");
                private_dir(&launch);
                symlink(
                    t.root.join("missing"),
                    launch.join(format!("{}.json", sha256(path(&t.ws)))),
                )
                .unwrap();
                "identity"
            }
            "hook" => {
                let id = format!("{}/.codex/hooks.json:pre_tool_use:0:0", t.ws.display());
                put(
                    t.root.join("codex/config.toml"),
                    format!("[hooks.state.{}]\nenabled=false\n", json!(id)),
                );
                "conflicting Codex hook trust"
            }
            _ => {
                let projects = t.root.join("claude/projects");
                private_dir(&projects);
                symlink(t.root.join("vault"), projects.join("nested")).unwrap();
                "unsafe transcript entry"
            }
        };
        let reply = t.launch(&["--tool", tool, "--model", "fixture-model"]);
        assert!(
            reply["error"]
                .as_str()
                .is_some_and(|s| s.contains(expected)),
            "{reply}"
        );
        assert!(!t.state.join("live").exists());
    }
}

#[test]
fn linked_claude_root_confirms_delivery() {
    let mut t = World::new("slopmeister-linked");
    t.env.insert("TEST_TOOL", "claude".into());
    let root = t.root.join("linked-projects");
    private_dir(&root);
    symlink(&root, t.root.join("claude/projects")).unwrap();
    let reply = t.launch(&["--model", "fixture-model"]);
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    assert_eq!(
        read(t.home.join(format!(
            ".local/state/slop/launch/{}.json",
            sha256(path(&t.ws))
        )))["session_id"],
        reply["result"]["session"]
    );
}
