use serde_json::json;
use slop_core::api::{
    boardwire::{AgentReply, AgentRequest},
    envelope::{Error, Operation, Reply, Request},
};
use std::io::Cursor;

const ID: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn refusals_keep_the_valid_request_id() {
    for (op, version, error) in [
        ("other", 1, Error::UnknownOperation),
        ("launch", 2, Error::InvalidRequest),
        ("node", 1, Error::InvalidRequest),
    ] {
        let wire = format!(
            "{}\n",
            json!({"request_id":ID,"op":op,"v":version,"payload":{}})
        );
        let reply = Request::read(Cursor::new(wire)).unwrap_err();
        assert_eq!(reply.request_id(), Some(ID));
        assert_eq!(reply.error(), Some(error));
    }
}

#[test]
fn size_checks_apply_to_payload_frame_and_reply() {
    let n = 1024 * 1024;
    let wire = |data: &str| {
        format!(r#"{{"request_id":"{ID}","op":"launch","v":1,"payload":{{"data":"{data}"}}}}"#)
            + "\n"
    };
    let ok = Request::read(Cursor::new(wire(&"x".repeat(n - 11)))).unwrap();
    assert_eq!(ok.op(), Operation::Launch);
    for input in [wire(&"x".repeat(n - 10)), wire(&"\\u0061".repeat(n / 2))] {
        assert_eq!(
            Request::read(Cursor::new(input)).unwrap_err().error(),
            Some(Error::PayloadTooLarge)
        );
    }
    assert!(
        Reply::success(&ok, json!({"message":"x".repeat(n)}))
            .line()
            .is_err()
    );
    let reply: serde_json::Value =
        serde_json::from_slice(&Reply::success(&ok, json!({})).line().unwrap()).unwrap();
    assert_eq!(
        reply,
        json!({"v":1,"request_id":ID,"ok":true,"exit_code":0,"result":{}})
    );
}

#[test]
fn board_actions_are_distinct_from_agent_requests() {
    let owner = json!({"run":"synthetic","environment":"test","op":"read","number":1});
    let read: AgentRequest = serde_json::from_value(owner.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), owner);
    for op in ["answer", "delivered", "pending"] {
        let mut bad = owner.clone();
        bad["op"] = json!(op);
        assert!(serde_json::from_value::<AgentRequest>(bad).is_err());
    }
}

#[test]
fn local_posts_default_to_an_empty_environment_and_optional_text() {
    let post = json!({"run":"synthetic","op":"post","question":{"title":"Example"}});
    let request: AgentRequest = serde_json::from_value(post).unwrap();
    let value = serde_json::to_value(request).unwrap();
    assert_eq!(value["environment"], "");
    assert_eq!(value["question"]["context"], "");
    assert_eq!(value["question"]["recommendation"], "");
}

#[test]
fn only_a_read_or_take_reply_contains_an_answer() {
    let question = json!({
        "number":42, "state":"open", "options":["One","Two"],
        "title":"Example", "context":"Test", "recommendation":"One"
    });
    let mut read = question.clone();
    read["answer"] = json!(null);
    let list = json!({"questions":[question]});
    for data in [read, list, json!({"error":"missing question"})] {
        let reply: AgentReply = serde_json::from_value(data.clone()).unwrap();
        assert_eq!(serde_json::to_value(reply).unwrap(), data);
    }
}

#[test]
fn node_accepts_only_status_and_drain_with_decoded_identifiers() {
    for subcommand in ["status", "drain", "takeover"] {
        let wire = format!(
            r#"{{"request_id":"\u0030{}","op":"n\u006fde","v":1,"payload":{{"op":"{subcommand}"}}}}"#,
            &ID[1..]
        ) + "\n";
        let result = Request::read(Cursor::new(wire));
        if subcommand == "takeover" {
            let reply = result.unwrap_err();
            assert_eq!(reply.request_id(), Some(ID));
            assert_eq!(reply.error(), Some(Error::InvalidRequest));
        } else {
            let request = result.unwrap();
            assert_eq!(request.id(), ID);
            assert_eq!(request.op(), Operation::Node);
            assert_eq!(request.payload()["op"], subcommand);
        }
    }
}
