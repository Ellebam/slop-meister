use super::*;
use slop_core::api::{hex, state};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

const CURRENT: &str = "0596001f-db98-4c8f-952e-e0ddc909aa44";
const PAST: &str = "0596001f-db98-4c8f-952e-e0ddc909aa45";

fn write_log(path: &Path, rows: &[Value]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = fs::File::create(path).unwrap();
    for (i, row) in rows.iter().enumerate() {
        let mut item = row.clone();
        let k = if item["type"] == "PLANNER_RESPONSE" || item["type"] == "USER_INPUT" {
            "created_at"
        } else {
            "timestamp"
        };
        item[k] = format!("2025-01-01T00:00:{i:02}Z").into();
        writeln!(file, "{item}").unwrap();
    }
}

fn tasks(home: &Path) -> Vec<Task> {
    let (tasks, complete) = read(home);
    assert!(complete);
    tasks
}

/// The report log that the removal of a workspace by its worker leaves behind.
fn removal(home: &Path, ws: &Path, second: u64) {
    let logs = home.join(".local/state/slop/retirement");
    fs::create_dir_all(&logs).unwrap();
    let path = logs.join(format!("{second}.log"));
    let line = format!("workspace removed, branches kept: {}\n", ws.display());
    fs::write(&path, format!("report\n{line}")).unwrap();
    let at = std::time::UNIX_EPOCH + Duration::from_secs(1735689600 + second);
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(at).unwrap();
}

fn read(home: &Path) -> (Vec<Task>, bool) {
    history::tasks(home, 0, Instant::now() + Duration::from_secs(3), u64::MAX).unwrap()
}

#[test]
fn active_identity_joins_recent_work_and_omits_private_text() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let workspace = home.join("sample-live");
    let config = workspace.join(".slopmeister-config");
    fs::create_dir_all(&config).unwrap();
    state::save(&config.join("state.json"),&json!({"workspace":workspace,"plot":"sample","mode":"spine","manager_run":"mac:bot:private"})).unwrap();
    let launch = home.join(".local/state/slop/launch");
    fs::create_dir_all(&launch).unwrap();
    let identity = launch.join(format!(
        "{}.json",
        hex::sha256(workspace.as_os_str().as_encoded_bytes())
    ));
    state::save(&identity,&json!({"version":1,"state":"confirmed","task":"sample-live","workspace":workspace,"session_id":CURRENT,"tool":"claude"})).unwrap();
    let logs = home.join(".claude/projects/demo");
    let start = |cwd: &Path| json!({"type":"user","cwd":cwd,"message":{"content":"Mode: spine\n\nprivate"}});
    let call = |cmd: &str| json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":cmd}}]}});
    let review = call("slop review run --mode diff");
    let past = home.join("sample-gone");
    assert!(!past.exists());
    write_log(
        &logs.join(format!("{PAST}.jsonl")),
        &[
            start(&past),
            review.clone(),
            call("echo 'gh pr merge 25'"),
            json!({"type":"assistant","message":{"content":[{"text":"**Result** ready **Your move**"}],"stop_reason":"end_turn"}}),
            json!({"type":"user","message":{"content":"please proceed"}}),
            call("slop workspace remove sample-gone"),
        ],
    );
    write_log(
        &logs.join(format!("{CURRENT}.jsonl")),
        &[
            start(&workspace),
            review.clone(),
            review,
            call("printf '%s' 'gh pr merge 22'"),
        ],
    );
    removal(&home, &past, 6);
    let tasks = tasks(&home);
    assert_eq!(tasks.len(), 2);
    let earlier = tasks.iter().find(|t| t.session == PAST).unwrap();
    let report = history(earlier, None, 0);
    assert_eq!(report["entered"]["finalize"], 1735689606);
    assert_eq!(report["stages"]["diff-review"]["model"], 2);
    assert!(report["name"].is_null());
    let terminal = json!({"agentIdentity":"claude","worktreePath":workspace,"connected":true});
    let terminals = [terminal.clone(), terminal];
    let mask = Regex::new("private").unwrap();
    let rows = live(&home, &terminals, &tasks, Some(&mask)).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].to_string().contains("private"));
    assert_eq!(rows[0]["extra_rounds"], 1);
    let mut sessions = [json!({"tool":"Claude Code","name":"sample-live","mode":"unknown"})];
    source::progress(&mut sessions, &rows);
    assert_eq!(sessions[0]["stage"], "diff-review");
    assert_eq!(sessions[0]["expectedFinishAt"], 1735689603);
    assert_eq!(sessions[0]["estimateSessions"], 1);
    assert_eq!(sessions[0]["stepUsualSeconds"], 2);
    let mut duplicate = rows[0].clone();
    duplicate["stage"] = "proof".into();
    let mut ambiguous = [json!({"tool":"Claude Code","name":"sample-live"})];
    source::progress(&mut ambiguous, &[rows[0].clone(), duplicate]);
    assert!(ambiguous[0]["stage"].is_null());
    let hidden = live(&home, &terminals, &tasks, None).unwrap();
    assert!(hidden[0]["name"].is_null());
    fs::remove_file(&identity).unwrap();
    symlink(config.join("state.json"), identity).unwrap();
    assert_eq!(
        live(&home, &terminals, &tasks, Some(&mask)).unwrap()[0]["state"],
        "unknown"
    );
    assert!(live(&home, &vec![Value::Null; 201], &tasks, None).is_err());
}

#[test]
fn agy_uses_the_bound_workspace_even_after_removal() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let root = home.join(".gemini/antigravity-cli");
    fs::create_dir_all(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let db = root.join("conversation_summaries.db");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT,parent_conversation_id TEXT,workspace_uris TEXT,last_modified_time TEXT)").unwrap();
    let uris = json!([format!("file://{}/sample-finished", home.display())]);
    conn.execute(
        "INSERT INTO conversation_summaries VALUES (?1,NULL,?2,'2025-01-01')",
        [PAST, &uris.to_string()],
    )
    .unwrap();
    drop(conn);
    fs::set_permissions(&db, fs::Permissions::from_mode(0o600)).unwrap();
    let file = root
        .join("brain")
        .join(PAST)
        .join(".system_generated/logs/transcript.jsonl");
    let call = |cmd: &str| json!({"type":"PLANNER_RESPONSE","tool_calls":[{"name":"run_command","args":{"CommandLine":cmd}}]});
    write_log(
        &file,
        &[
            json!({"type":"USER_INPUT","content":"Mode: spine\n\nprivate"}),
            call("slop review run --mode plan"),
            call("slop deliver --check"),
            call("echo 'gh pr merge 1'"),
            call("gh pr merge 1"),
        ],
    );
    removal(&home, &home.join("sample-finished"), 5);
    let list = tasks(&home);
    assert_eq!(list.len(), 1);
    let row = history(&list[0], None, 0);
    assert_eq!(row["entered"]["finalize"], 1735689605);
    assert_eq!(row["stages"]["ship"]["model"], 2);
    assert!(!row.to_string().contains("private"));
}

#[test]
fn malformed_or_unsafe_inputs_do_not_supply_labels_or_timings() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let path = home.join("patterns");
    for invalid in ["", "# comment", "(", &"x".repeat(65537)] {
        fs::write(&path, invalid).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(patterns(&path).is_none());
    }
    fs::write(&path, "demo").unwrap();
    let pattern = patterns(&path).unwrap();
    assert!(label(Some(&pattern), "DEMO-project").is_none());
    assert!(label(Some(&pattern), "../test").is_none());
    let logs = home.join(".codex/sessions");
    fs::create_dir_all(&logs).unwrap();
    symlink(&path, logs.join(format!("{CURRENT}.jsonl"))).unwrap();
    let log = logs.join(format!("{PAST}.jsonl"));
    fs::write(&log, "{invalid}\n").unwrap();
    let (list, complete) = read(&home);
    assert!(list.is_empty() && !complete);
    fs::File::create(&log)
        .unwrap()
        .set_len(70 * 1024 * 1024)
        .unwrap();
    let (list, complete) = read(&home);
    assert!(list.is_empty() && !complete);
    // A live session can be in the middle of its last line.
    let start = json!({"type":"user","timestamp":"2025-01-01T00:00:00Z","cwd":home.join("sample"),"message":{"content":"Mode: spine"}});
    fs::write(&log, format!("{start}\n{{\"type\":\"assist")).unwrap();
    assert_eq!(tasks(&home).len(), 1);
    let agy = home.join(".gemini/antigravity-cli");
    fs::create_dir_all(&agy).unwrap();
    fs::write(agy.join("conversation_summaries.db"), "broken").unwrap();
    assert!(!read(&home).1);
}

#[test]
fn one_removal_finishes_one_task_and_a_merge_alone_none() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let twice = home.join("sample-twice");
    let merged = home.join("sample-merged");
    let id = |n: u32| format!("0596001f-db98-4c8f-952e-{n:012}");
    // Each session lasts one second and starts ten seconds after the one before it.
    let session = |n: u32, tool: &str, ws: &Path, cmd: &str| {
        let at = |s: u32| format!("2025-01-01T00:{:02}:{:02}Z", n / 6, n % 6 * 10 + s);
        let rows = if tool == "codex" {
            vec![
                json!({"type":"session_meta","timestamp":at(0),"payload":{"cwd":ws}}),
                json!({"type":"event_msg","timestamp":at(0),"payload":{"type":"user_message","message":"Mode: spine"}}),
                json!({"type":"response_item","timestamp":at(1),"payload":{"type":"function_call","name":"exec_command","arguments":json!({"cmd":cmd}).to_string()}}),
            ]
        } else {
            vec![
                json!({"type":"user","timestamp":at(0),"cwd":ws,"message":{"content":if tool == "claude" { "Mode: spine" } else { "go on" }}}),
                json!({"type":"assistant","timestamp":at(1),"message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":cmd}}]}}),
            ]
        };
        let root = if tool == "codex" {
            ".codex/sessions"
        } else {
            ".claude/projects"
        };
        let path = home.join(root).join(format!("{}.jsonl", id(n)));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = rows
            .iter()
            .map(|row| format!("{row}\n"))
            .collect::<String>();
        fs::write(path, text).unwrap();
    };
    let removed = |ws: &Path, second: u64| removal(&home, ws, second);
    session(1, "claude", &twice, "slop deliver");
    removed(&twice, 15);
    // The same name is launched again, first with one tool and then with the other.
    session(2, "claude", &twice, "slop deliver && gh pr merge 1");
    session(3, "codex", &twice, "slop deliver");
    removed(&twice, 35);
    // A later session without the launch text belongs to the task, also after a merge
    // and when another workspace is removed between the two.
    session(4, "claude", &merged, "slop deliver && gh pr merge 1");
    removed(&home.join("sample-other"), 45);
    session(5, "resumed", &merged, "slop deliver");
    removed(&merged, 55);
    // A handover sends the launch text again, here after the merge. It stays the same task.
    let handed = home.join("sample-handed");
    session(6, "claude", &handed, "slop deliver && gh pr merge 1");
    session(7, "claude", &handed, "slop deliver");
    removed(&handed, 75);
    let tasks = tasks(&home);
    let first = 1735689600;
    let mut rows = tasks
        .iter()
        .map(|t| {
            let end = history(t, None, 0)["entered"]["finalize"].as_i64();
            (
                t.session.clone(),
                t.times.start - first,
                end.map(|at| at - first),
            )
        })
        .collect::<Vec<_>>();
    rows.sort();
    assert_eq!(
        rows,
        [
            (id(1), 10, Some(15)),
            (id(2), 20, None),
            (id(3), 30, Some(35)),
            (id(5), 40, Some(55)),
            (id(7), 60, Some(75))
        ]
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    let (list, complete) = history::tasks(&home, 0, deadline, 1).unwrap();
    assert!(list.is_empty() && !complete);
    let late = history::tasks(&home, 0, Instant::now(), u64::MAX);
    assert!(!matches!(late, Ok((_, true))));
}
