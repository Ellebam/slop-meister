use super::*;
#[test]
fn lost_reply_after_write_is_one_uncertain_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = Command::new("sh");
    cmd.current_dir(dir.path())
        .args(["-c", "cat >>received; exit 255"]);
    let result = exchange(&mut cmd, Operation::Launch, json!({"name":"example"}), true);
    assert_eq!(result.unwrap_err(), "uncertain_mutation");
    let bytes = fs::read(dir.path().join("received")).unwrap();
    assert_eq!(bytes.iter().filter(|b| **b == b'\n').count(), 1);
    let frame = Request::read(bytes.as_slice()).unwrap();
    assert_eq!(frame.payload()["name"], "example");
}

#[test]
fn mismatched_reply_cannot_confirm_or_disclose_diagnostics() {
    for mutate in [true, false] {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", r#"cat >/dev/null; echo '{"v":1,"request_id":"bad","ok":true,"exit_code":0,"result":{}}'; echo private >&2"#]);
        let result = exchange(&mut cmd, Operation::Slots, json!({"op":"status"}), mutate);
        assert_eq!(
            result.unwrap_err(),
            if mutate {
                "uncertain_mutation"
            } else {
                "remote unreachable"
            }
        );
    }
}
