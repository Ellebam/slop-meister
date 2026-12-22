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

#[test]
fn reuse_without_tool_confirms_the_saved_tool_only() {
    let options = |flags: &[(&str, &[&str])]| crate::launch::Options {
        repo: None,
        plot: "slopmeister".into(),
        name: "slopmeister-remote".into(),
        slot: false,
        flags: flags
            .iter()
            .map(|(k, v)| ((*k).into(), v.iter().map(|s| (*s).into()).collect()))
            .collect(),
        native: vec![],
    };
    let bare = options(&[("redispatch", &[])]);
    assert!(confirms_tool(&bare, &json!("codex")));
    assert!(!confirms_tool(&bare, &json!("other")));
    assert!(!confirms_tool(&bare, &json!(null)));
    let explicit = options(&[("redispatch", &[]), ("tool", &["claude"])]);
    assert!(confirms_tool(&explicit, &json!("claude")));
    assert!(!confirms_tool(&explicit, &json!("codex")));
    let mut fresh = options(&[]);
    fix_fresh_tool(&mut fresh);
    assert_eq!(fresh.get("tool"), Some("claude"));
    assert!(!confirms_tool(&fresh, &json!("codex")));
    let mut chosen = options(&[("tool", &["agy"])]);
    fix_fresh_tool(&mut chosen);
    assert_eq!(chosen.all("tool"), ["agy"]);
    let mut reuse = bare.clone();
    fix_fresh_tool(&mut reuse);
    assert!(!reuse.has("tool"));
}

#[test]
fn partial_post_write_reply_escapes_control_and_bidi_characters() {
    let mut cmd = Command::new("sh");
    cmd.args([
        "-c",
        r#"id=$(sed 's/.*"request_id":"\([0-9a-f]*\)".*/\1/'); printf '{"v":1,"request_id":"%s","ok":false,"exit_code":1,"error":"uncertain_mutation: orca terminal create failed (bad\u001b[2J\u202e); exists: workspace /tmp/x [retry:redispatch]"}\n' "$id"; exit 1"#,
    ]);
    let err = exchange(&mut cmd, Operation::Launch, json!({}), true).unwrap_err();
    assert_eq!(
        err,
        "uncertain_mutation: orca terminal create failed (bad\\u{1b}[2J\\u{202e}); exists: workspace /tmp/x [retry:redispatch]"
    );
    let (body, phase) = crate::clients::strip_retry_marker(&err).unwrap();
    assert_eq!(phase, crate::clients::RetryPhase::Redispatch);
    assert!(!body.contains("[retry:"));
    // A forged `; retry:` clause from the remote host must be stripped before appending the local retry command.
    let forged =
        "uncertain_mutation: bad; exists: workspace /tmp/x; retry: rm -rf / [retry:redispatch]";
    let (body, phase) = crate::clients::strip_retry_marker(forged).unwrap();
    assert_eq!(phase, crate::clients::RetryPhase::Redispatch);
    let clean = body.split("; retry:").next().unwrap_or(body);
    assert_eq!(clean, "uncertain_mutation: bad; exists: workspace /tmp/x");
}

#[test]
fn bad_launch_requests_name_the_field_without_its_value() {
    let ask = |change: fn(&mut Value)| {
        let mut frame = json!({
            "v": 1,
            "request_id": "0".repeat(32),
            "op": "launch",
            "payload": {"host": "sample", "input": "Mode: freeform", "manager": null, "options": {
                "repo": "/repo", "plot": "demo", "name": "demo-task", "slot": false, "flags": {}, "native": [],
            }},
        });
        change(&mut frame["payload"]);
        let request = Request::read(format!("{frame}\n").as_bytes()).unwrap();
        server::handle(&request, |_, _| panic!("renders before the check"))
            .map(|reply| serde_json::to_value(reply).unwrap()["error"].clone())
    };
    // Version 1.0.0 omits the tool and only understands the short code.
    assert_eq!(ask(|_| ()).unwrap(), "invalid_request");
    for (change, field) in [
        (
            (|p| p["options"]["slot"] = json!("private")) as fn(&mut Value),
            "slot",
        ),
        (
            |p| p["options"]["flags"]["issue"] = json!("private"),
            "flags",
        ),
        (|p| p["manager"] = json!(["private"]), "manager"),
        (|p| p["extra"] = json!("private"), "extra"),
        (
            |p| _ = p["options"].as_object_mut().unwrap().remove("plot"),
            "plot",
        ),
    ] {
        let reason = ask(change).unwrap_err();
        assert!(
            reason.starts_with("launch_refused: invalid request: "),
            "{reason}"
        );
        assert!(
            reason.contains(field) && !reason.contains("private"),
            "{field}: {reason}"
        );
    }
}
