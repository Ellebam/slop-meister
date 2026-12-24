use super::{Unavailable, regular, sqlite};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

pub struct Binding {
    pub id: String,
    pub child: bool,
    pub workspaces: Vec<String>,
}

fn workspace(uri: &str) -> Option<String> {
    let uri = uri.strip_prefix("file://")?;
    let path = uri[uri.find('/')?..].split(['?', '#']).next()?;
    let mut bytes = Vec::new();
    let mut raw = path.bytes();
    while let Some(b) = raw.next() {
        if b == b'%' {
            let hi = char::from(raw.next()?).to_digit(16)?;
            let lo = char::from(raw.next()?).to_digit(16)?;
            bytes.push((hi * 16 + lo) as u8)
        } else {
            bytes.push(b)
        }
    }
    String::from_utf8(bytes).ok().filter(|s| !s.contains('\0'))
}

// A checkpoint can replace pages without changing the file size. Compare the
// database change counter and WAL salts as well as both files' identities.
#[derive(PartialEq)]
struct Revision {
    file: [u64; 2],
    size: u64,
    times: [i64; 4],
    header: [u8; 32],
}

fn input(path: &Path) -> io::Result<(File, Revision)> {
    let file = regular(path)?;
    let m = file.metadata()?;
    let mut header = [0; 32];
    if m.len() != 0 {
        file.read_exact_at(&mut header, 0)?;
    }
    Ok((
        file,
        Revision {
            file: [m.dev(), m.ino()],
            size: m.len(),
            times: [m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()],
            header,
        },
    ))
}

const LIMIT: u64 = 64 * 1024 * 1024;

fn snapshot(db: &Path, target: &Path) -> Option<()> {
    let journal = sqlite::sidecar(db, "-journal");
    let wal = sqlite::sidecar(db, "-wal");
    let log = || match input(&wal) {
        Ok(pair) => Some(Some(pair)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(None),
        _ => None,
    };
    if journal.try_exists().ok()? {
        return None;
    }
    let (main, before) = input(db).ok()?;
    let pending: Option<(File, Revision)> = log()?;
    if before
        .size
        .checked_add(pending.as_ref().map_or(0, |(_, r)| r.size))?
        > LIMIT
    {
        return None;
    }
    let copy = |file: File, size: u64, dest: &Path| {
        let mut out = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dest)
            .ok()?;
        (io::copy(&mut file.take(size), &mut out).ok()? == size).then_some(())
    };
    copy(main, before.size, target)?;
    let previous = if let Some((file, rev)) = pending {
        copy(file, rev.size, &sqlite::sidecar(target, "-wal"))?;
        Some(rev)
    } else {
        None
    };
    // Let SQLite rebuild shared memory from committed frames in private.
    (sqlite::source(db)?.shared_wal
        && !journal.try_exists().ok()?
        && log()?.map(|(_, r)| r) == previous
        && input(db).ok()?.1 == before)
        .then_some(())
}

/// Why the copy was refused. A store with the right owner and size was only written to.
fn refusal(db: &Path) -> io::ErrorKind {
    let size = |path: &Path| match regular(path).and_then(|file| file.metadata()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(0),
        file => file.ok().map(|m| m.len()),
    };
    match size(db).zip(size(&sqlite::sidecar(db, "-wal"))) {
        Some((main, wal)) if main.saturating_add(wal) <= LIMIT => io::ErrorKind::ResourceBusy,
        _ => io::ErrorKind::Other,
    }
}

/// The error is `ResourceBusy` when only another try can help.
pub fn agy_bindings(db: &Path) -> Result<Vec<Binding>, io::ErrorKind> {
    let scratch;
    let copy;
    let db = if sqlite::source(db).ok_or(Unavailable)?.shared_wal {
        scratch = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .map_err(|_| Unavailable)?;
        copy = scratch
            .path()
            .canonicalize()
            .map_err(|_| Unavailable)?
            .join("agy.db");
        snapshot(db, &copy).ok_or_else(|| refusal(db))?;
        &copy
    } else {
        db
    };
    let (conn, _) = sqlite::database(db).ok_or(Unavailable)?;
    let mut query = conn
        .prepare(
            "SELECT conversation_id,coalesce(parent_conversation_id,'')!='',workspace_uris,
                    CASE WHEN octet_length(last_modified_time) BETWEEN 1 AND 64 THEN last_modified_time END
         FROM conversation_summaries LIMIT ?1",
        )
        .map_err(|e| match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DatabaseBusy) => io::ErrorKind::ResourceBusy,
            _ => io::ErrorKind::Other,
        })?;
    let mut rows = query
        .query([(sqlite::MAX_ROWS + 1) as i64])
        .map_err(|_| Unavailable)?;
    let mut budget = super::PASS;
    let mut result = Vec::new();
    while let Some(row) = rows.next().map_err(|_| Unavailable)? {
        let id: String = row.get(0).map_err(|_| Unavailable)?;
        let child = row.get(1).map_err(|_| Unavailable)?;
        let uris: Option<String> = row.get(2).map_err(|_| Unavailable)?;
        let modified: String = row.get(3).map_err(|_| Unavailable)?;
        let text = uris.as_deref().unwrap_or("[]");
        budget = budget
            .checked_sub(id.len() + text.len())
            .ok_or(Unavailable)?;
        if result.len() >= sqlite::MAX_ROWS || !sqlite::valid_id(&id) {
            return Err(Unavailable.into());
        }
        let workspaces = serde_json::from_str::<Vec<serde_json::Value>>(text)
            .unwrap_or_default()
            .iter()
            .filter_map(|v| workspace(v.as_str()?))
            .collect();
        result.push((
            modified,
            Binding {
                id,
                child,
                workspaces,
            },
        ));
    }
    // The bot reads the newest conversation. Sort only after enforcing the scan budget.
    result.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(result.into_iter().map(|(_, binding)| binding).collect())
}

#[test]
fn snapshot_rejects_a_wal_created_during_the_copy() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("store");
    fs::create_dir(&root).unwrap();
    let db = root.join("agy.db");
    let writer = rusqlite::Connection::open(&db).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(x)")
        .unwrap();
    drop(writer);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&db, fs::Permissions::from_mode(0o644)).unwrap();
    let wal = sqlite::sidecar(&db, "-wal");
    assert!(!wal.exists());
    assert!(snapshot(&db, &root.join("stable.db")).is_some());

    // Use the absent WAL as the destination so it appears exactly between
    // the two source checks, without a timing race or a production hook.
    assert!(snapshot(&db, &wal).is_none());
    assert_eq!(fs::read(wal).unwrap(), fs::read(db).unwrap());
}
