use super::{AGY, CODEX, fs, read};
use crate::reader::{agy_tree, codex_thread};
use std::io::ErrorKind;

const MESSAGES: &str = "CREATE TABLE message(
    id TEXT PRIMARY KEY, session_id TEXT NOT NULL DEFAULT 'a',
    time_created INTEGER, time_updated INTEGER NOT NULL DEFAULT 0, data TEXT);
    CREATE INDEX by_session ON message(session_id);";

const OPEN: &str =
    r#"{"role":"assistant","tokens":{"input":11,"output":5,"cache":{"read":3,"write":2}}}"#;

#[test]
fn opencode_live_writer_and_equal_timestamps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("opencode.db");
    let writer = private_db(&path);
    writer.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
    writer.execute_batch(MESSAGES).unwrap();
    writer
        .execute(
            "INSERT INTO message(id,time_created,data) VALUES ('a',10,?1)",
            [OPEN],
        )
        .unwrap();
    let first = read(&path, &[], OPEN.len()).unwrap();
    assert_eq!(first.usage.output, Some(5));
    assert!(!first.truncated);
    writer
        .execute(
            "INSERT INTO message(id,time_created,data) VALUES ('b',10,?1)",
            [OPEN],
        )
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
    writer.execute_batch(MESSAGES).unwrap();
    drop(writer);
    assert!(read(&path, &[], 4096).is_ok());
    std::os::unix::fs::symlink(&path, root.join("opencode.db-shm")).unwrap();
    assert!(read(&path, &[], 4096).is_err());
    fs::remove_file(root.join("opencode.db-shm")).unwrap();
    super::fifo(&root.join("opencode.db-wal"));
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
    writer
        .execute(
            "INSERT INTO conversation_summaries VALUES (?1,?2)",
            [id(6), id(0)],
        )
        .unwrap();
    let gap = agy_tree(&db, &id(0), &next.cursor, 4096).unwrap();
    assert!(gap.truncated);
    assert_eq!(gap.usage.output, Some(500));
}

#[test]
fn opencode_record_limit_and_one_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("opencode.db");
    let db = private_db(&path);
    db.execute_batch(MESSAGES).unwrap();
    let exactly = " ".repeat(1024 * 1024 - OPEN.len()) + OPEN;
    db.execute(
        "INSERT INTO message(time_created,data) VALUES (1,?1),(2,?2),(3,?3)",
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
    writer.execute_batch(MESSAGES).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE;").unwrap();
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

#[test]
fn opencode_in_place_update_replaces_old_usage() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("opencode.db");
    let db = private_db(&path);
    db.execute_batch(MESSAGES).unwrap();
    db.execute(
        "INSERT INTO message(id,time_created,data) VALUES ('m1',1,?1)",
        [OPEN],
    )
    .unwrap();
    let first = read(&path, &[], 4096).unwrap();
    db.execute(
        "UPDATE message SET data=?1,time_updated=9 WHERE id='m1'",
        [OPEN.replace(":11", ":500").replace(":5,", ":50,")],
    )
    .unwrap();
    let resumed = read(&path, &first.cursor, 4096).unwrap();
    assert_eq!(
        (resumed.usage.input, resumed.usage.output),
        (Some(500), Some(50))
    );
    assert_eq!(resumed.cursor, read(&path, &[], 4096).unwrap().cursor);
}

#[test]
fn opencode_session_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("opencode.db");
    let db = private_db(&path);
    db.execute_batch(MESSAGES).unwrap();
    db.execute(
        "INSERT INTO message(session_id,time_created,data) VALUES ('a',1,?1),('b',2,?1)",
        [OPEN],
    )
    .unwrap();
    assert!(read(&path, &[], 4096).is_err());
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<200000)
      INSERT INTO message(session_id,time_created,data) SELECT 'other', i, '{}' FROM n;",
    )
    .unwrap();
    let result = crate::reader::opencode_session(&path, "a", &[], 4096).unwrap();
    assert_eq!(result.usage.input, Some(11));
    assert!(!result.truncated);
    db.execute_batch("DROP INDEX by_session").unwrap();
    assert!(crate::reader::opencode_session(&path, "a", &[], 4096).is_err());
}

#[test]
fn agy_binding_keeps_full_workspace_path() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let db = dir
        .path()
        .canonicalize()
        .unwrap()
        .join("conversation_summaries.db");
    let writer = private_db(&db);
    writer.execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY, parent_conversation_id TEXT,workspace_uris TEXT,last_modified_time TEXT)").unwrap();
    let id = "00000000-0000-4000-8000-000000000001";
    writer
        .execute(
            "INSERT INTO conversation_summaries VALUES (?1,'',?2,'2026-01-01')",
            [id, r#"["file:///one/a%20b","file:///two/a%20b"]"#],
        )
        .unwrap();
    let entries = crate::reader::agy_bindings(&db).unwrap();
    assert_eq!(entries[0].id, id);
    assert_eq!(entries[0].workspaces, ["/one/a b", "/two/a b"]);
    let root = db.parent().unwrap();
    fs::set_permissions(root, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&db, fs::Permissions::from_mode(0o644)).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
        UPDATE conversation_summaries SET workspace_uris='[\"file:///live\"]'",
        )
        .unwrap();
    let wal = db.with_extension("db-wal");
    let shm = db.with_extension("db-shm");
    assert!(wal.metadata().unwrap().len() > 32);
    let check = || {
        let rows = crate::reader::agy_bindings(&db).unwrap();
        assert_eq!(rows[0].workspaces, ["/live"]);
        assert_eq!(db.metadata().unwrap().permissions().mode() & 0o777, 0o644);
        assert_eq!(root.metadata().unwrap().permissions().mode() & 0o777, 0o755);
    };
    check();
    assert!(wal.exists() && shm.exists());
    drop(writer);
    assert!(!wal.exists() && !shm.exists());
    check();
    assert!(!wal.exists() && !shm.exists());
    // The shared SQLite opener must still refuse this store.
    assert!(crate::reader::sqlite::database(&db).is_none());
    let refused = |kind| assert_eq!(crate::reader::agy_bindings(&db).err(), Some(kind));
    for (path, mode) in [(root, 0o755), (db.as_path(), 0o644)] {
        fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o020)).unwrap();
        refused(ErrorKind::Other);
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
    let journal = db.with_extension("db-journal");
    fs::write(&journal, []).unwrap();
    fs::set_permissions(&journal, fs::Permissions::from_mode(0o644)).unwrap();
    refused(ErrorKind::ResourceBusy);
    fs::remove_file(journal).unwrap();
    for path in [&wal, &shm] {
        std::os::unix::fs::symlink(&db, path).unwrap();
        refused(ErrorKind::Other);
        fs::remove_file(path).unwrap();
    }
    let file = fs::File::create(&wal).unwrap();
    fs::set_permissions(&wal, fs::Permissions::from_mode(0o664)).unwrap();
    refused(ErrorKind::Other);
    fs::set_permissions(&wal, fs::Permissions::from_mode(0o644)).unwrap();
    file.set_len(64 * 1024 * 1024).unwrap();
    refused(ErrorKind::Other);
    file.set_len(0).unwrap();
    check();
}

#[test]
fn a_private_agy_store_that_a_writer_holds_is_busy() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().canonicalize().unwrap().join("agy.db");
    let writer = private_db(&db);
    writer
        .execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT); BEGIN EXCLUSIVE")
        .unwrap();
    let refused = || crate::reader::agy_bindings(&db).err();
    assert_eq!(refused(), Some(ErrorKind::ResourceBusy));
    // The writer is gone. A table without the known columns stays unreadable.
    drop(writer);
    assert_eq!(refused(), Some(ErrorKind::Other));
}
