use super::*;

#[test]
fn preflight_roles() {
    let name = "slopmeister-preview";
    let t = World::new(name);
    for reviewer in ["end_reviewer.tool=agy", "end_reviewer.enabled=false"] {
        let flags = [
            "--tool",
            "codex",
            "--set",
            "worker.effort=xhigh",
            "--set",
            "support.tool=claude",
            "--set",
            reviewer,
        ];
        let resolved = t.ok(
            &t.home,
            &[&["spine", "resolve", "--plot", "slopmeister"][..], &flags].concat(),
        );
        for command in [&["launch"][..], &["slot", "up"]] {
            let args = [path(&t.repo), "slopmeister", name, "--preflight"];
            let preview = t.ok(&t.home, &[command, &args, &flags].concat());
            assert_eq!(preview["roles"], resolved["roles"]);
            assert_eq!(preview["worker"], preview["roles"]["worker"]);
            assert!(preview["readiness_ms"].is_number());
            assert!(!t.ws.exists());
        }
    }
}

#[test]
fn paused_launch_and_delivered_tiers() {
    let name = "slopmeister-replay";
    let mut t = World::new(name);
    let config = t.home.join(".config/slopmeister/models.toml");
    let record = t.state.join(format!("{name}.tier"));
    let end = "until=2099-01-01T00:00:00Z";
    for tool in ["claude", "agy", "codex"] {
        put(&config, format!("[pause.{tool}]\nreason='quota'\n{end}"));
        for extra in [&["--preflight"][..], &[]] {
            let reply = t.launch(&[&["--tool", tool][..], extra].concat());
            let error = reply["error"].as_str().unwrap();
            assert!(
                error.contains(&format!("{tool} is paused until")) && error.contains("quota"),
                "{reply}"
            );
        }
        assert!(!t.ws.exists() && !record.exists() && !t.state.join("calls").exists());
    }
    let pause = text(&config);
    put(&config, pause.replace("2099", "2000"));
    let run = |args: &[&str]| t.launch(&[&["--tool", "codex"][..], args].concat());
    let routine = ["--preflight", "--kind", "routine"];
    assert_eq!(run(&routine)["result"]["worker"]["tier"], "light");
    assert!(
        run(&["--preflight", "--kind", "review", "--tier", "light", "why"])["error"]
            .as_str()
            .unwrap()
            .contains("light tier unavailable")
    );
    assert!(
        run(&["--preflight", "--tier", "default", " "])["error"]
            .as_str()
            .unwrap()
            .contains("printable reason")
    );
    assert_eq!(
        run(&[
            "--preflight",
            "--kind",
            "hard",
            "--set",
            "worker.effort=xhigh"
        ])["result"]["worker"]["effort"],
        "xhigh"
    );
    assert_eq!(
        run(&[
            "--preflight",
            "--kind",
            "review",
            "--set",
            "worker.tier=advanced"
        ])["result"]["worker"]["tier"],
        "advanced"
    );
    let models = t.home.join("models");
    fs::rename(&config, &models).unwrap();
    symlink(&models, &config).unwrap();
    let custom = format!("[light.codex]\nmodel='fixture-model'\neffort='medium'\n{end}");
    put(&models, &custom);
    let choice = run(&routine)["result"]["worker"].clone();
    assert_eq!(
        choice,
        json!({"tier":"light","model":"fixture-model","effort":"medium","tool":"codex"})
    );
    assert_eq!(
        run(&["--preflight", "--model", "alias"])["result"]["worker"]["model"],
        "alias"
    );
    let spine: toml::Table = toml::from_str(include_str!("../../../../assets/spine.toml")).unwrap();
    let tiers = &spine["tier"];
    for tool in ["claude", "codex"] {
        let model = tiers["light"][tool]["model"].as_str().unwrap();
        assert_eq!(
            run(&["--preflight", "--model", model])["result"]["worker"],
            choice
        );
    }
    assert!(!record.exists());
    let second = t.target("companion");
    let other = t.home.join("other");
    put(&other, "preserve");
    symlink(&other, &record).unwrap();
    let reply = run(&[
        "--kind",
        "routine",
        "--repository",
        path(&second),
        "--push-branch",
        path(&second),
        "feature",
    ]);
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    assert!(!record.is_symlink() && text(other) == "preserve");
    let mut expected = json!({"tier":"light","kind":"routine","reason":"","model":"fixture-model","branches":["feature",name]});
    assert_eq!(
        record.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(text(&record).ends_with('\n'));
    assert_eq!(read(&record), expected);
    put(&models, pause);
    assert!(
        run(&["--redispatch"])["error"]
            .as_str()
            .unwrap()
            .contains("paused")
            && t.state.join("live").exists()
    );
    fs::remove_file(&record).unwrap();
    assert_eq!(run(&["--confirm"])["ok"], true);
    assert_eq!(read(&record), expected);
    let light = tiers["light"]["codex"]["model"].as_str().unwrap();
    put(
        &models,
        custom
            .replace("light", "default")
            .replace("fixture-model", light),
    );
    let promoted = run(&[
        "--redispatch",
        "--tier",
        "default",
        "  needs judgment AWS_SECRET_ACCESS_KEY=fixture  ",
    ]);
    assert!(
        promoted["error"]
            .as_str()
            .unwrap()
            .contains("delivery unconfirmed"),
        "{promoted}"
    );
    assert_eq!(read(&record), expected);
    put(&models, "");
    assert_eq!(
        run(&["--redispatch", "--preflight"])["result"]["worker"]["tier"],
        "light"
    );
    let transcript = t
        .root
        .join("codex/sessions")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(
        &transcript,
        text(&transcript).replace("fixture-model", light),
    )
    .unwrap();
    assert_eq!(run(&["--confirm"])["ok"], true);
    expected["tier"] = json!("default");
    expected["model"] = json!(light);
    expected["reason"] = json!("needs judgment [REDACTED_ENV]=[REDACTED]");
    assert_eq!(read(&record), expected);
    fs::remove_file(&record).unwrap();
    put(&models, custom);
    let model = tiers["default"]["codex"]["model"].as_str().unwrap();
    t.env.insert("TEST_MODEL", model.into());
    let retired = t.launch(&["--tool", "codex", "--redispatch"]);
    assert_eq!(retired["ok"], true, "{retired}");
    expected["model"] = json!(model);
    expected["kind"] = json!("");
    expected["reason"] = json!("");
    assert_eq!(read(&record), expected);
    fs::remove_file(config).unwrap();
    assert_eq!(
        t.launch(&["--tool", "codex", "--redispatch", "--preflight"])["result"]["worker"]["model"],
        model
    );
}

#[test]
fn standing_order_reaches_only_its_model() {
    let name = "slopmeister-order";
    let mut t = World::new(name);
    private_dir(&t.root.join("claude/projects"));
    let order = "Split the work among helpers.";
    let plain = "Mode: spine\n\nGoal: it works.\nDone when:\n- The check passes.\n\nMore.";
    let ordered = plain.replace("\n\nMore.", &format!("\n\n{order}\n\nMore."));
    let sent = |t: &World, args: &str| {
        let reply = t.launch(&args.split(' ').collect::<Vec<_>>());
        assert_eq!(reply["ok"], true, "{reply}");
        let saved = text(t.state.join(format!("{name}.md")));
        saved.trim_end().to_owned()
    };
    t.kickoff = plain;
    let codex = "--tool codex --model fixture-model";
    assert_eq!(sent(&t, codex), format!("{name}\n\n{plain}"));
    t.env.insert("TEST_TOOL", "claude".into());
    t.env.insert("TEST_MODEL", "claude-opus-5-6".into());
    let restart = "--redispatch --tool claude";
    // The shipped line is empty.
    let opus = sent(&t, &format!("{restart} --repin --model claude-opus-5-6"));
    assert_eq!(opus, plain);
    // The host switches it on without a new release.
    let host = t.home.join(".config/slop/spine.toml");
    put(&host, format!("[orders]\nclaude-opus-5-6 = '{order}'"));
    assert_eq!(sent(&t, restart), ordered);
    // A restart, now with the line that the author wrote.
    t.kickoff = Box::leak(format!("{plain}\n\n{order}").into_boxed_str());
    assert_eq!(sent(&t, restart), ordered);
    t.kickoff = plain;
    put(&host, "[orders]\nclaude-opus-5-6 = ''");
    assert_eq!(sent(&t, restart), plain);
    put(&host, "[orders]\nclaude-opus-5-6 = \"two\\nlines\"");
    let refused = t.launch(&["--redispatch", "--tool", "claude", "--preflight"]);
    assert!(refused.to_string().contains("one line"), "{refused}");
}

#[test]
fn an_unknown_mode_stops_a_new_launch_but_not_a_restart() {
    let mut t = World::new("slopmeister-mode");
    let args = ["--tool", "codex", "--model", "fixture-model"];
    let good = t.kickoff;
    t.kickoff = "Mode: warp\n\nCheck it.";
    let refused = t.launch(&args);
    assert!(
        refused.to_string().contains("unknown mode 'warp'"),
        "{refused}"
    );
    assert!(!t.ws.exists());
    // A note is a kickoff too.
    let overlay = t
        .home
        .join(".config/slop/overlay/plots/slopmeister/plot.toml");
    put(
        &overlay,
        PLOT.replace("tasks = \"github\"", "tasks = \"vault\""),
    );
    put(
        t.root.join("vault/task.md"),
        "Mode: spine-warp\n\nCheck it.\n",
    );
    let mut call = vec!["launch", path(&t.repo), "slopmeister", "slopmeister-mode"];
    call.extend(args);
    call.extend(["--note", "task.md"]);
    t.error(&t.home, &call, "unknown mode 'spine-warp'");
    assert!(!t.ws.exists());
    put(&overlay, PLOT);
    t.kickoff = good;
    assert_eq!(t.launch(&args)["ok"], true);
    t.kickoff = "Mode: warp\n\nCheck it.";
    let again = t.launch(&["--redispatch", "--tool", "codex"]);
    assert_eq!(again["ok"], true, "{again}");
}
