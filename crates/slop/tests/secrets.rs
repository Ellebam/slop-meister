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
fn installed_alias_matches_python_with_recorded_provider_and_approval() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let status = Command::new("python3")
        .current_dir(root)
        .arg("-I")
        .arg("fixtures/secrets/op.py")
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
