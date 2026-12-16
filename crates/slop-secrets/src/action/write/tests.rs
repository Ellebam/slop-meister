use super::*;
fn args() -> Vec<String> {
    [
        "--update-page",
        "1,2,3",
        "--body",
        "demo",
        "--if-version",
        "1,1,1",
    ]
    .map(String::from)
    .to_vec()
}
#[test]
fn stale_last_target_stops_every_write() {
    let result = apply("confluence-write", &args(), |method, path, _| {
        assert_eq!(method, "GET");
        let id = path.split('?').next().unwrap().rsplit('/').next().unwrap();
        Ok(json!({"id":id,"version":{"number":if id=="3"{2}else{1}},"title":"demo"}))
    });
    assert_eq!(result, Err("CONTENT_CHANGED"));
}
#[test]
fn second_failure_and_lost_response_are_not_retried() {
    for fail in [1, 2, 4] {
        let mut writes = 0;
        let mut reads = 0;
        let result = apply("confluence-write", &args(), |method, path, _| {
            let id = path.split('?').next().unwrap().rsplit('/').next().unwrap();
            if method == "GET" {
                reads += 1;
                return Ok(json!({"id":id,"version":{"number":1},"title":"demo"}));
            }
            assert_eq!(reads, 3);
            writes += 1;
            if writes == fail {
                return Err("NETWORK_OR_TLS_FAILED");
            }
            Ok(json!({"id":id,"version":{"number":2}}))
        })
        .unwrap();
        assert_eq!(writes, fail.min(3));
        let code = i32::from(fail <= 3);
        assert!(checked("confluence-write", &args(), Some(code), result.clone()).is_ok());
        assert!(checked("confluence-write", &args(), Some(1 - code), result.clone()).is_err());
        assert_eq!(result["written"].as_array().unwrap().len(), fail - 1);
        assert_eq!(
            result["result"],
            if fail == 4 {
                "CONFLUENCE_WRITE_PASS"
            } else {
                "WRITE_INCOMPLETE"
            }
        );
        if fail > 1 {
            assert_eq!(result["written"][0]["version"], 2);
            assert_eq!(
                result["written"][0]["payload_sha256"]
                    .as_str()
                    .unwrap()
                    .len(),
                64
            );
        }
    }
}

#[test]
fn invalid_or_cancelled_requests_cannot_start() {
    for (i, bad) in [(0, "--delete"), (1, "1,1,3"), (1, "1,2,3,4"), (5, "1,1")] {
        let mut a = args();
        a[i] = bad.into();
        assert!(apply("confluence-write", &a, |_, _, _| panic!()).is_err());
    }
    let mut a = args();
    a[3] = "x".repeat(LIMIT);
    assert!(apply("confluence-write", &a, |_, _, _| panic!()).is_err());
    let mut calls = 0;
    assert_eq!(
        apply("confluence-write", &args(), |method, _, _| {
            assert_eq!(method, "GET");
            calls += 1;
            Err("CANCELLED")
        }),
        Err("CANCELLED")
    );
    assert_eq!(calls, 1);
}

#[test]
fn jira_transition_keeps_uncertain_version() {
    let a = [
        "--transition",
        "DEMO-7",
        "--to",
        "Done",
        "--if-updated",
        "2026-01-01T00:00:00.000+0000",
    ]
    .map(String::from);
    let mut methods = Vec::new();
    let result = apply("jira-write", &a, |method, path, body| {
        methods.push(method.to_owned());
        match methods.len() {
            1 => Ok(json!({"key":"DEMO-7","fields":{"updated":a[5]}})),
            2 => Ok(json!({"transitions":[{"id":"7","name":"Done"}]})),
            3 => {
                assert_eq!(path, "rest/api/2/issue/DEMO-7/transitions");
                assert_eq!(body.unwrap()["transition"]["id"], "7");
                Ok(Value::Null)
            }
            _ => Err("NETWORK_OR_TLS_FAILED"),
        }
    })
    .unwrap();
    assert_eq!(methods, ["GET", "GET", "POST", "GET"]);
    assert_eq!(result["written"][0]["version_unconfirmed"], true);
}

#[test]
fn jira_create_preserves_key_when_version_read_fails() {
    let a = ["--create", "DEMO", "--fields", r#"{"summary":"demo"}"#].map(String::from);
    let mut calls = vec![];
    let result = apply("jira-write", &a, |method, path, _| {
        calls.push(method.to_owned());
        match (method, path) {
            ("POST", "rest/api/2/issue") => Ok(json!({"key":"DEMO-9"})),
            ("GET", "rest/api/2/issue/DEMO-9?fields=updated") => Err("NETWORK_OR_TLS_FAILED"),
            _ => panic!(),
        }
    })
    .unwrap();
    let receipt = checked("jira-write", &a, Some(0), result).unwrap();
    assert_eq!(calls, ["POST", "GET"]);
    assert_eq!(receipt["written"][0]["created"], "DEMO-9");
    assert_eq!(receipt["written"][0]["version_unconfirmed"], true);
}
