use super::{AGY, CODEX, fs, read};
use crate::reader::{agy_tree, codex_thread};

const OPEN: &str =
    r#"{"role":"assistant","tokens":{"input":11,"output":5,"cache":{"read":3,"write":2}}}"#;

#[test]
fn opencode_live_writer_and_equal_timestamps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("opencode.db");
    let writer = private_db(&path);
    writer.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE message(id TEXT PRIMARY KEY, time_created INTEGER, data TEXT);").unwrap();
    writer
        .execute("INSERT INTO message VALUES ('a',10,?1)", [OPEN])
        .unwrap();
    let first = read(&path, &[], OPEN.len()).unwrap();
    assert_eq!(first.usage.output, Some(5));
    assert!(!first.truncated);
    writer
        .execute("INSERT INTO message VALUES ('b',10,?1)", [OPEN])
        .unwrap();
    let short = read(&path, &first.cursor, OPEN.len() - 1).unwrap();
    assert!(short.truncated);
    assert_eq!(short.cursor, first.cursor);
    let next = read(&path, &short.cursor, OPEN.len()).unwrap();
    assert_eq!(next.usage.input, Some(22));
    assert_eq!(next.usage.cache_write, Some(4));
    assert!(!next.truncated);
    assert_eq!(
        read(&path, &next.cursor, OPEN.len()).unwrap().cursor,
        next.cursor
    );
}

#[test]
fn sqlite_refuses_sidecar_links_and_fifos() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("opencode.db");
    let writer = private_db(&path);
    writer
        .execute_batch("CREATE TABLE message(time_created INTEGER, data TEXT);")
        .unwrap();
    drop(writer);
    assert!(read(&path, &[], 4096).is_ok());
    std::os::unix::fs::symlink(&path, root.join("opencode.db-shm")).unwrap();
    assert!(read(&path, &[], 4096).is_err());
    fs::remove_file(root.join("opencode.db-shm")).unwrap();
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        root.join("opencode.db-wal"),
        rustix::fs::Mode::RUSR,
    )
    .unwrap();
    assert!(read(&path, &[], 4096).is_err());
}

fn private_db(path: &std::path::Path) -> rusqlite::Connection {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path.parent().unwrap(), fs::Permissions::from_mode(0o700)).unwrap();
    let db = rusqlite::Connection::open(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    db
}

#[test]
fn codex_requires_index_and_confined_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let db = root.join("state_5.sqlite");
    let writer = private_db(&db);
    writer
        .execute_batch("CREATE TABLE threads(id TEXT, rollout_path TEXT);")
        .unwrap();
    fs::create_dir(root.join("sessions")).unwrap();
    let log = root.join("sessions/rollout-example.jsonl");
    fs::write(&log, CODEX).unwrap();
    writer
        .execute(
            "INSERT INTO threads VALUES ('one',?1)",
            [log.to_str().unwrap()],
        )
        .unwrap();
    assert!(codex_thread(&db, "one", &[], 4096).is_err());
    writer
        .execute_batch("CREATE UNIQUE INDEX thread_id ON threads(id);")
        .unwrap();
    let batch = codex_thread(&db, "one", &[], 4096).unwrap();
    assert_eq!(batch.usage.input, Some(26));
    assert!(codex_thread(&db, "' OR 1=1", &[], 4096).is_err());
    fs::write(root.join("outside.jsonl"), CODEX).unwrap();
    writer
        .execute(
            "UPDATE threads SET rollout_path=?1",
            [root.join("sessions/../outside.jsonl").to_str().unwrap()],
        )
        .unwrap();
    assert!(codex_thread(&db, "one", &[], 4096).is_err());
}

#[test]
fn agy_tree_depth_budget_and_resume() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let db = root.join("conversation_summaries.db");
    let writer = private_db(&db);
    writer.execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY, parent_conversation_id TEXT);").unwrap();
    let id = |i: usize| format!("00000000-0000-4000-8000-{i:012}");
    let mut parent = String::new();
    for i in 0..6 {
        let current = id(i);
        writer
            .execute(
                "INSERT INTO conversation_summaries VALUES (?1,?2)",
                [&current, &parent],
            )
            .unwrap();
        let logs = root
            .join("brain")
            .join(&current)
            .join(".system_generated/logs");
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join("transcript.jsonl"), AGY).unwrap();
        parent = current;
    }
    let partial = agy_tree(&db, &id(0), &[], 36 * 11 + AGY.len()).unwrap();
    assert_eq!(partial.usage.output, Some(100));
    assert!(partial.truncated);
    let next = agy_tree(&db, &id(0), &partial.cursor, 4096).unwrap();
    assert_eq!(next.usage.output, Some(500));
    assert!(!next.truncated);
    assert!(agy_tree(&db, "../", &[], 4096).is_err());
}

#[test]
fn opencode_record_limit_and_one_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("opencode.db");
    let db = private_db(&path);
    db.execute_batch("CREATE TABLE message(time_created INTEGER, data TEXT)")
        .unwrap();
    let exactly = " ".repeat(1024 * 1024 - OPEN.len()) + OPEN;
    db.execute(
        "INSERT INTO message VALUES (1,?1),(2,?2),(3,?3)",
        (&exactly, format!(" {exactly}"), OPEN),
    )
    .unwrap();
    let batch = read(&path, &[], usize::MAX).unwrap();
    assert!(batch.truncated);
    assert_eq!(batch.usage.input, Some(22));
}

#[test]
fn wal_sidecars_stay_private_and_locked_database_returns() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("opencode.db");
    let writer = private_db(&path);
    writer
        .execute_batch("CREATE TABLE message(time_created INTEGER, data TEXT); BEGIN EXCLUSIVE;")
        .unwrap();
    assert!(read(&path, &[], 4096).is_err());
    writer
        .execute_batch("COMMIT; PRAGMA journal_mode=WAL;")
        .unwrap();
    drop(writer);
    assert!(read(&path, &[], 4096).is_ok());
    for name in ["opencode.db-shm", "opencode.db-wal"] {
        let sibling = root.join(name);
        if sibling.exists() {
            assert_eq!(sibling.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
    }
}
