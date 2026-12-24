use super::{gates::freeze, *};

/// The plot denies shipping. One named session may ship after a restart with the option.
#[test]
fn ordered_shipping_covers_one_named_session() {
    let name = "slopmeister-ordered";
    let mut t = World::new(name);
    t.env.insert("TEST_TOOL", "codex".into());
    let config = t.home.join(".config/slop");
    put(
        config.join("overlay/plots/slopmeister/plot.toml"),
        PLOT.replace("shipping = \"allow\"", "shipping = \"deny\""),
    );
    put(
        config.join("spine.toml"),
        "[plot.slopmeister.gate]\ncommand=[\"test\",\"-s\",\"change\"]\ntimeout_s=10\n",
    );
    let second = t.target("second");
    let third = t.target("third");
    for repo in [&t.repo, &second, &third] {
        t.origin(repo);
    }
    let new = ["--tool", "codex", "--model", "fixture-model"];
    let order = ["--redispatch", "--allow-shipping"];
    let error = |reply: Value, want: &str| {
        let text = reply["error"].as_str().unwrap_or_default().to_owned();
        assert!(text.contains(want), "expected {want:?} in {reply}");
    };
    let push = ["deliver", "--push-only"];
    let refused = "shipping not allowed";

    // Only a restart takes the option, so no launch can start with it.
    error(
        t.launch(&[&new[..], &["--allow-shipping"]].concat()),
        "--allow-shipping requires --redispatch",
    );
    assert!(!t.ws.exists());

    let first = t.launch(&[&new[..], &["--repository", path(&second)]].concat());
    assert_eq!(first["ok"], true, "{first}");
    let ws = t.ws.clone();
    let companion = ws.join(".slopmeister-repos/second");
    let ready = |t: &World, tree: &Path, value: &str| {
        freeze(t, tree, value);
        t.ok(tree, &["spine", "gate"]);
    };
    ready(&t, &ws, "one");
    ready(&t, &companion, "two");
    t.error(&ws, &push, refused);
    let ikarus = t.home.join("ikarus");
    std::os::unix::fs::symlink(SLOP, &ikarus).unwrap();
    for program in [SLOP, path(&ikarus)] {
        let out = t.cmd(&ws, program).args(push).output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        println!("$ {program} {}\n{said}{}", push.join(" "), out.status);
        assert!(
            !out.status.success() && said.contains(refused),
            "{program} {said}"
        );
    }
    assert_eq!(
        t.git(&ws, &["ls-remote", "origin", &format!("refs/heads/{name}")]),
        ""
    );
    assert_eq!(t.launch(&["--redispatch"])["ok"], true);
    t.error(&ws, &push, refused);

    // The worker's own terminal cannot give it the permission.
    let state = t.config(&ws).join("state.json");
    let before = text(&state);
    t.env.insert("ORCA_TERMINAL_HANDLE", "term_fixture".into());
    error(t.launch(&order), "live or current terminal");
    t.env.remove("ORCA_TERMINAL_HANDLE");
    assert_eq!(text(&state), before);
    assert!(t.state.join("live").exists());

    // The session started with an older program, whose automatic restart would refuse the order.
    fs::remove_file(t.home.join(".local/share/slop/current")).unwrap();
    let next = release(
        &t.home,
        b"#!/bin/sh\n# next\nexec \"$TEST_SLOP\" \"$@\"\n",
        true,
    );
    error(t.launch(&order), "--allow-shipping requires --upgrade");
    assert_eq!(text(&state), before);
    let allowed = t.launch(&[&order[..], &["--upgrade"]].concat());
    assert_eq!(allowed["ok"], true, "{allowed}");
    assert_eq!(read(&state)["release"], next);
    // A plain restart keeps the permission of this session, and the option can be repeated.
    for restart in [&["--redispatch"][..], &order] {
        let again = t.launch(restart);
        assert_eq!(again["ok"], true, "{again}");
    }
    let add = [
        "workspace",
        "repository",
        "add",
        "--workspace",
        path(&ws),
        "--repo",
        path(&third),
    ];
    t.ok(&t.home, &add);
    let added = ws.join(".slopmeister-repos/third");
    ready(&t, &added, "three");
    for tree in [&ws, &companion, &added] {
        let saved = read(t.config(tree).join("state.json"));
        let explained = t.ok(tree, &["spine", "explain"]);
        for shown in [&saved, &explained] {
            assert_eq!(shown["shipping"], "allow", "{shown}");
            assert_eq!(shown["shipping_order"]["old"], "deny");
            assert_eq!(shown["shipping_order"]["new"], "allow");
        }
        for file in ["AGENTS.md", "CLAUDE.md"] {
            let rules = text(tree.join(file));
            assert!(rules.contains("Agent shipping permission for this session is allow."));
            assert!(!rules.contains("Agent shipping permission for this session is deny."));
        }
        let rules = text(tree.join(".codex/rules/git-permission.rules"));
        for name in ["slop", "ikarus"] {
            assert!(rules.contains(&format!(
                r#"pattern=["{name}","deliver"], decision="allow""#
            )));
        }
        assert!(!rules.contains(r#"pattern=["git","push"]"#));
        let access = text(tree.join(".claude/access-settings.json"));
        assert!(access.contains("Bash(slop deliver *)"));
        assert!(access.contains("Bash(ikarus deliver *)"));
        t.ok(
            &t.home,
            &["workspace", "check", "--verify-only", path(tree)],
        );
        assert_eq!(t.ok(tree, &push)["pushed"], true);
        assert_eq!(
            t.git(
                tree,
                &["ls-remote", "origin", &format!("refs/heads/{name}")]
            ),
            format!("{}\trefs/heads/{name}", t.git(tree, &["rev-parse", "HEAD"]))
        );
    }

    // The plot and its next session stay as they were.
    assert_eq!(
        t.ok(&t.home, &["plots", "show", "slopmeister", "--shipping"]),
        "deny"
    );
    assert!(
        t.ok(&t.home, &["plots", "list"])
            .as_str()
            .is_some_and(|rows| rows.contains("slopmeister\tinject")),
        "an installed release lists its projects outside a checkout"
    );
    fs::remove_file(t.state.join("live")).unwrap();
    t.ws = t.repo.join(".worktrees/slopmeister-other");
    t.env.insert("TEST_WS", path(&t.ws).into());
    let other = t.launch(&new);
    assert_eq!(other["ok"], true, "{other}");
    ready(&t, &t.ws, "four");
    t.error(&t.ws, &push, refused);
    assert!(t.ok(&t.ws, &["spine", "explain"])["shipping_order"].is_null());
}

/// Only the saved manager gives the permission, and a stop halfway leaves nothing half open.
#[test]
fn managed_session_ships_only_through_its_manager() {
    let name = "slopmeister-managed";
    let mut t = World::new(name);
    let (bot, _guard) = manager(&mut t);
    t.env.insert("TEST_TOOL", "codex".into());
    let config = t.home.join(".config/slop");
    put(
        config.join("overlay/plots/slopmeister/plot.toml"),
        PLOT.replace("shipping = \"allow\"", "shipping = \"deny\""),
    );
    put(
        config.join("spine.toml"),
        "[plot.slopmeister.gate]\ncommand=[\"test\",\"-s\",\"change\"]\ntimeout_s=10\n",
    );
    let second = t.target("second");
    let base = [
        "launch",
        path(&t.repo),
        "slopmeister",
        name,
        "--confirm-timeout",
        "3",
    ];
    let route = ["--managed-by", "bot:sample"];
    let new = [
        "--tool",
        "codex",
        "--model",
        "fixture-model",
        "--repository",
        path(&second),
    ];
    t.ok(&bot, &[&base[..], &route, &new].concat());
    let companion = t.ws.join(".slopmeister-repos/second");
    let trees = [t.ws.clone(), companion.clone()];
    let state = |tree: &Path| t.config(tree).join("state.json");
    let states = trees.each_ref().map(|tree| state(tree));
    let saved = states.each_ref().map(text);
    let order = [&base[..], &["--redispatch", "--allow-shipping"]].concat();
    let named = [&order[..], &route].concat();

    let refused = |t: &World, cwd: &Path, args: &[&str], want: &str| {
        t.error(cwd, args, want);
        assert_eq!(states.each_ref().map(text), saved);
        assert!(t.state.join("live").exists());
    };
    // The manager itself has to name its route.
    refused(&t, &bot, &order, "--managed-by");
    // The worker without its terminal name, then a second worker, each in its own chat.
    for (cwd, chat, terminal) in [
        (&t.ws.clone(), "worker", None),
        (&second, "other", Some("term_other")),
    ] {
        t.env.insert("ORCA_AGENT_SESSION_ID", chat.into());
        if let Some(handle) = terminal {
            t.env.insert("ORCA_TERMINAL_HANDLE", handle.into());
        }
        refused(&t, cwd, &order, "--managed-by");
        refused(&t, cwd, &named, "unverified manager workspace or chat");
    }
    t.env.remove("ORCA_TERMINAL_HANDLE");
    t.env.insert("ORCA_AGENT_SESSION_ID", "chat".into());

    let opened = |tree: &Path| {
        let codex = tree.join(".codex/rules/git-permission.rules");
        text(tree.join("AGENTS.md")).contains("permission for this session is allow")
            || text(tree.join(".claude/access-settings.json")).contains("Bash(slop deliver *)")
            || codex.exists()
                && text(codex).contains(r#"pattern=["slop","deliver"], decision="allow""#)
    };
    // No tree may have open rules under a state that denies.
    let closed = |step: &str| {
        for (tree, state) in trees.iter().zip(&states) {
            assert!(
                !opened(tree) || read(state)["shipping"] == "allow",
                "{step}: open rules under a denial in {}",
                tree.display()
            );
        }
    };
    // The companion state cannot be written.
    let folder = t.config(&companion);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
    let stopped = t.reply(&bot, &named);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(stopped["ok"], false, "{stopped}");
    closed("failed write");

    // A killed command can leave only the primary state changed.
    let mut half = read(&states[0]);
    half["shipping"] = json!("allow");
    half["shipping_order"] = json!({"at": 1, "old": "deny", "new": "allow"});
    for row in half["repositories"].as_array_mut().unwrap() {
        row["shipping"] = json!("allow");
    }
    fs::write(&states[0], half.to_string()).unwrap();
    closed("killed command");

    // The same command finishes it.
    t.ok(&bot, &named);
    for (tree, state) in trees.iter().zip(&states) {
        assert_eq!(read(state)["shipping"], "allow");
        assert_eq!(read(state)["shipping_order"]["old"], "deny");
        assert!(opened(tree));
        t.ok(&bot, &["workspace", "check", "--verify-only", path(tree)]);
    }
    t.ok(
        &bot,
        &[
            "workspace",
            "repository",
            "status",
            "--workspace",
            path(&t.ws),
        ],
    );
    // A normal restart needs neither the option nor the manager.
    t.env.remove("ORCA_AGENT_SESSION_ID");
    t.ok(&t.home, &[&base[..], &["--redispatch"]].concat());
    assert_eq!(read(&states[0])["shipping"], "allow");
}
