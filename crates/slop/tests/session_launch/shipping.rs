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

    let allowed = t.launch(&order);
    assert_eq!(allowed["ok"], true, "{allowed}");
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
        assert!(rules.contains(r#"pattern=["slop","deliver"], decision="allow""#));
        assert!(!rules.contains(r#"pattern=["git","push"]"#));
        let access = text(tree.join(".claude/access-settings.json"));
        assert!(access.contains("Bash(slop deliver *)"));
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
    fs::remove_file(t.state.join("live")).unwrap();
    t.ws = t.repo.join(".worktrees/slopmeister-other");
    t.env.insert("TEST_WS", path(&t.ws).into());
    let other = t.launch(&new);
    assert_eq!(other["ok"], true, "{other}");
    ready(&t, &t.ws, "four");
    t.error(&t.ws, &push, refused);
    assert!(t.ok(&t.ws, &["spine", "explain"])["shipping_order"].is_null());
}
