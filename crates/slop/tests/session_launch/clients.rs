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
    use std::net::TcpListener;
    let (first, second, port) = (0..100)
        .find_map(|_| {
            let first = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = first.local_addr().unwrap().port();
            let second = TcpListener::bind(("127.0.0.1", port.checked_add(1)?)).ok()?;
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
