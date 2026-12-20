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

#[test]
fn launch_refusal_shows_only_on_a_matching_reply() {
    // The fake host answers with the caller's request id unless told to forge it.
    let reply = |id: &str, code: u8, extra: &str| {
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            r#"id=$(sed 's/.*"request_id":"\([0-9a-f]*\)".*/\1/'); [ -n "$1" ] && id=$1; printf '{"v":1,"request_id":"%s","ok":false,"exit_code":1,%s"error":"%s"}\n' "$id" "$3" "$4"; exit "$2""#,
            "sh",
            id,
            &code.to_string(),
            extra,
            // Printable quotes, backslashes and combining accents stay, control and bidi characters are escaped.
            r#"launch_refused: bad \"q\" \\ \u001b[2J e\u0301 \u202e"#,
        ]);
        cmd
    };
    for mutate in [true, false] {
        let refused = exchange(&mut reply("", 1, ""), Operation::Launch, json!({}), mutate);
        assert_eq!(
            refused.unwrap_err(),
            "remote launch refused: bad \"q\" \\ \\u{1b}[2J e\u{301} \\u{202e}"
        );
        let lost = if mutate {
            "uncertain_mutation"
        } else {
            "remote unreachable"
        };
        for mut forged in [
            reply(&"0".repeat(32), 1, ""),
            reply("", 0, ""),
            reply("", 1, r#""result":{},"#),
            reply("", 1, r#""result":null,"#),
        ] {
            let result = exchange(&mut forged, Operation::Launch, json!({}), mutate);
            assert_eq!(result.unwrap_err(), lost);
        }
    }
}
