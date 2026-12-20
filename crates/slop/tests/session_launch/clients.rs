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
            let refused = t.launch(&[&args[..], &["--preflight"]].concat());
            assert!(refused["error"].as_str().unwrap().contains("agy guard") && !t.ws.exists());
            let paths = slop_core::api::paths::Paths::new(home).unwrap();
            let digest = slop_core::api::release::Digest::try_from("0".repeat(64)).unwrap();
            let dist = slop_setup::api::workspace_tree(&paths, &digest).unwrap();
            write_file(
                &home.join(".gemini/antigravity-cli/settings.json"),
                text(dist.join("agy/settings.json")),
                0o644,
            );
            let hooks = json!({"slopmeister-guard":{"PreToolUse":[{"matcher":"run_command","hooks":[{"type":"command","command":slop_policy::hooks::AGY_GUARD,"timeout":10}]}]}});
            put(home.join(".gemini/config/hooks.json"), hooks.to_string());
            symlink(SLOP, home.join(".local/bin/slop")).unwrap();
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
fn slot_port_conflicts() {
    check_port_conflicts("127.0.0.1");
    if std::net::TcpListener::bind("[::1]:0").is_ok() {
        check_port_conflicts("::1");
    }
}

fn check_port_conflicts(ip: &str) {
    use std::net::TcpListener;
    let (first, second, port) = (0..100)
        .find_map(|_| {
            let first = TcpListener::bind((ip, 0)).unwrap();
            let port = first.local_addr().unwrap().port();
            // A loopback-only bind can miss a connection on another interface.
            let second = TcpListener::bind(("0.0.0.0", port.checked_add(1)?)).ok()?;
            Some((first, second, port))
        })
        .unwrap();
    let name = "slopmeister-busy";
    let mut t = World::new(name);
    let slots = t.home.join("slots");
    t.env.insert("SLOT_STATE_DIR", path(&slots).into());
    put(
        t.home
            .join(".config/slop/overlay/plots/slopmeister/plot.toml"),
        PLOT.replace(
            "none = true",
            &format!("max = 2\n[slots.ports]\nAPP_PORT = {}", port - 1),
        ),
    );
    let up = [
        "slot",
        "up",
        path(&t.repo),
        "slopmeister",
        name,
        "--model",
        "fixture-model",
        "--confirm-timeout",
        "3",
    ];
    let conflict = format!("port {port} unavailable");
    t.error(&t.home, &[&up[..], &["--slot", "1"]].concat(), &conflict);
    let busy = t.error(&t.home, &up, &conflict);
    assert!(!t.ws.exists());
    drop(second);
    t.ok(&t.home, &up);
    assert!(text(t.ws.join(".slot.env")).contains("SLOT=2\n"));
    assert!(!slots.join("slopmeister-slot1").exists());
    assert!(
        busy["error"]
            .as_str()
            .unwrap()
            .contains(&format!("port {} unavailable", port + 1)),
        "{busy}"
    );
    drop(first);
}

#[test]
fn slot_setup_recovery() {
    let name = "slopmeister-repair";
    let mut t = World::new(name);
    let slots = t.home.join("slots");
    let data = slots.join("slopmeister-slot1");
    t.env.insert("SLOT_STATE_DIR", path(&slots).into());
    private_dir(&t.state);
    let listener = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    put(
        t.home
            .join(".config/slop/overlay/plots/slopmeister/plot.toml"),
        PLOT.replace(
            "none = true",
            &format!(
                "max = 1\nsetup = ['sh', 'prepare.sh']\n[slots.ports]\nAPP_PORT = {}\n[target.readiness]\nfiles = ['.env.local']",
                port - 1
            ),
        ),
    );
    put(
        t.repo.join("prepare.sh"),
        r#"set -eu
test ! -e "$PLOT_SESSION_STATE_DIR/live"
echo "$APP_PORT" >> attempts
if test -f allow; then echo "APP_PORT=$APP_PORT" > .env.local; fi
test -s .env.local || { echo 'seed failed: missing .env.local' >&2; exit 23; }
"#,
    );
    t.git(&t.repo, &["add", "prepare.sh"]);
    t.git(&t.repo, &["commit", "-m", "Add setup hook"]);
    let target = [
        path(&t.repo),
        "slopmeister",
        name,
        "--model",
        "fixture-model",
        "--confirm-timeout",
        "3",
    ];
    let up = [&["slot", "up"][..], &target].concat();
    drop(listener);
    let failure = t.error(&t.home, &up, "slot setup exited 23");
    let retry = [&["launch"][..], &target, &["--redispatch"]].concat();
    let env = t.ws.join(".slot.env");
    let allocation = text(&env);
    let output = t.ws.join(".env.local");
    let marker = data.join("prepared.json");
    assert!(!output.exists());
    assert_eq!(read(&marker)[0], false);
    assert_eq!(text(data.join(".slot.env")), allocation);
    assert!(!t.state.join("live").exists());
    fs::remove_file(&env).unwrap();
    t.error(&t.home, &retry, "unsafe allocation");
    put(&env, &allocation);
    put(data.join("tester.json"), "{}");
    t.error(&t.home, &retry, "lease");
    fs::remove_file(data.join("tester.json")).unwrap();
    let altered = format!("{allocation}UNDECLARED=1\n");
    for file in [&env, &data.join(".slot.env")] {
        put(file, &altered);
    }
    t.error(&t.home, &retry, "differs from declaration");
    put(&env, &allocation);
    put(data.join(".slot.env"), &allocation);
    let declaration = t
        .home
        .join(".config/slop/overlay/plots/slopmeister/plot.toml");
    let original = text(&declaration);
    put(
        &declaration,
        original.replace("setup = ['sh', 'prepare.sh']", ""),
    );
    t.error(&t.home, &retry, "declaration changed");
    put(&declaration, original);
    t.error(
        &t.home,
        &[&retry[..], &["--preflight"]].concat(),
        "preparation pending",
    );
    let failed_retry = t.error(&t.home, &retry, "slot setup exited 23");
    assert!(!t.state.join("live").exists());
    let log = data.join("setup.log");
    assert!(failed_retry["error"].as_str().unwrap().contains(path(&log)));
    assert!(failure["error"].as_str().unwrap().contains(path(&log)));
    assert!(text(&log).contains("seed failed: missing .env.local"));
    assert!(!output.exists());
    assert_eq!(read(&marker)[0], false);
    assert_eq!(log.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    put(t.ws.join("allow"), "");
    assert_eq!(t.ok(&t.home, &retry)["confirmed"], true);
    assert_eq!(text(&output), format!("APP_PORT={port}\n"));
    assert_eq!(read(&marker)[0], true);
    assert_eq!(text(&env), allocation);
    let live = t.state.join("live");
    fs::remove_file(&output).unwrap();
    t.error(&t.home, &retry, ".env.local");
    assert!(live.exists(), "missing output stopped the worker");
    put(&output, format!("APP_PORT={port}\n"));
    let original = text(&declaration);
    put(&declaration, original.replace("prepare.sh", "other.sh"));
    t.error(&t.home, &retry, "declaration changed");
    assert!(live.exists(), "changed setup stopped the worker");
    put(&declaration, original.replace("max = 1", "max = 2"));
    assert_eq!(t.ok(&t.home, &retry)["confirmed"], true);
    fs::rename(&marker, data.join("saved")).unwrap();
    symlink("saved", &marker).unwrap();
    t.error(&t.home, &retry, "invalid slot preparation record");
    assert!(live.exists(), "linked record stopped the worker");
    fs::remove_file(marker).unwrap();
    t.error(&t.home, &retry, "slop slot up");
    assert!(live.exists(), "legacy slot stopped the worker");
    assert_eq!(text(t.ws.join("attempts")), format!("{port}\n").repeat(3));
    assert_eq!(
        t.ok(&t.home, &[&up[..], &["--redispatch"]].concat())["confirmed"],
        true
    );
}

#[test]
fn installed_plot_queries() {
    let mut t = World::new("slopmeister-inspect");
    let overlay = t.root.join("overlay");
    put(
        overlay.join("plots/slopmeister/plot.toml"),
        PLOT.replace("none = true", "max = 2\n[slots.ports]\nAPP_PORT = 4100"),
    );
    let config = t.home.join(".config/slop");
    private_dir(&config);
    symlink(&overlay, config.join("overlay")).unwrap();
    let show = ["plots", "show", "--slots", "slopmeister"];
    assert!(
        t.ok(&t.home, &show)
            .as_str()
            .unwrap()
            .contains("port\tAPP_PORT\t4100")
    );
    let status = t.ok(&t.home, &["slot", "status"]);
    let inventory = status.as_str().unwrap();
    assert!(inventory.contains("slot 2: APP_PORT=4102") && inventory.contains("example-app:"));
    let guard =
        slop_core::api::lock::Lock::acquire(&t.home.join(".local/state/slop/launch-index.lock"))
            .unwrap();
    t.error(&t.home, &show, "retry");
    drop(guard);
    fs::rename(overlay.join("plots"), overlay.join("other")).unwrap();
    symlink("other", overlay.join("plots")).unwrap();
    t.error(&t.home, &["slot", "status"], "overlay/plots");
    for (source, base) in [("assets/plots", 4200), ("plots", 4300), ("custom", 4400)] {
        let dir = t.home.join(source);
        put(
            dir.join("slopmeister/plot.toml"),
            PLOT.replace("none = true", &format!("[slots.ports]\nAPP_PORT = {base}")),
        );
        if source == "custom" {
            t.env.insert("PLOT_DECLARATIONS", path(&dir).into());
        }
        assert!(
            t.ok(&t.home, &show)
                .as_str()
                .unwrap()
                .contains(&format!("port\tAPP_PORT\t{base}"))
        );
        assert!(
            t.ok(&t.home, &["slot", "status"])
                .as_str()
                .unwrap()
                .contains(&format!("slot 1: APP_PORT={}", base + 1))
        );
    }
}
