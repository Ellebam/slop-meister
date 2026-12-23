use super::*;

pub(super) fn check(b: &Board, enabled: bool) {
    let merge = json!({"kind":"merge","target":{"forge":"github","repository":"example.invalid/a/b","branch":"test","pull_request":1,"head":"a".repeat(40),"base":"b".repeat(40)}});
    let question = |a: &Value| json!({"title":"Synthetic","actions":[a]});
    if !enabled {
        b.deny("post", json!({"question":question(&merge)}));
        return;
    }
    let review = json!({"kind":"review","target":{"task":"demo","stage":"end","used":2}});
    let n = b.post(question(&review));
    b.web(
        &format!("/api/answer/{n}"),
        &format!("action=1&token={}", b.token()),
        400,
    );
    b.call("withdraw", json!({"number":n}));
    let commit = |text: &str| json!({"kind":"commit","text":text,"target":{"directory":"/demo","branch":"test","head":"a".repeat(40),"tree":"b".repeat(40)}});
    let action = commit("Test");
    let stale = commit("Different");
    for (n, item, status) in [(n + 1, &merge, 400), (n + 2, &action, 200)] {
        assert_eq!(b.post(question(item)), n);
        b.web(
            &format!("/api/answer/{n}"),
            &format!("action=1&token={}", b.token()),
            status,
        );
    }
    b.deny("take", json!({"number":n + 2,"expect":[action]}));
    let answer = &b.call("take", json!({"number":n + 2,"expect":stale}))["answer"];
    assert!(answer["matched"].is_null());
    assert_eq!(
        answer["reason"],
        "the pressed action differs from the fresh read"
    );

    let shown = json!([action, commit("Second"), commit("Third")]);
    let n = b.post(json!({"title":"Batch","actions":shown,"approve_all":true}));
    b.web(
        &format!("/api/answer/{n}"),
        &format!("action=all&token={}", b.token()),
        200,
    );
    b.deny("take", json!({"number":n,"expect":[action]}));
    let answer = &b.call("take", json!({"number":n,"expect":[action,null,stale]}))["answer"];
    let indices = |key: &str| {
        answer[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["action"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(indices("matched"), [1]);
    assert_eq!(indices("refused"), [2, 3]);
    b.deny("take", json!({"number":n,"expect":shown}));
    let comment = |text: String| json!({"title":"Comment","actions":[{"kind":"pr-comment","target":{"forge":"gitlab","repository":"example.invalid/a/b","pull_request":1,"body_file":"/demo/body"},"text":text}]});
    let n = b.post(comment("See /docs".into()));
    assert_eq!(
        b.call("withdraw", json!({"number":n})),
        json!({"removed":n})
    );
    for separator in "\r\n\x0b\x0c\x1c\x1d\x1e\u{85}\u{2028}\u{2029}".chars() {
        b.deny(
            "post",
            json!({"question":comment(format!("Looks good{separator}  /merge"))}),
        );
    }
    let db =
        rusqlite::Connection::open(b.home.join("state/slopmeister/board/board.sqlite3")).unwrap();
    for source in ["local", "", "other"] {
        let n = b.post(json!({"title":"Pickup","actions":[action]}));
        let mut answer = json!({"type":"action","value":1,"note":"Test"});
        if !source.is_empty() {
            answer["source"] = source.into();
        }
        assert_eq!(
            db.execute(
                "UPDATE question SET answer=? WHERE number=?",
                rusqlite::params![answer.to_string(), i64::try_from(n).unwrap()]
            )
            .unwrap(),
            1
        );
        let mut request = json!({"number":n});
        if source != "local" {
            request["expect"] = action.clone();
        }
        let result = &b.call("take", request)["answer"];
        assert!(result["matched"].is_null());
        assert_eq!(
            result["reason"],
            if source == "local" {
                "an action answer approves only through pickup --once --expect"
            } else {
                "the answer has no verified phone, Mac or local source"
            }
        );
        b.deny("take", json!({"number":n,"expect":action}));
    }
}
