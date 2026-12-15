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
fn unavailable_commands_do_not_claim_success() {
    for argv in [
        vec!["kickoff", "check", "-", "--json"],
        vec!["launch", "--json", "demo", "worker"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_slop"))
            .env_clear()
            .args(argv)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(78));
        let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(reply["exit_code"], 78);
        assert_eq!(reply["ok"], false);
        assert!(out.stderr.is_empty());
    }
}

#[test]
fn remote_dispatch_is_closed() {
    use std::io::Write;
    use std::process::Stdio;
    for (op, code) in [("launch", 78), ("unknown", 1)] {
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
