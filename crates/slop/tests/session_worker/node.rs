use super::*;

#[test]
fn takeover_and_handback_after_isolation_or_drain() {
    let w = World::new();
    let root = &w.home;
    for tool in ["codex", "claude"] {
        symlink("/usr/bin/true", root.join(tool)).unwrap();
    }
    write_file(
        &root.join("ssh"),
        br#"#!/bin/sh
set -eu
while [ "$#" -gt 3 ]; do shift; done
[ "$1" = -- ] && [ "$3" = ".local/bin/slop remote-stdio" ] || exit 2
case "$2" in alpha|beta) ;; *) exit 2 ;; esac
[ ! -e "$HOME/offline" ] || exit 255
export HOME="${HOME%/*}/$2"
exec "$TEST_SLOP" remote-stdio
"#,
        0o700,
    );
    let hosts = ["alpha", "beta"];
    for name in hosts {
        let home = root.join(name);
        let config = home.join(".config/slop");
        write_file(&config.join("host"), name, 0o600);
        save(
            &config.join("hosts.json"),
            &json!({"agent_hosts":{"hosts":{"alpha":{},"beta":{}}},"bots":{"hosts":{"alpha":{}}}}),
        )
        .unwrap();
        write_file(
            &home.join(".orca/bots/demo/bot.json"),
            r#"{"id":"demo"}"#,
            0o600,
        );
        write_file(
            &home.join(".ssh/slopmeister-remote.conf"),
            "Host alpha\nHost beta\n",
            0o600,
        );
        release(&home, b"demo", true);
    }
    let run = |host: &str, args: &str, err: &str| {
        let home = root.join(host);
        let mut cmd = w.slop(&[]);
        if !args.starts_with("launch ") {
            cmd.arg("node");
        }
        let (args, attested) = args
            .split_once(" --attested ")
            .map_or((args, None), |(a, b)| (a, Some(b)));
        cmd.args(args.split_whitespace());
        if let Some(text) = attested {
            cmd.args(["--attested", text]);
        }
        cmd.current_dir(home.join(".orca/bots/demo"))
            .env("HOME", &home)
            .env(
                "PATH",
                format!("{}:{}", root.display(), std::env::var("PATH").unwrap()),
            )
            .env("TEST_CALLS", home.join("calls"))
            .env("TEST_SLOP", SLOP)
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_STATE_HOME");
        let v = result(&mut cmd, i32::from(!err.is_empty()));
        if !err.is_empty() {
            assert!(
                v["error"].as_str().is_some_and(|s| s.contains(err)),
                "{args}: {v}"
            );
        }
        v
    };
    let node = |host: &str, args: &str| run(host, args, "");
    let take = "takeover --plot demo --from alpha";
    let back = "handback --plot demo";
    let unrelated = "launch slopmeister slopmeister-check --directory --preflight";
    run("beta", take, "has not drained");
    run(
        "beta",
        &format!("{take} --attested unreachable"),
        "isolation statement",
    );
    let fenced = "alpha cannot act or restart for demo. Successor is beta.";
    assert_eq!(
        node("beta", &format!("{take} --attested {fenced}"))["confirmed"],
        json!(["beta"])
    );
    let active = |host: &str| node(host, "status")["roster"]["active"].clone();
    assert_eq!(node("alpha", "status")["roster"]["plots"], json!({}));
    assert_eq!(node("alpha", "drain")["drained"], true);
    run("alpha", back, "has not drained");
    assert_eq!(node("alpha", "drain --host beta")["drained"], true);
    for host in hosts {
        run(host, unrelated, "node drained");
    }
    assert_eq!(node("alpha", back)["owner"]["generation"], 2);
    assert_eq!(active("alpha"), json!({"demo":2}));
    assert_eq!(active("beta"), json!({}));
    for host in hosts {
        assert_eq!(node(host, unrelated)["preflight"], true);
    }
    assert_eq!(node("beta", "drain --host alpha")["drained"], true);
    let state = root.join("beta/.local/state/slop");
    let index = state.join("launch-index.json");
    save(
        &index,
        &json!({"version":1,"refs":{"missing":"a".repeat(64)}}),
    )
    .unwrap();
    run("beta", take, "incomplete launch index");
    assert_eq!(active("beta"), json!({}));
    save(&index, &json!({"version":1,"refs":{}})).unwrap();
    private_dir(&state.join("launch-refs"));
    assert_eq!(node("beta", take)["confirmed"], json!(["alpha", "beta"]));
    assert_eq!(node("beta", "drain")["drained"], true);
    let offline = root.join("beta/offline");
    fs::write(&offline, "").unwrap();
    run("alpha", back, "handback committed, check former node drain");
    assert_eq!(active("alpha"), json!({"demo":4}));
    assert_eq!(node("beta", "status")["drained"], true);
    fs::remove_file(offline).unwrap();
    assert_eq!(node("alpha", back)["owner"]["generation"], 4);
    for host in hosts {
        assert_eq!(node(host, "status")["drained"], false);
    }
    assert_eq!(node("beta", "drain")["drained"], true);
    assert_eq!(node("alpha", back)["owner"]["generation"], 4);
    assert_eq!(node("beta", "status")["drained"], true);

    let first = format!("{unrelated} --managed-by bot:Demo");
    for plot in ["slopmeister", "example-app"] {
        assert_eq!(node("alpha", "drain")["drained"], true);
        node("beta", &format!("takeover --plot {plot} --from alpha"));
        node("beta", "drain");
        let handback = format!("handback --plot {plot}");
        if plot == "example-app" {
            let down = root.join("alpha/offline");
            fs::write(&down, "").unwrap();
            run("alpha", &handback, "remote unreachable");
            fs::remove_file(down).unwrap();
            assert_eq!(node("alpha", "status")["drained"], true);
            run("alpha", &first, "plot owner held or changed");
            let file = state.join("roster.json");
            let remote: Value = load(&file).unwrap();
            let mut changed = remote.clone();
            changed["plots"]["slopmeister"]["generation"] = 4.into();
            save(&file, &changed).unwrap();
            run("alpha", &handback, "owner comparison failed");
            assert_eq!(node("alpha", "status")["drained"], true);
            save(&file, &remote).unwrap();
        }
        node("alpha", &handback);
        assert_eq!(node("alpha", &first)["preflight"], true);
    }
    assert_eq!(
        active("alpha"),
        json!({"demo":4,"slopmeister":2,"example-app":2})
    );
    assert_eq!(
        node(
            "alpha",
            "launch example-notes example-notes-check --directory --preflight"
        )["preflight"],
        true
    );
    node("alpha", "drain");
    run(
        "alpha",
        "handback --plot example-app",
        "conflicting transfer records",
    );
    assert_eq!(node("alpha", "status")["drained"], true);
    run("alpha", &first, "plot owner held or changed");
}
