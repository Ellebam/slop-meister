use std::process::Command;

mod build_version {
    include!("../version.rs");

    pub fn resolve(pkg: &str, root: &std::path::Path, env_commit: Option<&str>) -> String {
        resolve_version(pkg, root, env_commit)
    }
}

#[test]
fn version_needs_no_install() {
    let output = Command::new(env!("CARGO_BIN_EXE_slop"))
        .env_clear()
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let expected_prefix = format!("slop {} (", env!("CARGO_PKG_VERSION"));
    assert!(
        text.starts_with(&expected_prefix) && text.ends_with(")\n"),
        "unexpected version output: {text:?}"
    );
    let inner = &text[expected_prefix.len()..text.len() - 2];
    let commit = inner.strip_suffix("-dirty").unwrap_or(inner);
    assert_eq!(commit.len(), 7, "expected 7-char short commit: {text:?}");
    assert!(
        commit
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "expected lowercase hex commit: {text:?}"
    );
    assert_eq!(text, format!("slop {}\n", env!("SLOP_VERSION")));
    assert!(output.stderr.is_empty());
}

#[test]
fn build_version_tracks_commit_dirty_override_and_isolation() {
    let sandbox = slop_testkit::api::Sandbox::new(std::path::Path::new("/usr/bin/false")).unwrap();
    let repo = sandbox.home().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let run_git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&repo)
            .args([
                "-c",
                "user.name=Tester",
                "-c",
                "user.email=test@example.test",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    run_git(&["init"]);
    std::fs::write(repo.join("file.txt"), "clean\n").unwrap();
    run_git(&["add", "file.txt"]);
    run_git(&["commit", "-m", "Initial"]);
    let sha = run_git(&["rev-parse", "HEAD"]);
    let short = &sha[..7];

    assert_eq!(
        build_version::resolve("1.0.0", &repo, None),
        format!("1.0.0 ({short})")
    );
    // Untracked files do not mark a source build dirty.
    std::fs::write(repo.join("notes.md"), "untracked\n").unwrap();
    assert_eq!(
        build_version::resolve("1.0.0", &repo, None),
        format!("1.0.0 ({short})")
    );
    // Editing a tracked file marks the build dirty.
    std::fs::write(repo.join("file.txt"), "edited\n").unwrap();
    assert_eq!(
        build_version::resolve("1.0.0", &repo, None),
        format!("1.0.0 ({short}-dirty)")
    );
    // Explicit SLOP_BUILD_COMMIT overrides git; invalid values yield unknown without falling back.
    assert_eq!(
        build_version::resolve(
            "1.0.0",
            &repo,
            Some("0123456789abcdef0123456789abcdef01234567")
        ),
        "1.0.0 (0123456)"
    );
    for invalid in ["", "123456", "ZZZZZZZ", "0123456;rm", &"a".repeat(41)] {
        assert_eq!(
            build_version::resolve("1.0.0", &repo, Some(invalid)),
            "1.0.0 (unknown)"
        );
    }
    // A nested non-git directory inside a parent git repo must not inherit the parent commit.
    let nested = repo.join("archive");
    std::fs::create_dir(&nested).unwrap();
    assert_eq!(
        build_version::resolve("1.0.0", &nested, None),
        "1.0.0 (unknown)"
    );
}

#[test]
fn meter_distinguishes_unavailable_invocations_from_runtime_errors() {
    for (command, code, error) in [
        ("startup", 78, "unavailable"),
        ("census", 1, "missing absolute home"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_slop"))
            .env_clear()
            .args(["meter", command, "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code));
        let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(reply["exit_code"], code);
        assert_eq!(reply["error"], error);
        assert_eq!(reply["ok"], false);
        assert!(out.stderr.is_empty());
    }
}

#[test]
fn remote_dispatch_is_closed() {
    use std::io::Write;
    use std::process::Stdio;
    for (op, code) in [("launch", 1), ("unknown", 1)] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_slop"))
            .env_clear()
            .arg("remote-stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let id = "00000000000000000000000000000001";
        let frame = serde_json::json!({"v":1,"request_id":id,"op":op,"payload":{}});
        writeln!(child.stdin.take().unwrap(), "{frame}").unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(code));
        let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(reply["request_id"], id);
        assert_eq!(reply["exit_code"], code);
        assert_eq!(reply["ok"], false);
    }
}

#[test]
fn remote_launch_needs_local_inventory_and_bounded_options() {
    use std::{io::Write, process::Stdio};
    for (op, payload, wanted) in [
        ("preflight", serde_json::json!({"host":"sample"}), 69),
        (
            "board",
            serde_json::json!({"run":"fixture","op":"list"}),
            78,
        ),
        (
            "board",
            serde_json::json!({"run":"fixture","op":"list","extra":true}),
            1,
        ),
        (
            "launch",
            serde_json::json!({"host":"sample","command":"invalid"}),
            1,
        ),
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_slop"))
            .env_clear()
            .env("SLOP_BOARD_CONFIG", "/dev/null/board.json")
            .arg("remote-stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let id = "00000000000000000000000000000002";
        writeln!(
            child.stdin.take().unwrap(),
            "{}",
            serde_json::json!({"v":1,"request_id":id,"op":op,"payload":payload})
        )
        .unwrap();
        let out = child.wait_with_output().unwrap();
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(wanted));
        assert_eq!(value["request_id"], id);
        assert_eq!(value["exit_code"], wanted);
        assert_eq!(value["ok"], false);
        if wanted == 78 {
            assert_eq!(value["error"], "unavailable");
        }
    }
}

#[test]
fn workstation_units_check() {
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};
    let binary = env!("CARGO_BIN_EXE_slop");
    let lab = slop_testkit::api::Sandbox::new(Path::new(binary)).unwrap();
    let home = lab.home().canonicalize().unwrap();
    let config = home.join(".config/slop");
    fs::create_dir_all(&config).unwrap();
    for (name, body) in [
        ("host", "agent-host\n"),
        ("hosts.json", include_str!("../../../examples/hosts.json")),
        ("config.toml", "[features]\nserve=false\ndrive_sync=true\n"),
    ] {
        let path = config.join(name);
        fs::write(&path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let mac = cfg!(target_os = "macos");
    let base = home.join(if mac {
        "Library/LaunchAgents"
    } else {
        ".config/systemd/user"
    });
    fs::create_dir_all(&base).unwrap();
    let conflict = if mac {
        "slop-cellar.plist"
    } else {
        "slopmeister-host-meter.timer"
    };
    let drift = if mac {
        "slop-meter.plist"
    } else {
        "slop-meter.service"
    };
    for name in [conflict, drift, "drive-sync-documents.timer"] {
        fs::write(base.join(name), "unchanged").unwrap();
    }
    let check = || {
        let out = lab
            .command(binary)
            .env("HOME", &home)
            .args(["node", "units", "--check", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        json["message"].as_str().unwrap().to_owned()
    };
    let report = check();
    for problem in [
        drift,
        conflict,
        "missing",
        "drift",
        "duplicate",
        "slop-weekly",
        "slop-glean",
    ] {
        assert!(report.contains(problem), "{problem}: {report}");
    }
    assert_eq!(report.contains("slop-drive-cellar"), !mac);
    assert!(!report.contains("slop-serve") && !report.contains("slop-collect"));
    assert!(!report.contains("documents"));
    assert_eq!(fs::read_dir(&base).unwrap().count(), 3);
    assert_eq!(fs::read_to_string(base.join(drift)).unwrap(), "unchanged");
    fs::write(config.join("config.toml"), "[features]\nserve=true\n").unwrap();
    let shared = check();
    assert!(
        shared.contains("slop-collect") && shared.contains("slop-serve-board"),
        "{shared}"
    );
    assert!(!shared.contains("slop-drive-cellar"));
    fs::write(
        config.join("hosts.json"),
        r#"{"agent_hosts":{"hosts":{"agent-host":{}}},"bots":{"hosts":{"other":{}}}}"#,
    )
    .unwrap();
    let report = check();
    assert!(
        report.contains("slop-meter")
            && !report.contains("slop-weekly")
            && !report.contains("slop-glean"),
        "{report}"
    );
}

#[test]
fn scheduled_job_without_settings_fails_and_a_pause_succeeds() {
    use std::{fs, path::Path};
    let lab = slop_testkit::api::Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = lab.home().canonicalize().unwrap();
    for job in ["weekly", "glean"] {
        let run = || {
            let out = lab
                .command(env!("CARGO_BIN_EXE_slop"))
                .env("HOME", &home)
                .args(["node", "schedule", job])
                .output()
                .unwrap();
            let text = [out.stdout, out.stderr].concat();
            (out.status.code(), String::from_utf8(text).unwrap())
        };
        let file = home.join(format!(".config/slopmeister/{job}.json"));
        let (code, text) = run();
        assert_eq!(code, Some(1), "{text}");
        assert!(text.contains(file.to_str().unwrap()), "{text}");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file.with_file_name(format!("{job}-paused")), "").unwrap();
        assert_eq!(run(), (Some(0), format!("{job} paused\n")));
    }
}

#[test]
fn doctor_checks_installed_workstation_jobs() {
    use std::{fs, path::Path};
    let binary = env!("CARGO_BIN_EXE_slop");
    let lab = slop_testkit::api::Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = lab.home().canonicalize().unwrap();
    let mac = cfg!(target_os = "macos");
    let base = home.join(if mac {
        "Library/LaunchAgents"
    } else {
        ".config/systemd/user"
    });
    fs::create_dir_all(&base).unwrap();
    for (name, body) in [
        (
            "systemctl",
            r#"case "$2:$3" in
is-active:*) echo active ;;
is-enabled:slop-glean.timer) exit 1 ;;
is-enabled:*) echo enabled ;;
is-failed:slop-weekly.service) echo failed ;;
*) exit 1 ;;
esac"#,
        ),
        ("loginctl", "echo yes"),
        (
            "launchctl",
            r#"case "$2" in
*/slop-weekly) printf 'runs = 4\nlast exit code = 1\n' ;;
*/slop-glean) exit 113 ;;
*) echo 'state = waiting' ;;
esac"#,
        ),
    ] {
        let file = home.join("bin").join(name);
        slop_testkit::api::write_program(&file, format!("#!/bin/sh\n{body}\n"), 0o700);
    }
    let mut jobs = vec!["slop-meter", "slop-weekly", "slop-glean"];
    if mac {
        jobs.push("local.vault-commit");
    } else {
        jobs.extend(["slop-cellar", "slop-drive-cellar"]);
    }
    for job in &jobs {
        for ext in if mac {
            &["plist"][..]
        } else {
            &["service", "timer"][..]
        } {
            fs::write(base.join(format!("{job}.{ext}")), "").unwrap();
        }
    }
    let out = lab
        .command(binary)
        .env("HOME", &home)
        .arg("doctor")
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.stderr);
    let report = String::from_utf8(out.stdout).unwrap();
    for job in jobs {
        let status = if matches!(job, "slop-weekly" | "slop-glean") {
            "problem"
        } else {
            "ok"
        };
        assert!(
            report.contains(&format!("{job}: {status}")),
            "{job}: {report}"
        );
    }
    assert!(mac || report.contains("linger: ok"));
    assert!(!report.contains("vault-delete-guard") && !report.contains("vault-repository"));
}

#[test]
fn the_first_help_and_a_wrong_command_name_the_commands_of_a_group() {
    let run = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_slop"));
        cmd.env_clear().args(args).output().unwrap()
    };
    let help = String::from_utf8(run(&["--help"]).stdout).unwrap();
    let line = |group: &str| {
        let mut lines = help.lines().map(str::trim_start);
        lines.find(|l| l.starts_with(&format!("{group} "))).unwrap()
    };
    assert!(
        line("slot").ends_with("Commands: up, down, status"),
        "{help}"
    );
    assert!(line("mail").contains("orca orchestration check"), "{help}");
    assert!(
        line("launch").ends_with("Start or recover a session"),
        "{help}"
    );

    let wrong = run(&["slot", "list"]);
    let error = String::from_utf8(wrong.stderr).unwrap();
    assert_eq!(wrong.status.code(), Some(2));
    assert!(error.contains("unrecognized subcommand 'list'"), "{error}");
    assert!(error.contains("Commands: up, down, status"), "{error}");
    let nested = run(&["--json", "workspace", "repository", "list"]);
    let error = String::from_utf8(nested.stderr).unwrap();
    assert!(error.contains("Commands: add, status"), "{error}");
    let option = run(&["slot", "status", "--foo"]);
    let error = String::from_utf8(option.stderr).unwrap();
    assert!(!error.contains("Commands:"), "{error}");
}
