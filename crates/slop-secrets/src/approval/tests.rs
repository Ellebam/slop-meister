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
        poll(|| false, || WAIT, |_| panic!(), |_| panic!()),
        Err("timed out")
    );
    let elapsed = std::cell::Cell::new(Duration::ZERO);
    assert_eq!(
        poll(
            || false,
            || elapsed.get(),
            |_| {
                elapsed.set(WAIT);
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
    let short = ["a".to_owned()];
    input.args = &short;
    let room = 3500 - question(&input, "demo", "id").unwrap().len();
    let full = ["a".repeat(1 + room)];
    input.args = &full;
    assert_eq!(question(&input, "demo", "id").unwrap().len(), 3500);
    let over = ["a".repeat(2 + room)];
    input.args = &over;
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
            assert_eq!(timeout, EXCHANGE.min(WAIT - elapsed.get()));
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
    assert_eq!(elapsed.get(), WAIT);
    assert_eq!(verdict, Err("timed out"));
}

#[test]
fn a_press_counts_for_thirty_minutes_and_never_after_the_wait() {
    let press = |at: u64, verdict: bool| {
        let elapsed = std::cell::Cell::new(Duration::ZERO);
        let result = poll(
            || false,
            || elapsed.get(),
            |_| {
                Ok(if elapsed.get() < Duration::from_secs(at) {
                    Poll::Pending
                } else {
                    Poll::Decided(verdict)
                })
            },
            |interval| elapsed.set(elapsed.get() + interval),
        );
        (result, elapsed.get().as_secs())
    };
    assert_eq!(press(660, true), (Ok(()), 660));
    assert_eq!(press(660, false), (Err("denied"), 660));
    // Home Assistant closes at 1800 seconds. The last polls still read its final second.
    assert_eq!(press(1800, true), (Ok(()), 1800));
    assert_eq!(press(1810, true), (Err("timed out"), 1810));
}

#[test]
fn the_clock_runs_during_a_pause() {
    let start = clock();
    let time = Duration::from_millis(20);
    pause(time);
    assert!(clock() - start >= time);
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
    let start = std::time::Instant::now();
    route
        .exchange("request", b"", || start.elapsed() > EXCHANGE)
        .unwrap();
    recorder.join().unwrap();
}

fn launch_fixture(name: &str) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let home = dir.path().canonicalize().unwrap();
    let ws = home.join(name);
    fs::create_dir(&ws).unwrap();
    (dir, home, ws)
}

fn write_launch_record(
    home: &std::path::Path,
    subdir: &str,
    ws: &std::path::Path,
    record: &serde_json::Value,
) -> std::path::PathBuf {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = home.join(".local/state").join(subdir);
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let file = dir.join(format!(
        "{}.json",
        slop_core::api::hex::sha256(ws.as_os_str().as_encoded_bytes())
    ));
    fs::write(&file, record.to_string()).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    file
}

/// Writes the record after each probe, so only a retry can see it.
fn late_record(
    home: &std::path::Path,
    ws: &std::path::Path,
    record: &serde_json::Value,
) -> impl FnMut() -> origin::Probe {
    move || {
        let seen = origin::probe_at(home, Some(ws.as_os_str()), None, None, None);
        write_launch_record(home, "slop/launch", ws, record);
        seen
    }
}

/// Allows this many checks, then cancels, so an extra retry fails instead of hanging.
fn cancel_after(checks: usize) -> impl Fn() -> bool {
    let seen = std::cell::Cell::new(0);
    move || seen.replace(seen.get() + 1) >= checks
}

#[test]
fn origin_wait_accepts_delayed_confirmation_and_confirmed_has_no_delay() {
    let (_dir, home, ws) = launch_fixture("demo-worker");
    let record = json!({
        "version": 1,
        "state": "confirmed",
        "workspace": ws,
        "task": "demo-worker",
        "tool": "claude",
        "session_id": "00000000-0000-4000-8000-000000000001"
    });
    // Missing native and legacy directories wait, then succeed when confirmed record appears.
    let id = origin::wait_with(
        late_record(&home, &ws, &record),
        Duration::MAX,
        Duration::from_millis(20),
        cancel_after(2),
    )
    .unwrap();
    assert_eq!(id.workspace, ws);
    assert_eq!(id.task, "demo-worker");
    assert_eq!(id.tool, "claude");

    // An already-confirmed record returns without a retry.
    let second = origin::read_wait(
        &home,
        Some(ws.as_os_str()),
        None,
        Duration::from_secs(2),
        Duration::from_millis(20),
        cancel_after(1),
    )
    .unwrap();
    assert_eq!(second, id);
}

#[test]
fn origin_wait_native_record_wins_over_legacy_pending_during_wait() {
    let (_dir, home, ws) = launch_fixture("demo-legacy");
    let pending = json!({
        "version": 1,
        "state": "pending",
        "workspace": ws,
        "task": "demo-legacy",
        "tool": "claude",
        "session_id": "00000000-0000-4000-8000-000000000001"
    });
    write_launch_record(&home, "slopmeister/launch", &ws, &pending);
    let confirmed = json!({
        "version": 1,
        "state": "confirmed",
        "workspace": ws,
        "task": "demo-legacy",
        "tool": "claude",
        "session_id": "00000000-0000-4000-8000-000000000002"
    });
    let id = origin::wait_with(
        late_record(&home, &ws, &confirmed),
        Duration::MAX,
        Duration::from_millis(20),
        cancel_after(2),
    )
    .unwrap();
    assert_eq!(id.task, "demo-legacy");
}

#[test]
fn origin_refusals_name_failed_check_and_respect_bounds_and_cancel() {
    let (_dir, home, ws) = launch_fixture("demo-check");

    // 1. Missing record waits bounded time and reports "no record".
    let wait = Duration::from_millis(120);
    let start = std::time::Instant::now();
    let err = origin::read_wait(
        &home,
        Some(ws.as_os_str()),
        None,
        wait,
        Duration::from_millis(20),
        // The limit allows about 7 checks.
        cancel_after(100),
    )
    .unwrap_err();
    assert!(err.contains("no record"), "{err}");
    assert!(start.elapsed() >= wait);

    // 2. Pending record never confirmed waits bounded time and reports "record not confirmed".
    let pending = json!({
        "version": 1,
        "state": "pending",
        "workspace": ws,
        "task": "demo-check",
        "tool": "codex",
        "session_id": "00000000-0000-4000-8000-000000000001"
    });
    write_launch_record(&home, "slop/launch", &ws, &pending);
    let err = origin::read_wait(
        &home,
        Some(ws.as_os_str()),
        None,
        Duration::from_millis(80),
        Duration::from_millis(20),
        || false,
    )
    .unwrap_err();
    assert!(err.contains("record not confirmed"), "{err}");

    // 3. Cancellation during the wait stops it before the next probe finds a confirmed record.
    let codex_ok = json!({
        "version": 1,
        "state": "confirmed",
        "workspace": ws,
        "task": "demo-check",
        "tool": "codex",
        "session_id": "00000000-0000-4000-8000-000000000001"
    });
    let err = origin::wait_with(
        late_record(&home, &ws, &codex_ok),
        Duration::MAX,
        Duration::from_millis(20),
        cancel_after(1),
    )
    .unwrap_err();
    assert_eq!(err, "cancelled");

    // 4. Record for another workspace fails immediately without waiting.
    let other = home.join("other-worker");
    std::fs::create_dir(&other).unwrap();
    let foreign = json!({
        "version": 1,
        "state": "confirmed",
        "workspace": other,
        "task": "other-worker",
        "tool": "claude",
        "session_id": "00000000-0000-4000-8000-000000000001"
    });
    write_launch_record(&home, "slop/launch", &ws, &foreign);
    let err = origin::read_wait(
        &home,
        Some(ws.as_os_str()),
        None,
        Duration::from_secs(5),
        Duration::from_millis(20),
        cancel_after(1),
    )
    .unwrap_err();
    assert!(err.contains("record for another workspace"), "{err}");

    // 5. CODEX_THREAD_ID mismatch fails immediately with invalid/another-session message.
    write_launch_record(&home, "slop/launch", &ws, &codex_ok);
    let err = origin::read_wait(
        &home,
        Some(ws.as_os_str()),
        Some(std::ffi::OsStr::new("00000000-0000-4000-8000-000000000099")),
        Duration::from_secs(5),
        Duration::from_millis(20),
        cancel_after(1),
    )
    .unwrap_err();
    assert!(
        err.contains("record invalid or for another session"),
        "{err}"
    );

    // 6. Unknown launch state is rejected immediately (never treated as pending).
    let unknown_state = json!({
        "version": 1,
        "state": "revoked",
        "workspace": ws,
        "task": "demo-check",
        "tool": "claude",
        "session_id": "00000000-0000-4000-8000-000000000001"
    });
    write_launch_record(&home, "slop/launch", &ws, &unknown_state);
    let err = origin::read_wait(
        &home,
        Some(ws.as_os_str()),
        None,
        Duration::from_secs(5),
        Duration::from_millis(20),
        cancel_after(1),
    )
    .unwrap_err();
    assert!(
        err.contains("record invalid or for another session"),
        "{err}"
    );

    // 7. Mismatched client tool or Claude session ID is rejected immediately.
    write_launch_record(&home, "slop/launch", &ws, &codex_ok);
    for expect in [
        (Some("claude"), None),
        (Some("codex"), Some("00000000-0000-4000-8000-000000000099")),
    ] {
        let err = origin::read_wait_for(
            &home,
            Some(ws.as_os_str()),
            None,
            expect,
            (Duration::from_secs(5), Duration::from_millis(20)),
            cancel_after(1),
        )
        .unwrap_err();
        assert!(
            err.contains("record invalid or for another session"),
            "{err}"
        );
    }

    // 8. Confirmation arriving after the wait deadline is not accepted.
    write_launch_record(&home, "slop/launch", &ws, &pending);
    let err = origin::wait_with(
        late_record(&home, &ws, &codex_ok),
        Duration::from_millis(40),
        Duration::from_millis(60),
        || false,
    )
    .unwrap_err();
    assert!(err.contains("record not confirmed"), "{err}");

    // 9. A probe that starts before the deadline and returns Ready after it is rejected.
    let wait = Duration::from_millis(500);
    let mut first = true;
    let err = origin::wait_with(
        || {
            if std::mem::take(&mut first) {
                origin::Probe::Wait(origin::NOT_CONFIRMED)
            } else {
                std::thread::sleep(wait);
                origin::Probe::Ready(
                    serde_json::from_value(json!({
                        "version": 1,
                        "state": "confirmed",
                        "workspace": ws,
                        "task": "demo-check",
                        "tool": "codex",
                        "session_id": "00000000-0000-4000-8000-000000000001"
                    }))
                    .unwrap(),
                )
            }
        },
        wait,
        Duration::ZERO,
        || false,
    )
    .unwrap_err();
    assert!(err.contains("record not confirmed"), "{err}");
}

#[test]
fn origin_accepts_confirmed_directory_session_and_symlinked_env() {
    use std::os::unix::fs::symlink;
    let (_dir, home, _) = launch_fixture("unused");
    let sessions = home.join(".slopmeister/sessions");
    let ws = sessions.join("dir-demo");
    std::fs::create_dir_all(&ws).unwrap();
    let record = json!({
        "version": 1,
        "state": "confirmed",
        "workspace": ws,
        "task": "dir-demo",
        "tool": "claude",
        "session_id": "00000000-0000-4000-8000-000000000001"
    });
    write_launch_record(&home, "slop/launch", &ws, &record);
    assert_eq!(
        origin::probe_at(&home, Some(ws.as_os_str()), None, None, None),
        origin::Probe::Ready(serde_json::from_value(record.clone()).unwrap())
    );
    let link = home.join("dir-link");
    symlink(&ws, &link).unwrap();
    assert_eq!(
        origin::probe_at(&home, Some(link.as_os_str()), None, None, None),
        origin::Probe::Ready(serde_json::from_value(record).unwrap())
    );
}
