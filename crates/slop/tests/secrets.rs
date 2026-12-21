#[path = "install/binary.rs"]
mod binary;

use std::{fs, process::Command};

#[test]
fn literal_run_requires_opt_in_and_keeps_child_status() {
    let home = std::env::temp_dir().join(format!("slop-literal-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    let mut op = Command::new(env!("CARGO_BIN_EXE_slop"));
    op.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("SLOPMEISTER_SECRET_BROKER", "1")
        .env("OP_SERVICE_ACCOUNT_TOKEN", "unused")
        .args([
            "op",
            "run",
            "--",
            "/bin/sh",
            "-c",
            r#"test -z "${OP_SERVICE_ACCOUNT_TOKEN+x}" && printf ok; exit 23"#,
        ]);
    let off = op.output().unwrap();
    let config = home.join(".config/slop");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("config.toml"), "[features]\nonepassword=true\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(
        config.join("config.toml"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let on = op.output().unwrap();
    fs::remove_dir_all(home).unwrap();
    assert_eq!(on.status.code(), Some(23));
    assert_eq!(on.stdout, b"ok");
    assert!(on.stderr.is_empty());
    assert_eq!(off.status.code(), Some(78));
    assert!(off.stdout.is_empty());
    assert!(String::from_utf8_lossy(&off.stderr).contains("onepassword"));
}

#[test]
fn tier_two_requires_a_reason_and_a_command() {
    let output = Command::new(env!("CARGO_BIN_EXE_slop"))
        .env_clear()
        .args(["op", "tier-two", "--", "/usr/bin/true"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unmarked"));
}

#[test]
fn installed_alias_checks_provider_and_approval() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let status = Command::new("node")
        .current_dir(root)
        .arg("fixtures/secrets/op.mjs")
        .arg(env!("CARGO_BIN_EXE_slop"))
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn shell_cannot_write_or_select_a_service_without_a_launch() {
    for (action, reason) in [
        ("jira-read", "service_actions"),
        ("jira-write", "NATIVE_APPROVAL_REQUIRED"),
        ("op", "ARGUMENTS_NOT_SUPPORTED"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_slop"))
            .env_clear()
            .args(["action", action, "--issue", "DEMO-1"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(reason));
    }
}

#[test]
fn jira_read_help_prints_supported_options() {
    for args in [
        &["action", "jira-read", "--help"][..],
        &["action", "jira-read", "-h"][..],
        &["action", "jira-read", "--plot", "demo", "--help"][..],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_slop"))
            .env_clear()
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8_lossy(&out.stdout);
        for opt in [
            "--backlog",
            "--issue",
            "--related",
            "--issues",
            "--find",
            "--text",
            "--summary",
            "--project",
            "--component",
            "--label",
            "--status-category",
            "--assignee",
            "--sprint",
            "--epic",
            "--parent",
            "--board",
            "--filter",
            "--keys",
            "--linked-to",
            "--order",
            "--projects",
            "--boards",
            "--sprints",
            "--permissions",
            "--start",
            "--limit",
        ] {
            assert!(text.contains(opt), "{args:?} missing {opt}:\n{text}");
        }
    }
}

#[test]
fn installed_bot_brokers_without_a_worker_mark() {
    use slop_testkit::api::Sandbox;
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        path::Path,
    };
    let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home();
    let bot = home.join(".orca/bots/sample");
    let config = home.join(".config/slop");
    let tier = home.join(".config/slopmeister/op");
    for dir in [
        &bot,
        &config.join("overlay"),
        &tier,
        &home.join("dist/claude/skills"),
        &home.join("alias"),
    ] {
        fs::create_dir_all(dir).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let put = |path, text: &str, mode| {
        fs::write(&path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    put(config.join("host"), "test", 0o600);
    put(
        config.join("config.toml"),
        "[features]\nonepassword=true\n",
        0o600,
    );
    put(config.join("overlay/job.md"), "Sample", 0o600);
    let manifest = config.join("overlay/bots.toml");
    put(home.join("dist/claude/CLAUDE.md"), "Global", 0o600);
    let roster = r#"version=1
global="job.md"
shared="job.md"
[[bots]]
name="Sample"
host="test"
role="manager"
plots=[]
skills=[]
tool="agy"
model="default"
job="job.md"
"#;
    let slop = binary::slop(&sandbox);
    symlink(&slop, home.join("alias/op")).unwrap();
    put(
        tier.join("tiers.json"),
        r#"{"tier-one":[{"name":"Sample"}],"tier-two":[{"name":"Other"}]}"#,
        0o600,
    );
    put(tier.join("tier-one.token"), "synthetic-only", 0o600);
    put(bot.join("one.env"), "LOOKUP=op://Sample/Demo/value", 0o600);
    put(bot.join("two.env"), "LOOKUP=op://Other/Demo/value", 0o600);
    put(
        home.join("op"),
        r#"#!/bin/sh
set -eu
touch "$PWD/contact"
test "${OP_SERVICE_ACCOUNT_TOKEN:-}" = synthetic-only || exit 92
test "$OP_BIOMETRIC_UNLOCK_ENABLED" = false
test -z "${OP_RUN_NO_MASKING+x}"
test "$LOOKUP" = op://Sample/Demo/value
test "$1" = run && test "$2" = -- || exit 93
shift 2
export LOOKUP=synthetic-result
result=$("$@")
test "$result" = synthetic-result
echo '[masked]'
"#,
        0o700,
    );
    put(
        home.join("lookup"),
        r#"#!/bin/sh
set -eu
test -z "${OP_SERVICE_ACCOUNT_TOKEN+x}"
printf '%s' "$LOOKUP"
"#,
        0o700,
    );
    let run = |args: &[&str]| {
        sandbox
            .command(home.join("alias/op"))
            .current_dir(&bot)
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .env(
                "PATH",
                std::env::join_paths([home, Path::new("/usr/bin"), Path::new("/bin")]).unwrap(),
            )
            .env("OP_RUN_NO_MASKING", "1")
            .args(args)
            .output()
            .unwrap()
    };
    let lookup = ["run", "--env-file=one.env", "--", "lookup"];
    let registration = |agent: &str, model: &str| {
        put(
            bot.join("bot.json"),
            &format!(r#"{{"id":"sample-id","name":"Sample","agent":"{agent}","model":"{model}"}}"#),
            0o600,
        );
    };
    registration("antigravity", "default");
    put(manifest.clone(), roster, 0o600);
    let out = sandbox.command(&slop).arg("install").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let profile = bot.join(".slop/bot.json");
    let installed = fs::read(&profile).unwrap();
    let ledger = home.join(".local/state/slop/install.json");
    let receipt = fs::read(&ledger).unwrap();
    for agent in ["antigravity", "claude", "codex", "opencode", "agy"] {
        registration(agent, "default");
        let result = run(&lookup);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(result.stdout, b"[masked]\n");
        fs::remove_file(bot.join("contact")).unwrap();
    }
    registration("agy", "another-model");
    assert_eq!(run(&lookup).stdout, b"[masked]\n");
    fs::remove_file(bot.join("contact")).unwrap();
    assert_eq!(fs::read(&ledger).unwrap(), receipt);
    assert_eq!(fs::read(&profile).unwrap(), installed);
    put(bot.join("SOUL.md"), "Updated locally", 0o600);
    put(config.join("overlay/job.md"), "Updated job", 0o600);
    let out = sandbox.command(&slop).arg("install").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(fs::read(&profile).unwrap(), installed);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), roster);
    assert_eq!(
        fs::read_to_string(bot.join("SOUL.md")).unwrap(),
        "Updated locally"
    );
    assert_eq!(run(&lookup).stdout, b"[masked]\n");
    fs::remove_file(bot.join("contact")).unwrap();
    let unmarked = sandbox
        .command(home.join("alias/op"))
        .current_dir(&bot)
        .args(lookup)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&unmarked.stderr).contains("bot"));
    for (dir, chat) in [(&bot, "wrong/chat"), (&bot.join(".slop"), "chat")] {
        let out = sandbox
            .command(home.join("alias/op"))
            .current_dir(dir)
            .env("ORCA_AGENT_SESSION_ID", chat)
            .args(lookup)
            .output()
            .unwrap();
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("unverified")
        );
    }
    for (args, reason) in [
        (
            &["tier-two", "--reason", "test", "--", "lookup"][..],
            "denied",
        ),
        (&["read", "op://Sample/Demo/value"][..], "denied"),
        (&["run", "--no-masking", "--", "lookup"], "masking"),
        (
            &["run", "--", "op", "read", "op://Sample/Demo/value"],
            "denied",
        ),
        (
            &["run", "--env-file=two.env", "--", "lookup"],
            "Home Assistant",
        ),
    ] {
        let out = run(args);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(reason),
            "{out:?}"
        );
        assert!(!bot.join("contact").exists());
    }
    let denied = || {
        let out = run(&lookup);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("unverified")
        );
        assert!(!bot.join("contact").exists());
    };
    for (id, name) in [("wrong", "Sample"), ("sample-id", "Other")] {
        put(
            bot.join("bot.json"),
            &format!(r#"{{"id":"{id}","name":"{name}","agent":"claude"}}"#),
            0o600,
        );
        denied();
    }
    registration("unknown", "default");
    denied();
    registration("claude", "default");
    put(config.join("host"), "other", 0o600);
    denied();
    put(config.join("host"), "test", 0o600);
    fs::write(&profile, [installed.as_slice(), b" "].concat()).unwrap();
    denied();
    fs::write(&profile, installed).unwrap();
    fs::write(&manifest, roster.replace("default", "new")).unwrap();
    denied();
    fs::write(manifest, roster.replace("test", "other")).unwrap();
    let out = sandbox.command(&slop).arg("install").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&run(&lookup).stderr).contains("unverified"));
    assert!(!bot.join("contact").exists());
}
