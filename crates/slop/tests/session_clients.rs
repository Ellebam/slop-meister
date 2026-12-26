mod session_common;
use session_common::*;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
};

const SLOP: &str = env!("CARGO_BIN_EXE_slop");

fn cli(home: &Path) -> Command {
    let mut cmd = Command::new(SLOP);
    cmd.env_clear().env("HOME", home).current_dir(home).env(
        "PATH",
        format!("{}/.local/bin:/usr/bin:/bin", home.display()),
    );
    cmd
}

#[test]
fn opencode_start_routes_only_selected_references_and_preserves_args() {
    let sandbox = slop_testkit::api::Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home().canonicalize().unwrap();
    let client = home.join(".local/bin/opencode");
    write_file(
        &client,
        r#"#!/bin/sh
set -eu
test "$UNRELATED" = "op://example/item/unrelated"
test -z "${SLOPMEISTER_OP_RUN-}"
test -z "${SLOPMEISTER_OPENCODE_REFERENCES-}"
test "$1" = --prompt
test "$2" = "a b"
test "${PROVIDER-}" = fixture
echo started
"#,
        0o700,
    );
    write_file(
        &home.join(".config/slop/config.toml"),
        "[features]\nonepassword=true\n",
        0o600,
    );
    let tier = home.join(".config/slopmeister/op");
    write_file(
        &tier.join("tiers.json"),
        r#"{"tier-one":[{"name":"example"}],"tier-two":[]}"#,
        0o600,
    );
    write_file(&tier.join("tier-one.token"), "synthetic-only", 0o600);
    write_file(&home.join(".local/bin/op"), "#!/bin/sh\nexit 88\n", 0o700);
    write_file(
        &home.join("provider/op"),
        r#"#!/bin/sh
set -eu
test "$1" = run && test "$2" = --
test "$SLOPMEISTER_SECRET_BROKER" = 1
test "$OP_SERVICE_ACCOUNT_TOKEN" = synthetic-only
test "$PROVIDER" = op://example/item/provider
test -z "${UNRELATED-}"
test -z "${EXTRA-}"
shift 2
export PROVIDER=fixture SLOPMEISTER_OP_RUN=1
touch "$HOME/wrapper"
exec "$@"
"#,
        0o700,
    );
    write_file(
        &home.join(".config/opencode/opencode.jsonc"),
        "// {env:MISS}\n{\"apiKey\":\"{env:PROVIDER}\"}",
        0o600,
    );
    let mut cmd = cli(&home);
    cmd.env("XDG_RUNTIME_DIR", &home)
        .env(
            "PATH",
            format!(
                "{}/.local/bin:{}/provider:/usr/bin:/bin",
                home.display(),
                home.display()
            ),
        )
        .env("UNRELATED", "op://example/item/unrelated")
        .args(["opencode", "start", "--"])
        .arg(&client)
        .args(["--prompt", "a b"]);
    let marker = home.join("wrapper");
    assert!(!cmd.output().unwrap().status.success() && !marker.exists());
    write_file(
        &home.join(".config/slopmeister/opencode.env"),
        "PROVIDER=op://example/item/provider\nEXTRA=op://example/item/extra\n",
        0o600,
    );
    let out = cmd.output().unwrap();
    assert!(
        out.status.success() && out.stderr.is_empty() && marker.is_file(),
        "{out:?}"
    );
    assert_eq!(out.stdout, b"started\n");
    fs::remove_file(&marker).unwrap();
    assert!(
        cmd.env("PROVIDER", "fixture")
            .output()
            .unwrap()
            .status
            .success()
            && !marker.exists()
    );

    // A named model travels in a session of its own. Without that session no window may open.
    write_file(
        &client,
        r#"#!/bin/sh
set -eu
test "$PROVIDER" = fixture
if [ "$1 $2" = "session import" ]; then
    test "$4" = --standalone
    cp "$3" "$HOME/session.json"
    echo "$3" >>"$HOME/imports"
    [ "$(wc -l <"$HOME/imports")" -gt "${IMPORT_FAILS-0}" ] || { echo "Error: ${IMPORT_ERROR-Standalone server exited before reporting readiness} secret-output" >&2; exit 1; }
    exit 0
fi
printf '%s\n' "$@" >"$HOME/window"
"#,
        0o700,
    );
    let ws = home.join("work");
    fs::create_dir(&ws).unwrap();
    let start = |id: &str| {
        let mut start = cli(&home);
        for (name, value) in cmd.get_envs() {
            start.env(name, value.unwrap());
        }
        start
            .env_remove("PROVIDER")
            .args(["opencode", "start", "--model", "one/two/three"])
            .args(["--session", id, "--"])
            .arg(&client)
            .arg(&ws)
            .args(["--standalone", "--prompt", "a b"]);
        start
    };
    let window = home.join("window");
    // A number that the launcher could not read again reaches no client.
    let refused = start("ses_../0").output().unwrap();
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("invalid OpenCode session"),
        "{refused:?}"
    );
    assert!(!window.exists() && !home.join("session.json").exists());
    let mut start = start("ses_one");
    let imports = home.join("imports");
    let calls = || fs::read_to_string(&imports).unwrap().lines().count();
    // Only a server that stopped at once gets a second import, any other error is final.
    for (error, count) in [
        ("Standalone server exited before reporting readiness", 2),
        ("Failed to import session: Bad Request", 1),
    ] {
        let refused = start
            .env("IMPORT_FAILS", "2")
            .env("IMPORT_ERROR", error)
            .output()
            .unwrap();
        assert!(!refused.status.success() && !window.exists() && marker.is_file());
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(
            stderr.contains("could not open the session") && stderr.contains("docs/opencode.md"),
            "{refused:?}"
        );
        assert!(
            !stderr.contains("model") && !stderr.contains("secret-output"),
            "{refused:?}"
        );
        assert_eq!(calls(), count, "{error}");
        fs::remove_file(&imports).unwrap();
    }
    start.env_remove("IMPORT_ERROR");
    // Another OpenCode that creates the database at the same moment can break the first import.
    let out = start.env("IMPORT_FAILS", "1").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(calls(), 2);
    fs::remove_file(&imports).unwrap();
    let out = start.env_remove("IMPORT_FAILS").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(calls(), 1);
    let session: serde_json::Value =
        serde_json::from_slice(&fs::read(home.join("session.json")).unwrap()).unwrap();
    let info = &session["info"];
    assert_eq!(
        info["model"],
        serde_json::json!({"id":"two/three","providerID":"one"})
    );
    assert_eq!(info["location"]["directory"], ws.to_str().unwrap());
    assert_eq!(info["id"], "ses_one");
    let expected = format!(
        "--session\nses_one\n{}\n--standalone\n--prompt\na b\n",
        ws.display()
    );
    assert_eq!(fs::read_to_string(&window).unwrap(), expected);
}

#[test]
fn dispatcher_permission_modes_without_starting_a_worker() {
    let sandbox = slop_testkit::api::Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home().canonicalize().unwrap();
    let digest = release(&home, b"pinned", true);
    private_dir(&home.join(".local/bin"));
    for client in ["claude", "codex"] {
        symlink("/usr/bin/true", home.join(".local/bin").join(client)).unwrap();
    }
    write_file(&home.join(".config/slop/host"), "guest", 0o600);
    // An older Orca knows no Claude accounts, and the caller names the folder of an unused one.
    let orca = home.join("orca");
    let none = r#"echo '{"ok":false,"error":{"code":"invalid_argument"}}'"#;
    slop_testkit::api::write_program(&orca, format!("#!/bin/sh\n{none}\n"), 0o700);
    let run = |args: &[&str]| {
        let out = cli(&home)
            .env("DISPATCH_NO_LAUNCH", "1")
            .env("PLOT_SESSION_ORCA", &orca)
            .env("CLAUDE_CONFIG_DIR", home.join("claude-profiles/old"))
            .env("DISPATCH_STATE_DIR", home.join("records"))
            .args(["--json", "dispatch"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.stderr.is_empty(), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let reply = run(&["codex", "--host-name", "--model", "fixture"]);
    assert_eq!(reply["ok"], true, "{reply}");
    let row = &reply["result"];
    let workspace = row["workspace"].as_str().unwrap();
    let ws = Path::new(workspace);
    assert!(
        ws.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("dispatcher-guest-codex-codex-")
    );
    assert_eq!(row["skipped"], true);
    let read =
        |path| serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap();
    let state = read(ws.join(".slopmeister-config/state.json"));
    assert_eq!(state["run"], "dispatcher");
    assert_eq!(state["release"], digest);
    assert_eq!(state["unattended"], true);
    assert!(
        cli(&home)
            .args(["workspace", "check", workspace])
            .output()
            .unwrap()
            .status
            .success()
    );
    let kickoff = Path::new(row["kickoff"].as_str().unwrap());
    assert_eq!(
        kickoff.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(
        fs::read_to_string(kickoff)
            .unwrap()
            .starts_with("slopmeister-dispatcher=guest-codex role=standing")
    );
    let cmd = row["command"].as_str().unwrap();
    assert!(
        cmd.contains("--model fixture")
            && cmd.contains("--dangerously-bypass-approvals-and-sandbox")
    );
    let config: toml::Table =
        toml::from_str(&fs::read_to_string(home.join(".codex/config.toml")).unwrap()).unwrap();
    assert_eq!(
        config["projects"][workspace]["trust_level"].as_str(),
        Some("trusted")
    );
    for flags in [
        &["agy"][..],
        &["codex", "--open"],
        &["codex", "../bad"],
        &["codex", "name", "--host-name"],
    ] {
        assert_eq!(run(flags)["ok"], false);
    }
    assert_eq!(ws.parent().unwrap().read_dir().unwrap().count(), 1);
    let other = run(&["claude", "worker"]);
    assert_eq!(other["ok"], true, "{other}");
    assert!(
        other["result"]["command"]
            .as_str()
            .unwrap()
            .contains("--dangerously-skip-permissions")
    );
    let paths = slop_core::api::paths::Paths::new(&home).unwrap();
    let dist = slop_setup::api::workspace_tree(&paths, &digest.try_into().unwrap()).unwrap();
    let dispatcher = Path::new(other["result"]["workspace"].as_str().unwrap());
    for file in [
        dist.join("claude/settings.json"),
        dist.join("claude/bots/bot-settings.json.tmpl"),
        dispatcher.join(".claude/access-settings.json"),
    ] {
        let settings = read(file.clone());
        let deny = settings["permissions"]["deny"].as_array().unwrap();
        for tool in [
            "ListAgents",
            "ReadNotifications",
            "ReportFindings",
            "ScheduleWakeup",
        ] {
            assert!(!deny.iter().any(|rule| rule == tool), "{file:?} {tool}");
        }
    }
    println!(
        "{} dispatcher argv claude bypassPermissions codex full",
        std::env::consts::OS
    );
    write_file(
        &home.join(".config/slop/config.toml"),
        "permissions.mode='ask-first'\n",
        0o600,
    );
    for (tool, flag) in [
        ("claude", "--permission-mode auto"),
        ("codex", "approval_policy="),
    ] {
        let reply = run(&[tool, "limited"]);
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(reply["result"]["command"].as_str().unwrap().contains(flag));
    }
    assert_eq!(
        read(home.join(".claude.json"))["projects"][other["result"]["workspace"].as_str().unwrap()]
            ["hasTrustDialogAccepted"],
        true
    );
}
