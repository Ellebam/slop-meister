use super::*;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread;

fn row() -> Value {
    json!({"title":"Ready?", "options":["Yes","No"],"context":"","recommendation":"","state":"open","number":19})
}

fn drive(action: &str, lost: Option<Value>, code: i32, ops: &[&str]) -> Value {
    exchange(&World::new(), action, lost, None, code, ops)
}

fn exchange(
    w: &World,
    action: &str,
    lost: Option<Value>,
    answer: Option<Value>,
    code: i32,
    ops: &[&str],
) -> Value {
    let dir = w.home.join("state/slopmeister/board");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.join("agent.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let peer = thread::spawn(move || {
        let mut calls = Vec::new();
        for stream in listener.incoming() {
            let mut socket = stream.unwrap();
            let mut line = String::new();
            BufReader::new(&socket).read_line(&mut line).unwrap();
            if line == "stop\n" {
                break;
            }
            let req: Value = serde_json::from_str(&line).unwrap();
            calls.push(req.clone());
            let response = match req["op"].as_str().unwrap() {
                "post" if lost.is_some() && calls.len() == 1 => continue,
                "post" => json!({"number":19,"url":"http://127.0.0.1:8447"}),
                "list" => json!({"questions":lost.clone().unwrap_or_else(||json!([row()]))}),
                "read" | "take" if answer.is_some() => answer.clone().unwrap(),
                "read" | "take" => {
                    let mut r = row();
                    r["state"] = "answered".into();
                    r["answer"] = json!({"choice":1,"option":"Yes","note":"Hold delivery"});
                    r
                }
                "remove" | "withdraw" => json!({"removed":19}),
                _ => panic!("{req}"),
            };
            writeln!(socket, "{response}").unwrap();
        }
        calls
    });
    let question = w.home.join("question");
    fs::write(&question, r#"{"title":"Ready?","options":["Yes","No"]}"#).unwrap();
    let bot = action == "bot-ask-board";
    let mut cmd = if bot {
        let mut cmd = w.slop(&[
            "mail",
            action,
            "--host",
            "local",
            "--to",
            "term_demo",
            "--run",
            "bot:Demo",
            "--board",
            "local",
            "--question-json",
        ]);
        cmd.env("ORCA_TERMINAL_HANDLE", "term_bot")
            .arg(question)
            .args([
                "--worker-subject",
                "uncertain",
                "--note-key",
                "demo",
                "--note-file",
            ])
            .arg(w.home.join("notes"));
        cmd
    } else {
        let mut cmd = w.slop(&["board"]);
        cmd.args(action.split_whitespace())
            .args([
                "--run",
                "run_abcdef",
                "--environment",
                "test",
                "--board",
                "local",
            ])
            .stdin(fs::File::open(question).unwrap());
        cmd
    };
    let receipt = result(&mut cmd, code);
    writeln!(UnixStream::connect(&path).unwrap(), "stop").unwrap();
    let calls = peer.join().unwrap();
    assert_eq!(
        calls
            .iter()
            .map(|r| r["op"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ops
    );
    if bot {
        assert!(
            fs::read_to_string(w.home.join("notes"))
                .unwrap()
                .contains("19")
        );
        let sent = fs::read_to_string(w.home.join("calls")).unwrap();
        assert!(
            sent.contains("uncertain") && sent.contains("term_demo"),
            "{sent}"
        );
    } else {
        assert!(
            calls
                .iter()
                .all(|r| r["environment"] == "test" && r["run"] == "run_abcdef")
        );
    }
    if ops.len() == 3 {
        assert_eq!(calls[0], calls[2]);
    }
    receipt
}

fn refused(w: &World, expect: Value, reply: Value) -> Value {
    let path = w.home.join("expect");
    fs::write(&path, expect.to_string()).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    exchange(
        w,
        "pickup --number 19 --once --expect expect",
        None,
        Some(reply),
        1,
        &["take"],
    )
}

fn action(answer: Value) -> Value {
    json!({"number":19,"title":"Merge?","state":"answered","actions":[],"answer":answer})
}

#[test]
fn unmatched_button_reports_the_board_reason() {
    let reason = "the pressed action differs from the fresh read";
    let reply = action(json!({"type":"action","note":"","matched":null,"reason":reason}));
    let want = json!({"kind":"merge","target":{},"text":""});
    assert_eq!(
        refused(&World::new(), want, reply),
        json!({"number":19,"approved":null,"note":"","reason":reason})
    );
}

#[test]
fn changed_body_reports_the_local_refusal() {
    let w = World::new();
    let path = w.home.join("body");
    fs::write(&path, "edited").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let want = json!({"kind":"pr-comment","target":{"body_file":path},"text":"original"});
    let reply = action(json!({"type":"action","note":"","matched":want}));
    assert_eq!(
        refused(&w, want, reply),
        json!({"number":19,"approved":null,"note":"","reason":"the body file differs from the approved text"})
    );
}

#[test]
fn batch_note_reports_why_nothing_was_approved() {
    let reason = "no action button was pressed";
    let mut reply =
        action(json!({"type":"action","note":"wait","matched":[],"refused":[],"reason":reason}));
    reply["approve_all"] = true.into();
    assert_eq!(
        refused(&World::new(), json!([null, null]), reply),
        json!({"number":19,"approved":[],"refused":[],"note":"wait","reason":reason})
    );
}

#[test]
fn pickup_reports_operator_removal() {
    let reply = json!({"error":"question 19 was removed from the board by the operator"});
    let want = json!({"kind":"merge","target":{},"text":""});
    assert_eq!(
        refused(&World::new(), want, reply)["error"],
        "the operator removed this question from the board"
    );
}

#[test]
fn plain_pickup_hides_the_button_source_and_unrelated_errors() {
    let read = |reply| {
        exchange(
            &World::new(),
            "pickup --number 19",
            None,
            Some(reply),
            1,
            &["read"],
        )
    };
    let reply =
        action(json!({"type":"action","note":"wait","matched":null,"value":2,"source":"phone"}));
    let result = read(reply);
    assert_eq!(result["note"], "wait");
    assert_eq!(result.get("approved"), Some(&Value::Null));
    for key in ["value", "source", "answer", "action"] {
        assert!(result.get(key).is_none());
    }
    let other = json!({"error":"question 20 was removed from the board by the operator"});
    assert_eq!(read(other)["error"], "board refused request");
}

#[test]
fn post_pickup_and_withdraw() {
    assert_eq!(drive("post", None, 0, &["post"])["number"], 19);
    assert_eq!(
        drive("list", None, 0, &["list"])["questions"][0]["title"],
        "Ready?"
    );
    for (action, ops) in [
        ("pickup --number 19", &["read", "remove"][..]),
        ("pickup --number 19 --once", &["take"][..]),
    ] {
        let reply = drive(action, None, 0, ops);
        assert_eq!(reply["answer"]["option"], "Yes");
        assert_eq!(reply["answer"]["note"], "Hold delivery");
        assert!(reply.get("approved").is_none());
    }
    assert_eq!(
        drive("withdraw --number 19", None, 0, &["withdraw"])["removed"],
        19
    );
    let r = drive("bot-ask-board", None, 1, &["post"]);
    assert_eq!(r["sent"], "unknown");
    assert_eq!(r["number"], 19);
    assert_eq!(r["note_updated"], true);
}

#[test]
fn lost_post_retries_only_one_matching_question() {
    assert_eq!(
        drive("post", Some(json!([row()])), 0, &["post", "list", "post"]),
        json!({"number":19,"url":"http://127.0.0.1:8447","board":"local"})
    );
    let mut other = row();
    other["title"] = "Other".into();
    let mut duplicate = row();
    duplicate["number"] = 20.into();
    for list in [json!([]), json!([row(), duplicate]), json!([other])] {
        assert_eq!(
            drive("post", Some(list), 1, &["post", "list"])["error"],
            "uncertain_mutation"
        );
    }
}
