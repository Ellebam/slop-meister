use crate::api::read;
use std::fs;

const CLAUDE: &str = concat!(
    r#"{"type":"assistant","message":{"id":"m1","model":"sample","usage":{"input_tokens":11,"output_tokens":5,"cache_read_input_tokens":3,"cache_creation_input_tokens":2}}}"#,
    "\n"
);

#[test]
fn claude_record() {
    let (_dir, path) = file(CLAUDE);
    let batch = read(&path, &[], CLAUDE.len()).unwrap();
    let u = batch.usage;
    let counts = [u.input, u.output, u.cache_read, u.cache_write];
    assert_eq!(counts, [Some(11), Some(5), Some(3), Some(2)]);
    assert!(!batch.truncated);
    println!("Claude {counts:?}");
}

fn file(data: impl AsRef<[u8]>) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("session.jsonl");
    fs::write(&path, data).unwrap();
    (dir, path)
}

#[test]
fn claude_stream_retry_append_and_rotation() {
    let update = CLAUDE.replace(":5,", ":8,");
    let other = CLAUDE.replace("m1", "m2");
    let (_dir, path) = file(format!("{CLAUDE}{update}{other}"));
    let first = read(&path, &[], CLAUDE.len() + 2).unwrap();
    assert!(first.truncated);
    assert_eq!(first.usage.output, Some(5));
    assert_eq!(
        read(&path, &[], CLAUDE.len() + 2).unwrap().cursor,
        first.cursor
    );
    let next = read(&path, &first.cursor, 4096).unwrap();
    assert_eq!((next.usage.input, next.usage.output), (Some(22), Some(13)));
    assert_eq!(read(&path, &next.cursor, 0).unwrap().cursor, next.cursor);
    fs::write(&path, CLAUDE).unwrap();
    assert_eq!(
        read(&path, &next.cursor, 4096).unwrap().usage.input,
        Some(11)
    );
    assert!(read(&path, b"invalid", 4096).is_err());
}

#[test]
fn claude_missing_zero_and_filters() {
    let (_dir, path) = file(format!(
        "{}{}{}{}",
        CLAUDE.replace("sample", "<synthetic>"),
        CLAUDE.replace("\"type\"", "\"isSidechain\":true,\"type\""),
        CLAUDE
            .replace("\"id\":\"m1\",", "")
            .replace("\"type\"", "\"apiBlockIndex\":1,\"type\""),
        "{\"type\":\"assistant\",\"message\":{\"usage\":{\"input_tokens\":0}}}\n"
    ));
    let u = read(&path, &[], 4096).unwrap().usage;
    assert_eq!((u.input, u.output), (Some(0), None));
}

const CODEX: &str = concat!(
    r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":30,"output_tokens":9,"cached_input_tokens":4},"last_token_usage":{"input_tokens":30,"output_tokens":9,"total_tokens":39}}}}"#,
    "\n"
);
const AGY: &str = concat!(
    r#"{"type":"PLANNER_RESPONSE","step_index":0,"input_tokens":1000,"cache_read_tokens":2000,"output_tokens":100}"#,
    "\n"
);

#[test]
fn codex_and_orca_long_header_and_mirrored_totals() {
    let header = format!(
        "{{\"type\":\"session_meta\",\"payload\":{{\"cwd\":\"/work/demo\",\"instructions\":\"{}\"}}}}\n",
        "x".repeat(65000)
    );
    let (dir, _) = file("");
    for root in [".codex/sessions", ".orca/runtime/.codex/sessions"] {
        let root = dir
            .path()
            .canonicalize()
            .unwrap()
            .join(root)
            .join("2026/12/16");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("rollout-example.jsonl");
        fs::write(&path, format!("{header}{CODEX}{CODEX}")).unwrap();
        let batch = read(&path, &[], usize::MAX).unwrap();
        assert_eq!(
            super::codex_workspace(&path, header.len()).unwrap(),
            std::path::Path::new("/work/demo")
        );
        assert!(super::codex_workspace(&path, header.len() - 1).is_err());
        let u = batch.usage;
        assert_eq!(
            (u.input, u.output, u.cache_read),
            (Some(26), Some(9), Some(4))
        );
        assert!(!batch.truncated);
        assert!(batch.cursor.len() < 1024);
    }
}

#[test]
fn agy_steps_survive_resume() {
    let (_dir, path) = file(AGY.repeat(2));
    let first = read(&path, &[], AGY.len()).unwrap();
    let next = read(&path, &first.cursor, AGY.len()).unwrap();
    let u = next.usage;
    assert_eq!(
        (u.input, u.output, u.cache_read),
        (Some(1000), Some(100), Some(2000))
    );
    assert!(!next.truncated);
}

#[test]
fn record_limit_and_one_over() {
    let max = 1024 * 1024;
    for extra in [0, 1] {
        let data = format!(
            "{}{}{}",
            " ".repeat(max + extra + 1 - CLAUDE.len()),
            CLAUDE,
            CLAUDE.replace("m1", "m2")
        );
        let (_dir, path) = file(data);
        let batch = read(&path, &[], usize::MAX).unwrap();
        assert_eq!(batch.usage.input, Some(if extra == 0 { 22 } else { 11 }));
        assert_eq!(batch.truncated, extra == 1);
    }
}

#[test]
fn pass_limit_and_one_over() {
    let max = 8 * 1024 * 1024;
    let line = format!("{}{}", " ".repeat(max / 8 - CLAUDE.len()), CLAUDE);
    for extra in ["", "\n"] {
        let (_dir, path) = file(line.repeat(8) + extra);
        let batch = read(&path, &[], usize::MAX).unwrap();
        assert_eq!(batch.truncated, !extra.is_empty());
        assert_eq!(batch.usage.input, Some(11));
        assert!(!read(&path, &batch.cursor, 1).unwrap().truncated);
    }
}

#[test]
fn no_links_parent_traversal_or_fifo() {
    let (_dir, path) = file(CLAUDE);
    let root = path.parent().unwrap();
    std::os::unix::fs::symlink(&path, root.join("link")).unwrap();
    std::os::unix::fs::symlink(root, root.join("dir")).unwrap();
    fifo(&root.join("pipe"));
    for bad in [
        "link",
        "dir/session.jsonl",
        "pipe",
        "dir/../session.jsonl",
        ".",
    ] {
        assert!(read(&root.join(bad), &[], 1000).is_err());
    }
}

#[test]
fn tail_limit_and_one_over() {
    let line = format!("{}{}", " ".repeat(512 * 1024 - CODEX.len()), CODEX);
    let (_dir, path) = file(&line);
    assert_eq!(
        super::codex_tail(&path, usize::MAX).unwrap().input,
        Some(26)
    );
    assert!(super::codex_tail(&path, line.len() - 1).is_err());
    fs::write(&path, format!(" {line}")).unwrap();
    assert!(super::codex_tail(&path, usize::MAX).is_err());
    fs::write(&path, format!("{line}{CODEX}{{")).unwrap();
    assert_eq!(
        super::codex_tail(&path, usize::MAX).unwrap().output,
        Some(9)
    );
}

#[test]
fn partial_prompt_and_context() {
    use std::io::Write;
    let first = CLAUDE.replace("sample", "private-canary");
    let (_dir, path) = file(first.trim_end());
    let partial = read(&path, &[], 4096).unwrap();
    assert!(partial.truncated);
    assert_eq!(partial.usage.input, None);
    let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
    writeln!(f).unwrap();
    let compact = r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"preTokens":100,"postTokens":8}}"#;
    writeln!(f, "{compact}").unwrap();
    let r = super::report(&path, &partial.cursor, 4096).unwrap();
    assert_eq!(
        (r.requests, r.compactions, r.startup, r.peak, r.current),
        (1, 1, Some(16), Some(100), Some(8))
    );
    assert!(!String::from_utf8_lossy(&r.batch.cursor).contains("private-canary"));
}

#[test]
fn oversized_sparse_line_cannot_become_a_record_on_resume() {
    use std::io::{Seek, SeekFrom, Write};
    let (_dir, path) = file("");
    let mut f = fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.seek(SeekFrom::Start(7 * (1024 * 1024 + 1))).unwrap();
    f.write_all(format!("{CLAUDE}{}", CLAUDE.replace("m1", "m2")).as_bytes())
        .unwrap();
    let partial = read(&path, &[], 7 * (1024 * 1024 + 1)).unwrap();
    assert!(partial.truncated);
    let next = super::report(&path, &partial.cursor, usize::MAX).unwrap();
    assert_eq!(next.requests, 1);
    assert!(next.batch.truncated);
    assert_eq!(next.batch.usage.input, Some(11));
}

mod sqlite;

#[test]
fn subagent_sidechain_and_untrusted_counts() {
    let (dir, _) = file("");
    let folder = dir.path().canonicalize().unwrap().join("subagents");
    let run = folder.join("workflows/wf_1");
    fs::create_dir_all(&run).unwrap();
    let path = folder.join("agent-example.jsonl");
    let row = CLAUDE.replace("\"type\"", "\"isSidechain\":true,\"type\"");
    let deeper = run.join("agent-example.jsonl");
    fs::write(&deeper, &row).unwrap();
    assert_eq!(read(&deeper, &[], 4096).unwrap().usage.input, Some(11));
    fs::write(&path, format!("bad\n{row}{row}")).unwrap();
    let batch = read(&path, &[], 4096).unwrap();
    assert!(batch.truncated);
    assert_eq!(batch.usage.input, Some(11));
    fs::write(
        &path,
        format!(
            "{}{}",
            CLAUDE,
            CLAUDE
                .replace("m1", "m2")
                .replace(":11,", ":18446744073709551615,")
        ),
    )
    .unwrap();
    assert!(read(&path, &[], 4096).is_err());
    fs::write(&path, CODEX.replace(":4}", ":40}")).unwrap();
    assert!(read(&path, &[], 4096).is_err());
}

// rustix does not expose mkfifoat on macOS.
fn fifo(path: &std::path::Path) {
    assert!(
        std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn agy_only_completed_compactions_count_toward_restart() {
    let completed = r##"{"type":"CHECKPOINT","source":"SYSTEM","status":"DONE","content":"# Resuming from a compaction\nsummary"}"##;
    let ignored = concat!(
        r##"{"type":"CHECKPOINT","source":"SYSTEM","status":"RUNNING","content":"# Resuming from a compaction"}"##,
        "\n",
        r#"{"type":"CHECKPOINT","source":"SYSTEM","status":"DONE","content":"unrelated checkpoint"}"#,
        "\n"
    );
    for (events, count) in [(format!("{completed}\n"), 1), (ignored.to_owned(), 0)] {
        let (_dir, path) = file(&events);
        let r = super::report(&path, &[], 4096).unwrap();
        assert!(!r.batch.truncated);
        assert_eq!(r.compactions, count);
    }
}

#[test]
fn measured_startup_and_streamed_event_keep_no_prompt() {
    let kickoff = r#"{"type":"user","message":{"content":[{"type":"text","text":"hidden π"}]}}"#;
    let attachment = r#"{"type":"attachment","attachment":{"type":"tools","names":["mcp__demo__list"],"content":"hidden"}}"#;
    let first = CLAUDE.replace(
        "\"assistant\",",
        "\"assistant\",\"timestamp\":\"2026-01-01T00:00:00Z\",",
    );
    let (_dir, path) = file(format!(
        "{kickoff}\n{attachment}\n{first}{}",
        CLAUDE.replace(":5,", ":9,")
    ));
    let (report, details) = super::measure(&path).unwrap();
    assert_eq!(details.kickoff, Some(9));
    assert_eq!(details.attachments[0].bytes, 6);
    assert_eq!(details.events.len(), 1);
    assert_eq!(
        details.events[0].timestamp.as_deref(),
        Some("2026-01-01T00:00:00Z")
    );
    assert_eq!(details.events[0].output, Some(9));
    assert!(!String::from_utf8_lossy(&report.batch.cursor).contains("hidden"));
}

#[test]
fn measure_counts_large_rows_up_to_its_own_limit() {
    let user = r#"{"type":"user","message":{"content":""}}"#;
    let compact = r#"{"type":"system","subtype":"compact_boundary","content":""}"#;
    let pad = |row: &str, len: usize| {
        let text = format!("\"content\":\"{}", "x".repeat(len - row.len()));
        row.replace("\"content\":\"", &text) + "\n"
    };
    let max = 16 * 1024 * 1024;
    for extra in [0, 1] {
        let (_dir, path) = file(format!(
            "{}{CLAUDE}{}",
            pad(user, 2 * 1024 * 1024),
            pad(compact, max + extra)
        ));
        let (report, _) = super::measure(&path).unwrap();
        assert_eq!(report.batch.truncated, extra == 1);
        assert_eq!((report.requests, report.compactions), (1, 1 - extra as u64));
        assert!(read(&path, &[], usize::MAX).unwrap().truncated);
    }
}

#[test]
fn open_background_items_name_their_kind_until_they_end() {
    let start = |result: &str| format!("{{\"type\":\"user\",\"toolUseResult\":{result}}}\n");
    let notice = |id: &str, status: &str| {
        format!(
            "{{\"type\":\"queue-operation\",\"operation\":\"enqueue\",\"content\":\"<task-notification>\\n<task-id>{id}</task-id>\\n{status}</task-notification>\"}}\n"
        )
    };
    let done = "<status>completed</status>\\n";
    let command = start(r#"{"backgroundTaskId":"c1","stdout":""}"#);
    let watch = start(r#"{"taskId":"w1","timeoutMs":1000,"persistent":false}"#);
    let agent = start(r#"{"isAsync":true,"agentId":"a1","status":"async_launched"}"#);
    let once = start(r#"{"id":"t1","recurring":false,"durable":false,"nextFireAt":2000}"#);
    let again = start(r#"{"id":"t2","recurring":true,"durable":false,"nextFireAt":2000}"#);
    let kinds = |rows: &[&str], now: u64| {
        let (_dir, path) = file(rows.concat());
        super::measure(&path).unwrap().1.background(now)
    };
    let all = [&*command, &*watch, &*agent, &*once];
    assert_eq!(
        kinds(&all, 1),
        ["command", "helper agent", "timer", "watch"]
    );
    assert_eq!(kinds(&[&once], 2000), [""; 0], "a passed timer is not open");
    assert_eq!(kinds(&[&again], 9000), ["timer"]);
    assert_eq!(kinds(&[&once, &start(r#"{"id":"t1"}"#)], 1), [""; 0]);
    let stop = start(r#"{"task_id":"c1","task_type":"local_bash","command":"x","message":"x"}"#);
    assert_eq!(kinds(&[&command, &stop], 1), [""; 0]);
    for (row, id) in [(&command, "c1"), (&watch, "w1"), (&agent, "a1")] {
        assert_eq!(kinds(&[row, &notice(id, done)], 1), [""; 0]);
        assert_eq!(kinds(&[row, &notice("other", done)], 1).len(), 1);
    }
    // A watch reports events without a status while it still runs.
    assert_eq!(kinds(&[&watch, &notice("w1", "")], 1), ["watch"]);
}

#[test]
fn a_context_summary_starts_no_work_time() {
    let user = |at: &str, text: &str| serde_json::json!({"type":"user","cwd":"/tmp/demo","timestamp":at,"message":{"content":text}});
    let answer = |at: &str, stop: &str| serde_json::json!({"type":"assistant","timestamp":at,"message":{"stop_reason":stop,"content":[]}});
    let mut idle = user("2026-01-01T10:00:20Z", "Summary of the work so far.");
    idle["isCompactSummary"] = true.into();
    let mut busy = idle.clone();
    busy["timestamp"] = "2026-01-01T11:00:10Z".into();
    let rows = [
        user("2026-01-01T10:00:00Z", "Mode: spine"),
        answer("2026-01-01T10:00:10Z", "end_turn"),
        idle,
        user("2026-01-01T11:00:00Z", "go on"),
        answer("2026-01-01T11:00:05Z", "tool_use"),
        busy,
        answer("2026-01-01T11:00:30Z", "end_turn"),
    ];
    let (_dir, path) = file(rows.map(|row| format!("{row}\n")).concat());
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let times = super::timing::read(&path, None, end, false)
        .unwrap()
        .unwrap();
    assert_eq!(times.working["frame"], 10);
    assert_eq!(times.working["answer"], 30);
}
