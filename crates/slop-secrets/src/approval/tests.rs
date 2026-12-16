use super::*;
#[test]
fn recorded_decisions_require_acceptance_and_live_id() {
    let id = "request";
    for (json, expected) in [
        (r#"{"decisions":{"request":"approved"}}"#, Ok(Some(true))),
        (
            r#"{"attributes":{"decisions":{"request":"denied"}}}"#,
            Ok(Some(false)),
        ),
        (r#"{"decisions":{"old":"approved"}}"#, Ok(None)),
        (r#"{"decisions":{"request":true}}"#, Err(INVALID)),
        ("{}", Err(INVALID)),
    ] {
        assert_eq!(decision(&serde_json::from_str(json).unwrap(), id), expected);
    }
}
#[test]
fn cancellation_timeout_and_repeated_server_errors_stop_polling() {
    let mut count = 0;
    let verdict = poll(
        || false,
        || Duration::ZERO,
        |_| {
            count += 1;
            Ok(Poll::Server)
        },
        |_| {},
    );
    assert_eq!(verdict, Err("Home Assistant server error"));
    assert_eq!(count, 3);
    assert_eq!(
        poll(|| true, || Duration::ZERO, |_| panic!(), |_| panic!()),
        Err("cancelled")
    );
    assert_eq!(
        poll(|| false, || WINDOW, |_| panic!(), |_| panic!()),
        Err("timed out")
    );
    let elapsed = std::cell::Cell::new(Duration::ZERO);
    assert_eq!(
        poll(
            || false,
            || elapsed.get(),
            |_| {
                elapsed.set(WINDOW);
                Ok(Poll::Decided(true))
            },
            |_| panic!()
        ),
        Err("timed out")
    );
}

#[test]
fn message_is_bounded_and_never_treats_an_argument_as_a_label() {
    let args = ["demo".to_owned(), "one\nHost: forged".to_owned()];
    let mut input = Request {
        reason: "Check one action",
        args: &args,
        references: &[("NAME".into(), "op://First/Item/value".into())],
        files: &["input file".into()],
        literals: &["LIMIT".into()],
    };
    let body: Value = serde_json::from_slice(&question(&input, "demo", "id").unwrap()).unwrap();
    let message = body["message"].as_str().unwrap();
    assert!(message.contains("Command arguments (JSON)"));
    assert!(!message.contains("\nHost: forged"));
    assert!(message.contains("Env files: 'input file'"));
    let reason = "a".repeat(161);
    input.reason = &reason;
    assert!(question(&input, "demo", "id").is_err());
    input.reason = "Check one action";
    let args = ["a".repeat(3800)];
    input.args = &args;
    assert!(question(&input, "demo", "id").is_err());
    for url in [
        "http://example.invalid",
        "http://127.0.0.1@example.invalid",
        "file:///tmp/no",
    ] {
        assert!(!safe(url));
    }
}

#[test]
fn pending_approval_resets_the_error_streak_but_not_the_deadline() {
    let elapsed = std::cell::Cell::new(Duration::ZERO);
    let mut turn = 0;
    let verdict = poll(
        || false,
        || elapsed.get(),
        |timeout| {
            assert_eq!(timeout, EXCHANGE.min(WINDOW - elapsed.get()));
            turn += 1;
            Ok(if turn % 3 == 0 {
                Poll::Pending
            } else {
                Poll::Server
            })
        },
        |interval| {
            assert_eq!(interval, INTERVAL);
            elapsed.set(elapsed.get() + interval);
        },
    );
    assert_eq!(elapsed.get(), WINDOW);
    assert_eq!(verdict, Err("timed out"));
}

#[test]
fn dropped_answer_preserves_the_accepted_question() {
    use std::io::{BufRead, BufReader, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    let route = Route {
        ask_url: format!("{url}/ask"),
        answer_url: format!("{url}/answer"),
        token: "inert".into(),
    };
    let recorder = std::thread::spawn(move || {
        for (request, body) in [
            ("POST /ask", r#"{"accepted":true}"#),
            ("GET /answer", ""),
            ("GET /answer", r#"{"decisions":{"request":"approved"}}"#),
        ] {
            let (mut client, _) = server.accept().unwrap();
            let mut reader = BufReader::new(&client);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with(request));
            while reader.read_line(&mut line).unwrap() > 0 && !line.ends_with("\r\n\r\n") {}
            if !body.is_empty() {
                write!(
                    client,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        }
    });
    let start = Instant::now();
    route
        .exchange("request", b"", || start.elapsed() > EXCHANGE)
        .unwrap();
    recorder.join().unwrap();
}
