mod session_common;
use session_common::*;
use slop_testkit::api::{run_with_input, text_for};
use std::{
    fs,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
};

#[test]
fn dedicated_route_and_remote_role_required_before_slot_reads() {
    let sandbox = slop_testkit::api::Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home().canonicalize().unwrap();
    let ssh = home.join(".ssh");
    let config = ssh.join("slopmeister-remote.conf");
    let route = "Host sample\n";
    write_file(&config, route, 0o600);
    write_file(
        &home.join("ssh"),
        r#"#!/bin/sh
set -eu
test "$1" = -F
shift 2
while [ "$1" = -o ]; do shift 2; done
test "$#" = 3 && test "$1" = -- && test "$2" = sample && test "$3" = ".local/bin/slop remote-stdio" || exit 255
echo called >> "$HOME/calls"
export HOME="$TEST_REMOTE_HOME"
exec "$EXE" remote-stdio
"#,
        0o700,
    );
    let local = home.join(".config/slop");
    let host = local.join("host");
    write_file(&host, "sample", 0o600);
    write_file(
        &local.join("hosts.json"),
        r#"{"agent_hosts":{"hosts":{"sample":{}}}}"#,
        0o600,
    );
    write_file(
        &local.join("config.toml"),
        "[features]\nslots=true\n",
        0o600,
    );
    let command = |sender: &Path, args: &[&str]| {
        let exe = env!("CARGO_BIN_EXE_slop");
        let mut cmd = Command::new(exe);
        cmd.env_clear()
            .current_dir(if args.contains(&"--managed-by") {
                sender.join(".orca/bots/sample")
            } else {
                home.clone()
            })
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .env("HOME", sender)
            .env("EXE", exe)
            .env("TEST_REMOTE_HOME", &home)
            .env("PATH", format!("{}:/usr/bin:/bin", home.display()))
            .env("PLOT_SESSION_ORCA", home.join("orca"))
            .arg("--json")
            .args(args)
            .args(["--host", "sample"]);
        cmd
    };
    let run = |sender: &Path, args: &[&str]| {
        let mut cmd = command(sender, args);
        let out = run_with_input(&mut cmd, text_for(args, "Mode: freeform\n\nCheck it.\n"));
        let reply = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap();
        (out.status.code().unwrap(), reply)
    };
    let status = |ok| {
        let (_, v) = run(&home, &["slot", "status", home.to_str().unwrap()]);
        assert_eq!(v["ok"], ok, "{v}");
    };
    status(true);
    let dotfiles = home.join("dotfiles");
    private_dir(&dotfiles);
    fs::rename(&ssh, home.join("settings")).unwrap();
    symlink(home.join("settings"), dotfiles.join("ssh")).unwrap();
    symlink("dotfiles/ssh", &ssh).unwrap();
    status(true);
    let calls = || {
        fs::read_to_string(home.join("calls"))
            .unwrap()
            .lines()
            .count()
    };
    fs::set_permissions(&dotfiles, fs::Permissions::from_mode(0o777)).unwrap();
    status(false);
    assert_eq!(calls(), 2);
    fs::set_permissions(&dotfiles, fs::Permissions::from_mode(0o700)).unwrap();
    fs::rename(&config, home.join("route")).unwrap();
    symlink("../route", &config).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o666)).unwrap();
    status(false);
    assert_eq!(calls(), 2);
    write_file(
        &home.join("route"),
        "Host sample\nHost *\n  AddressFamily inet\n  IdentitiesOnly yes\n",
        0o600,
    );
    status(true);
    for value in [
        "Host *",
        "Host *\nHost sample",
        "Host sample\nHost s*",
        "Host sample\nHost *\nInclude extra",
        "Host sample\nHost sample",
    ] {
        fs::write(&config, format!("{value}\n")).unwrap();
        status(false);
        assert_eq!(calls(), 3);
    }
    fs::write(&config, route).unwrap();
    fs::write(&host, "different").unwrap();
    status(false);
    assert_eq!(
        run(
            &home,
            &["claims", "inspect", "--workspace", home.to_str().unwrap()]
        )
        .1["ok"],
        false
    );
    assert_eq!(calls(), 5);
    fs::write(host, "sample").unwrap();
    fs::write(local.join("config.toml"), "[features]\norca=true\n").unwrap();
    // macOS keeps lsof in /usr/sbin, outside the PATH of this test.
    write_file(&home.join("lsof"), "#!/bin/sh\nexit 0\n", 0o700);
    let digest = release(&home, b"pinned", true);
    let sender = home.join("sender");
    write_file(&sender.join(".ssh/slopmeister-remote.conf"), route, 0o600);
    let args = [
        "launch",
        "slopmeister",
        "slopmeister-remote",
        "--directory",
        "--tool",
        "codex",
        "--preflight",
    ];
    let (code, refused) = run(&sender, &args);
    assert_eq!(code, 1, "{refused}");
    assert_eq!(
        refused["error"], "remote launch refused: worker tool codex unavailable",
        "{refused}"
    );
    let clients = home.join(".local/bin");
    let codex = clients.join("codex");
    write_file(&codex, "#!/bin/sh\nexit 0\n", 0o700);
    fs::set_permissions(&codex, fs::Permissions::from_mode(0o600)).unwrap();
    symlink("/usr/bin/true", clients.join("claude")).unwrap();
    assert_eq!(run(&sender, &args).1["ok"], false);
    fs::set_permissions(codex, fs::Permissions::from_mode(0o700)).unwrap();
    let (_, ready) = run(&sender, &args);
    assert_eq!(ready["result"]["release"], digest, "{ready}");
    assert_eq!(ready["result"]["worker"]["tool"], "codex");
    let (_, default) = run(&sender, &[&args[..4], &["--preflight"]].concat());
    assert_eq!(default["result"]["worker"]["tool"], "claude", "{default}");
    let ws = home.join(".slop/sessions/slopmeister-remote");
    assert!(!ws.exists());
    private_dir(&ws);
    let (_, duplicate) = run(&sender, &args[..6]);
    assert!(
        duplicate["error"]
            .as_str()
            .unwrap()
            .contains("existing workspace"),
        "{duplicate}"
    );
    assert_eq!(ws.read_dir().unwrap().count(), 0);

    // A refusal before any task-state write keeps its reason and exit code.
    let absent = "~/absent-repository";
    let (code, refused) = run(
        &sender,
        &[
            "launch",
            absent,
            "slopmeister",
            "slopmeister-early",
            "--tool",
            "codex",
        ],
    );
    assert_eq!(code, 1, "{refused}");
    assert_eq!(
        refused["error"], "remote launch refused: missing repository",
        "{refused}"
    );
    assert!(!home.join("absent-repository").exists());

    // A refused request names its field.
    let field = "slopmeister-field";
    let (_, refused) = run(&sender, &["launch", "relative/repo", "slopmeister", field]);
    let message = refused["error"].as_str().unwrap();
    assert!(
        message.starts_with("remote launch refused: invalid request: repository"),
        "{refused}"
    );

    // Text on stdin would be lost with --issue, so the sender refuses it, also for a preflight.
    let issue = ["launch", absent, "slopmeister", field, "--issue", "5"];
    for extra in [&[][..], &["--preflight"]] {
        let (stdin, mut text) = std::io::pipe().unwrap();
        text.write_all(b"Orders that would be lost.\n").unwrap();
        let mut cmd = command(&sender, &[&issue, extra].concat());
        let out = cmd.stdin(stdin).output().unwrap();
        let refused: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let message = refused["error"].as_str().unwrap();
        assert!(message.contains("--issue-id 5"), "{refused}");
    }
    assert!(!home.join(".slop/sessions/slopmeister-early").exists());

    write_file(
        &home.join("orca"),
        r#"#!/bin/sh
case "$1 $2" in
    "bot list") echo '{"ok":true,"result":{"bots":[{"name":"sample","id":"sample-id"}]}}' ;;
    "bot chats") echo '{"ok":true,"result":{"bot":"sample","chats":[{"self":true}]}}' ;;
    "repo list") echo '{"ok":true,"result":{"repos":[]}}' ;;
    "terminal list") echo '{"ok":true,"result":{"truncated":false,"terminals":[]}}' ;;
    *) exit 1 ;;
esac
"#,
        0o700,
    );
    let overlay = local.join("overlay/plots/slopmeister/plot.toml");
    write_file(
        &overlay,
        concat!(
            include_str!("../../../assets/plots/slopmeister/plot.toml"),
            "\n[target.readiness]\nfiles=['.env.local']\n"
        ),
        0o600,
    );
    let mut missing = args[..6].to_vec();
    missing[2] = "slopmeister-missing";
    let (_, reply) = run(&sender, &missing);
    let message = reply["error"].as_str().unwrap();
    assert!(
        message.starts_with("uncertain_mutation: readiness")
            && message.contains(".env.local")
            && message.contains("Repair"),
        "{reply}"
    );
    assert!(message.contains("; exists: workspace /"), "{reply}");
    let sessions = home.join(".slop/sessions");
    assert!(sessions.join("slopmeister-missing").is_dir());

    // An unclassified failure keeps the reason a local caller reads and says that no workspace exists.
    fs::set_permissions(&sessions, fs::Permissions::from_mode(0o777)).unwrap();
    missing[2] = "slopmeister-unsafe";
    let (_, reply) = run(&sender, &missing);
    let message = reply["error"].as_str().unwrap();
    assert!(
        message.starts_with("uncertain_mutation: unsafe")
            && message.ends_with("; exists: no workspace"),
        "{reply}"
    );
    assert!(!sessions.join(missing[2]).exists());
    fs::set_permissions(&sessions, fs::Permissions::from_mode(0o700)).unwrap();
    write_file(&sender.join(".config/slop/host"), "control", 0o600);
    write_file(
        &sender.join(".orca/bots/sample/bot.json"),
        r#"{"id":"sample-id"}"#,
        0o600,
    );
    write_file(
        &local.join("hosts.json"),
        r#"{"agent_hosts":{"hosts":{"sample":{}}},"bots":{"hosts":{"control":{}}}}"#,
        0o600,
    );
    missing[2] = "slopmeister-managed";
    missing.extend(["--managed-by", "bot:sample"]);
    let (code, managed) = run(&sender, &missing);
    assert_eq!(code, 1, "{managed}");
    let message = managed["error"].as_str().unwrap();
    for item in [
        "uncertain_mutation: readiness",
        "ms)",
        "manager=control:bot:sample host=sample worker=slopmeister-managed",
        ".env.local",
        "Repair",
    ] {
        assert!(message.contains(item), "{managed}");
    }
    fs::remove_file(&overlay).unwrap();

    // Unreachable Orca refuses before creating the remote workspace.
    write_file(
        &home.join("orca"),
        "#!/bin/sh\necho called >> \"$HOME/orca-calls\"\nexit 1\n",
        0o700,
    );
    let pre_orca = &[
        "launch",
        "slopmeister",
        "slopmeister-no-orca",
        "--directory",
        "--tool",
        "codex",
    ];
    let (code, refused) = run(&sender, pre_orca);
    assert_eq!(code, 1, "{refused}");
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("remote launch refused:")),
        "{refused}"
    );
    assert!(!home.join(".slop/sessions/slopmeister-no-orca").exists());
    assert!(home.join("orca-calls").exists(), "{refused}");

    // A failure after workspace creation keeps uncertain_mutation, names what exists, and builds the remote retry locally.
    write_file(
        &home.join("orca"),
        r#"#!/bin/sh
echo "$1 $2" >> "$HOME/orca-late-calls"
case "$1 $2" in
    "repo list") echo '{"ok":true,"result":{"repos":[]}}' ;;
    "repo add") echo '{"ok":true,"result":{}}' ;;
    "terminal list") echo '{"ok":true,"result":{"truncated":false,"terminals":[]}}' ;;
    "terminal create") echo '{"ok":false,"error":{"code":"execution_failed"}}'; exit 1 ;;
    *) echo '{"ok":true,"result":{}}' ;;
esac
"#,
        0o700,
    );
    let late = &[
        "launch",
        "slopmeister",
        "slopmeister-late",
        "--directory",
        "--tool",
        "codex",
        "--set",
        "security=normal",
    ];
    let (code, uncertain) = run(&sender, late);
    assert_eq!(code, 1, "{uncertain}");
    let msg = uncertain["error"].as_str().unwrap();
    for expected in [
        "uncertain_mutation: orca terminal create failed (execution_failed)",
        "exists:",
        "slopmeister-late",
        "state.json",
        "pending.json",
        "no terminal observed in Orca",
        "retry: ikarus launch slopmeister slopmeister-late --directory --redispatch --tool codex --host sample < <kickoff-file>",
    ] {
        assert!(msg.contains(expected), "missing {expected:?} in {msg}");
    }
    assert!(!msg.contains("--set"), "pinned flag leaked: {msg}");
    assert!(home.join(".slop/sessions/slopmeister-late").is_dir());
    assert!(home.join("orca-late-calls").exists(), "{uncertain}");

    // A refused reload names a command for the sender, so it keeps the host.
    let ws = home.join(".slop/sessions/slopmeister-late");
    let rules =
        || ["AGENTS.md", "CLAUDE.md"].map(|name| fs::read_to_string(ws.join(name)).unwrap());
    let before = rules();
    let plot = include_str!("../../../assets/plots/slopmeister/plot.toml");
    let tight = format!("{plot}\n[autopilot]\nacceptance = \"operator\"\n");
    write_file(&overlay, tight, 0o600);
    let reload = [
        "launch",
        "slopmeister",
        "slopmeister-late",
        "--directory",
        "--reload",
    ];
    let (code, refused) = run(&sender, &reload);
    assert_eq!(code, 1, "{refused}");
    let msg = refused["error"].as_str().unwrap();
    for expected in [
        "The worker has proof in",
        "the planet now says operator",
        "ikarus launch slopmeister slopmeister-<new-name> --directory --tool codex --host sample < <kickoff-file>",
    ] {
        assert!(msg.contains(expected), "missing {expected:?} in {msg}");
    }
    assert_eq!(rules(), before);
}

#[test]
fn remote_launch_preflight_finds_cargo_without_cargo_on_path() {
    let sandbox = slop_testkit::api::Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home().canonicalize().unwrap();
    let remote_home = home.join("remote");
    let sender = home.join("sender");
    private_dir(&remote_home);
    private_dir(&sender);

    let git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git on host PATH");
    let sys = home.join("sys");
    private_dir(&sys);
    symlink(&git, sys.join("git")).unwrap();
    let remote_path = format!("{}:/bin", sys.display());

    let route = "Host sample\n";
    write_file(&sender.join(".ssh/slopmeister-remote.conf"), route, 0o600);
    write_file(
        &home.join("ssh"),
        r#"#!/bin/sh
set -eu
test "$1" = -F
shift 2
while [ "$1" = -o ]; do shift 2; done
test "$#" = 3 && test "$1" = -- && test "$2" = sample && test "$3" = ".local/bin/slop remote-stdio" || exit 255
export HOME="$TEST_REMOTE_HOME"
export PATH="$TEST_REMOTE_PATH"
unset CARGO_HOME
exec "$EXE" remote-stdio
"#,
        0o700,
    );

    let local = remote_home.join(".config/slop");
    write_file(&local.join("host"), "sample", 0o600);
    write_file(
        &local.join("hosts.json"),
        r#"{"agent_hosts":{"hosts":{"sample":{}}}}"#,
        0o600,
    );
    write_file(&local.join("config.toml"), "[features]\norca=true\n", 0o600);
    let digest = release(&remote_home, b"pinned", true);
    write_file(
        &remote_home.join(".local/bin/codex"),
        "#!/bin/sh\nexit 0\n",
        0o700,
    );

    let repo = remote_home.join("repo");
    private_dir(&repo);
    for args in [
        &["init", "-q"][..],
        &["config", "user.name", "Test"][..],
        &["config", "user.email", "test@example.test"][..],
        &["commit", "--allow-empty", "-q", "-m", "init"][..],
    ] {
        let status = Command::new(&git)
            .current_dir(&repo)
            .env_clear()
            .env("HOME", &remote_home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    }

    let run = || {
        let exe = env!("CARGO_BIN_EXE_slop");
        // This preflight reads no text.
        let out = Command::new(exe)
            .env_clear()
            .current_dir(&sender)
            .env("HOME", &sender)
            .env("EXE", exe)
            .env("TEST_REMOTE_HOME", &remote_home)
            .env("TEST_REMOTE_PATH", &remote_path)
            .env("PATH", format!("{}:/usr/bin:/bin", home.display()))
            .arg("--json")
            .args([
                "launch",
                repo.to_str().unwrap(),
                "slopmeister",
                "slopmeister-remote-cargo",
                "--tool",
                "codex",
                "--preflight",
                "--host",
                "sample",
            ])
            .output()
            .unwrap();
        let reply = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap();
        (out.status.code().unwrap(), reply)
    };

    let ws = repo.join(".worktrees/slopmeister-remote-cargo");
    let cargo_bin = remote_home.join(".cargo/bin");
    let (code, missing) = run();
    assert_eq!(code, 1, "{missing}");
    let error = missing["error"].as_str().unwrap();
    for expected in [
        "remote launch refused: readiness (",
        "Missing standard gate programs on this host: cargo",
        "Searched:",
        sys.to_str().unwrap(),
        "/bin",
        cargo_bin.to_str().unwrap(),
    ] {
        assert!(error.contains(expected), "missing {expected:?} in {error}");
    }
    assert!(!ws.exists());

    // Non-executable cargo in remote ~/.cargo/bin must still refuse.
    write_file(&cargo_bin.join("cargo"), "#!/bin/sh\nexit 0\n", 0o600);
    let (code, non_exec) = run();
    assert_eq!(code, 1, "{non_exec}");
    assert!(
        non_exec["error"]
            .as_str()
            .unwrap()
            .contains("Missing standard gate programs on this host: cargo"),
        "{non_exec}"
    );
    assert!(!ws.exists());
    fs::remove_file(cargo_bin.join("cargo")).unwrap();

    // Symlinked executable cargo in remote ~/.cargo/bin passes remote preflight.
    write_file(&cargo_bin.join("rustup"), "#!/bin/sh\nexit 0\n", 0o700);
    symlink("rustup", cargo_bin.join("cargo")).unwrap();
    let (code, ready) = run();
    assert_eq!(code, 0, "{ready}");
    assert_eq!(ready["ok"], true, "{ready}");
    assert_eq!(ready["result"]["preflight"], true, "{ready}");
    assert_eq!(ready["result"]["gate"], "standard", "{ready}");
    assert_eq!(ready["result"]["release"], digest, "{ready}");
    assert!(!ws.exists());
}
