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
    }
}
