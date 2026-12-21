use super::{Batch, PASS, RECORD, Unavailable, records, regular, scan};
use rusqlite::{Connection, OpenFlags, config::DbConfig, limits::Limit};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::time::Duration;

pub(super) const MAX_ROWS: usize = 5000;
const MAX_CONVERSATIONS: usize = 50;
const MAX_DEPTH: usize = 4;
const MAX_PATH: usize = 4096;

pub(super) fn sidecar(path: &Path, suffix: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

pub(super) struct Source {
    file: [u64; 2],
    pub shared_wal: bool,
}

// SQLite reopens paths itself. Keep writers outside the owner's trust boundary
// out of the parent directory and never follow a journal or shared-memory link.
pub(super) fn source(path: &Path) -> Option<Source> {
    let file = regular(path).ok()?;
    let meta = file.metadata().ok()?;
    let dir = path.parent()?.metadata().ok()?;
    if dir.uid() != meta.uid() || dir.mode() & 0o022 != 0 || meta.mode() & 0o022 != 0 {
        return None;
    }
    // SQLite can create WAL sidecars with the database mode even on a
    // read-only connection. Never change the process umask in a library.
    let mut version = [0; 2];
    file.read_exact_at(&mut version, 18).ok()?;
    let shared_wal = version.contains(&2) && meta.mode() & 0o077 != 0 && dir.mode() & 0o077 != 0;
    for suffix in ["-wal", "-shm", "-journal"] {
        match fs::symlink_metadata(sidecar(path, suffix)) {
            Ok(m) if m.is_file() && m.uid() == meta.uid() && m.mode() & 0o022 == 0 => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return None,
        }
    }
    Some(Source {
        file: [meta.dev(), meta.ino()],
        shared_wal,
    })
}

pub(super) fn database(path: &Path) -> Option<(Connection, [u64; 2])> {
    let source = source(path)?;
    if source.shared_wal {
        return None;
    }
    let mut db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .ok()?;
    db.busy_timeout(Duration::ZERO).ok()?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .ok()?;
    for setting in [
        DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA,
        DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER,
        DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW,
    ] {
        db.set_db_config(setting, false).ok()?;
    }
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, (RECORD + MAX_PATH) as i32)
        .ok()?;
    // Bound SQLite VM work even if an index is missing or a schema is hostile.
    let mut ticks = 0;
    db.progress_handler(
        1000,
        Some(move || {
            ticks += 1;
            ticks > 2000
        }),
    )
    .ok()?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA temp_store=MEMORY; BEGIN")
        .ok()?;
    Some((db, source.file))
}

#[derive(Default, Serialize, Deserialize)]
struct Messages {
    file: [u64; 2],
    // The writer can finish a message after inserting it. Reuse its counters
    // only while the stored revision is unchanged.
    rows: BTreeMap<i64, (i64, records::Counts)>,
}

/// Select one session explicitly when a database holds multiple conversations.
pub fn opencode_session(
    path: &Path,
    id: &str,
    cursor: &[u8],
    budget: usize,
) -> Result<Batch, Unavailable> {
    opencode(path, Some(id), cursor, budget).ok_or(Unavailable)
}

pub(super) fn opencode(
    path: &Path,
    session: Option<&str>,
    cursor: &[u8],
    budget: usize,
) -> Option<Batch> {
    if cursor.len() > PASS {
        return None;
    }
    let (db, file) = database(path)?;
    let single;
    let id = if let Some(id) = session {
        id
    } else {
        let mut ids = db
            .prepare("SELECT DISTINCT session_id FROM message LIMIT 2")
            .ok()?;
        let mut rows = ids.query([]).ok()?;
        single = match rows.next().ok()? {
            Some(row) => row.get::<_, String>(0).ok()?,
            None => {
                return Some(Batch {
                    cursor: Vec::new(),
                    usage: records::usage([None; 4]),
                    truncated: false,
                });
            }
        };
        if rows.next().ok()?.is_some() {
            return None;
        }
        single.as_str()
    };
    if id.is_empty() || id.len() > 128 {
        return None;
    }
    let previous: Messages = if cursor.is_empty() {
        Messages::default()
    } else {
        serde_json::from_slice(cursor).ok()?
    };
    let mut state = Messages {
        file,
        ..Messages::default()
    };
    const SQL: &str = "SELECT rowid,time_updated FROM message WHERE session_id=?1
                    ORDER BY time_created,rowid LIMIT ?2";
    let args = (id, (records::MAX_IDENTITIES + 1) as i64);
    let plan: String = db
        .query_row(&format!("EXPLAIN QUERY PLAN {SQL}"), args, |r| r.get(3))
        .ok()?;
    if !plan.starts_with("SEARCH message ") || !plan.contains("(session_id=?)") {
        return None;
    }
    let mut keys = db.prepare(SQL).ok()?;
    let mut rows = keys.query(args).ok()?;
    let mut sizes = db
        .prepare("SELECT octet_length(data) FROM message WHERE rowid=?1")
        .ok()?;
    let mut body = db.prepare("SELECT data FROM message WHERE rowid=?1").ok()?;
    let mut remaining = budget.min(PASS);
    let mut totals = [None; 4];
    let mut truncated = false;
    let mut fetched = 0;
    let mut seen = 0;
    while let Some(row) = rows.next().ok()? {
        seen += 1;
        if seen > records::MAX_IDENTITIES {
            return None;
        }
        let key: i64 = row.get(0).ok()?;
        let updated: i64 = row.get(1).ok()?;
        let old = previous
            .rows
            .get(&key)
            .filter(|_| previous.file == file)
            .copied();
        let entry = if old.is_some_and(|(stamp, _)| stamp == updated) {
            old
        } else if remaining == 0 || fetched == MAX_ROWS {
            truncated = true;
            old
        } else {
            let size =
                usize::try_from(sizes.query_row([key], |r| r.get::<_, i64>(0)).ok()?).ok()?;
            if size > RECORD {
                truncated = true;
                Some((updated, [None; 4]))
            } else if size > remaining {
                remaining = 0;
                truncated = true;
                old
            } else {
                remaining -= size;
                fetched += 1;
                let data: String = body.query_row([key], |r| r.get(0)).ok()?;
                let message: serde_json::Value = serde_json::from_str(&data).ok()?;
                let t = &message["tokens"];
                let counts = if message["role"] == "assistant" {
                    [
                        t["input"].as_u64(),
                        t["output"].as_u64(),
                        t["cache"]["read"].as_u64(),
                        t["cache"]["write"].as_u64(),
                    ]
                } else {
                    [None; 4]
                };
                Some((updated, counts))
            }
        };
        if let Some((stamp, counts)) = entry {
            records::add(&mut totals, counts).ok()?;
            state.rows.insert(key, (stamp, counts));
        }
    }
    let cursor = serde_json::to_vec(&state).ok()?;
    if cursor.len() > PASS {
        return None;
    }
    Some(Batch {
        cursor,
        usage: records::usage(totals),
        truncated,
    })
}

/// Look up exactly one Codex thread. Only rollouts below this database's
/// sessions directory are eligible, even if a metadata record says otherwise.
pub fn codex_thread(
    path: &Path,
    id: &str,
    cursor: &[u8],
    budget: usize,
) -> Result<Batch, Unavailable> {
    if id.is_empty() || id.len() > 128 {
        return Err(Unavailable);
    }
    let (db, _) = database(path).ok_or(Unavailable)?;
    const SQL: &str =
        "SELECT rollout_path FROM threads WHERE id=?1 AND octet_length(rollout_path)<=?2 LIMIT 1";
    let args = (id, MAX_PATH.min(budget) as i64);
    let plan: String = db
        .query_row(&format!("EXPLAIN QUERY PLAN {SQL}"), args, |r| r.get(3))
        .map_err(|_| Unavailable)?;
    if !plan.starts_with("SEARCH threads ") || !plan.contains("(id=?)") {
        return Err(Unavailable);
    }
    let rollout: String = db
        .query_row(SQL, args, |r| r.get(0))
        .map_err(|_| Unavailable)?;
    let store = Path::new(&rollout);
    let root = path.parent().ok_or(Unavailable)?.join("sessions");
    if !store.starts_with(root) || !store.extension().is_some_and(|e| e == "jsonl") {
        return Err(Unavailable);
    }
    super::read(
        store,
        cursor,
        budget
            .min(PASS)
            .checked_sub(rollout.len())
            .ok_or(Unavailable)?,
    )
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

/// Read one agy conversation and its descendants. The SQLite parent column
/// has no index, so build the bounded family map once, never once per child.
pub fn agy_tree(
    path: &Path,
    seed: &str,
    cursor: &[u8],
    budget: usize,
) -> Result<Batch, Unavailable> {
    if !valid_id(seed) || cursor.len() > PASS {
        return Err(Unavailable);
    }
    let (db, _) = database(path).ok_or(Unavailable)?;
    let mut remaining = budget.min(PASS);
    let mut query = db
        .prepare(
            "SELECT CASE WHEN octet_length(conversation_id)=36 THEN conversation_id END,
             CASE WHEN octet_length(parent_conversation_id)<=36 THEN parent_conversation_id
                  WHEN parent_conversation_id IS NOT NULL THEN 'invalid' END
             FROM conversation_summaries LIMIT ?1",
        )
        .map_err(|_| Unavailable)?;
    let rows = query
        .query_map([(MAX_ROWS + 1) as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .map_err(|_| Unavailable)?;
    let mut children = BTreeMap::<String, Vec<String>>::new();
    let mut found = false;
    for (n, row) in rows.enumerate() {
        let (id, parent) = row.map_err(|_| Unavailable)?;
        let parent = parent.unwrap_or_default();
        if n >= MAX_ROWS || !valid_id(&id) || (!parent.is_empty() && !valid_id(&parent)) {
            return Err(Unavailable);
        }
        remaining = remaining
            .checked_sub(id.len() + parent.len())
            .ok_or(Unavailable)?;
        found |= id == seed;
        children.entry(parent).or_default().push(id);
    }
    if !found {
        return Err(Unavailable);
    }
    let mut queue = vec![(seed.to_owned(), 0)];
    let mut prior: BTreeMap<String, super::Cursor> = if cursor.is_empty() {
        BTreeMap::new()
    } else {
        serde_json::from_slice(cursor).map_err(|_| Unavailable)?
    };
    let mut states = BTreeMap::new();
    let mut totals = [None; 4];
    let mut truncated = false;
    let root = path.parent().ok_or(Unavailable)?.join("brain");
    let mut i = 0;
    while i < queue.len() {
        let (id, depth) = queue[i].clone();
        i += 1;
        if depth < MAX_DEPTH
            && let Some(ids) = children.remove(&id)
        {
            for child in ids {
                if queue.iter().any(|(s, _)| *s == child) {
                    continue;
                }
                if queue.len() >= MAX_CONVERSATIONS {
                    return Err(Unavailable);
                }
                queue.push((child, depth + 1));
            }
        }
        let log = root
            .join(&id)
            .join(".system_generated/logs/transcript.jsonl");
        let bytes = match prior.remove(&id) {
            Some(state) => serde_json::to_vec(&state).map_err(|_| Unavailable)?,
            None => Vec::new(),
        };
        let file = match regular(&log) {
            Ok(file) => file,
            Err(e) if id != seed && e.kind() == std::io::ErrorKind::NotFound => {
                truncated = true;
                continue;
            }
            Err(_) => return Err(Unavailable),
        };
        let (state, cut) = scan(file, false, &bytes, &mut remaining, None, None)?;
        truncated |= cut;
        let u = state.summary.usage()?;
        records::add(
            &mut totals,
            [u.input, u.output, u.cache_read, u.cache_write],
        )?;
        states.insert(id, state);
    }
    let cursor = serde_json::to_vec(&states).map_err(|_| Unavailable)?;
    if cursor.len() > PASS {
        return Err(Unavailable);
    }
    Ok(Batch {
        cursor,
        usage: records::usage(totals),
        truncated,
    })
}
