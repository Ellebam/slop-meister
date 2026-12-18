use std::process::Command;

#[test]
fn version_needs_no_install() {
    let output = Command::new(env!("CARGO_BIN_EXE_slop"))
        .env_clear()
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"slop 1.0.0\n");
    assert!(output.stderr.is_empty());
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
fn doctor_checks_installed_workstation_jobs() {
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};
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
        fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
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
