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
    history::tasks(home, 0, Instant::now() + Duration::from_secs(3)).unwrap()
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
    let tasks = tasks(&home);
    assert_eq!(tasks.len(), 2);
    let earlier = tasks.iter().find(|t| t.session == PAST).unwrap();
    let report = history(earlier, None, 0);
    assert_eq!(report["entered"]["finalize"], 1735689605);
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
    let list = tasks(&home);
    assert_eq!(list.len(), 1);
    let row = history(&list[0], None, 0);
    assert_eq!(row["entered"]["finalize"], 1735689604);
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
    assert!(tasks(&home).is_empty());
    fs::File::create(log)
        .unwrap()
        .set_len(70 * 1024 * 1024)
        .unwrap();
    assert!(tasks(&home).is_empty());
}
