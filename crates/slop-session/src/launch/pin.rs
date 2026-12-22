#[test]
fn refuses_a_second_release_for_same_workspace_inode() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let ws = root.join("worker");
    fs::create_dir(&ws).unwrap();
    let first = Digest::try_from("a".repeat(64)).unwrap();
    publish(&root, &ws, &first).unwrap();
    publish(&root, &ws, &first).unwrap();
    let other = Digest::try_from("b".repeat(64)).unwrap();
    assert!(
        publish(&root, &ws, &other)
            .unwrap_err()
            .contains("different release")
    );
    assert_eq!(root.join("launch-refs").read_dir().unwrap().count(), 1);
}

use crate::workspace::{absent, hash, home, pinned, private};
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, release::Digest, state};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const INDEX_WAIT: Duration = Duration::from_secs(15);
const INDEX_POLL: Duration = Duration::from_millis(50);

/// Proof token that the caller holds `launch-index.lock`.
#[must_use = "the index lock is released when the guard is dropped"]
pub(crate) struct IndexLock {
    _guard: Lock,
}

fn check_index_lock(root: &Path) -> Result<(), String> {
    Lock::check(&root.join("launch-index.lock")).map_err(|e| {
        format!(
            "launch index unsafe: {}",
            crate::repository::sanitize(&e.to_string())
        )
    })
}

// Global lock order: roster.lock / update.lock -> launch-locks/<name> -> launch-index.lock.
// `launch-index.lock` is a pure leaf lock held only for index reads and updates; callers must
// never acquire another lock while holding `IndexLock`.
pub(crate) fn lock_index_within(root: &Path, wait: Duration) -> Result<IndexLock, String> {
    ensure(root)?;
    let path = root.join("launch-index.lock");
    let deadline = Instant::now() + wait;
    loop {
        match Lock::acquire(&path) {
            Ok(guard) => return Ok(IndexLock { _guard: guard }),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                let now = Instant::now();
                if now >= deadline {
                    let waited = if wait.is_zero() {
                        String::new()
                    } else {
                        format!(" after {}s", wait.as_secs())
                    };
                    return Err(format!("launch index busy: launch-index.lock held{waited}"));
                }
                let sleep = INDEX_POLL.min(deadline.saturating_duration_since(now));
                if !sleep.is_zero() {
                    std::thread::sleep(sleep);
                }
            }
            Err(e) => {
                return Err(format!(
                    "launch index unsafe: {}",
                    crate::repository::sanitize(&e.to_string())
                ));
            }
        }
    }
}

pub(crate) fn lock_index(root: &Path) -> Result<IndexLock, String> {
    lock_index_within(root, INDEX_WAIT)
}

pub fn ensure(dir: &Path) -> Result<(), String> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| e.to_string())?;
    private(dir)
}

pub struct Pin {
    pub release: Digest,
    pub binary: PathBuf,
}

impl Pin {
    pub fn select(prior: Option<&Value>) -> Result<Self, String> {
        let paths = home()?;
        ensure(&paths.state())?;
        check_index_lock(&paths.state())?;
        let release = if let Some(value) = prior {
            Digest::try_from(value.as_str().ok_or("invalid saved release")?.to_owned())?
        } else {
            let target = fs::read_link(paths.data().join("current"))
                .map_err(|_| "missing installed release")?;
            let id = target
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or("invalid release")?;
            if target != Path::new("releases").join(id) {
                return Err("unexpected release link".into());
            }
            Digest::try_from(id.to_owned())?
        };
        Ok(Self {
            binary: pinned(&release)?,
            release,
        })
    }
    pub fn record(&self, ws: &Path) -> Result<(), String> {
        let root = home()?.state();
        record_in(&root, ws, &self.release, || {
            pinned(&self.release).map(|_| ())
        })
    }
}

fn record_in<F>(root: &Path, ws: &Path, release: &Digest, check_release: F) -> Result<(), String>
where
    F: FnOnce() -> Result<(), String>,
{
    let _guard = lock_index(root)?;
    check_release().map_err(|_| {
        "selected release was removed during launch; no session started and no launch reference was written"
            .to_owned()
    })?;
    publish(root, ws, release)
}

fn publish(root: &Path, ws: &Path, digest: &Digest) -> Result<(), String> {
    let m = ws.symlink_metadata().map_err(|_| "missing workspace")?;
    if !m.is_dir()
        || ws.canonicalize().ok().as_deref() != Some(ws)
        || m.uid() != rustix::process::getuid().as_raw()
    {
        return Err("unsafe workspace reference".into());
    }
    let dir = root.join("launch-refs");
    ensure(&dir)?;
    let key = reference(ws, m.dev(), m.ino());
    let path = dir.join(&key);
    let index = lookup(root)?;
    let prior = index.as_ref().and_then(|v| v["refs"].get(&key));
    if prior.is_some_and(|v| v != digest.as_str()) {
        return Err("workspace pinned to a different release".into());
    }
    let record = json!({"version":1,"workspace":ws,"dev":m.dev(),"ino":m.ino(),"release":digest});
    match state::load::<Value>(&path) {
        Ok(old) if old == record => (),
        Ok(_) => return Err("workspace pinned to a different release".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => {
            state::save(&path, &record).map_err(|_| "failed to publish launch reference")?;
        }
        Err(_) => return Err("unreadable launch reference".into()),
    }
    if prior.is_some() {
        return Ok(());
    }
    let Some(mut index) = index else {
        return Ok(());
    };
    index["refs"][key] = json!(digest);
    state::save(&root.join("launch-index.json"), &index)
        .map_err(|_| "cannot publish launch index".into())
}

// The caller holds `IndexLock` across all members. A mismatch makes GC fail closed.
pub(crate) fn repin(
    _guard: &IndexLock,
    ws: &Path,
    old: &Value,
    next: &Value,
) -> Result<(), String> {
    let root = home()?.state();
    let m = ws.symlink_metadata().map_err(|_| "missing workspace")?;
    let key = reference(ws, m.dev(), m.ino());
    let path = root.join("launch-refs").join(&key);
    private(path.parent().unwrap())?;
    let mut index = lookup(&root)?;
    let mut record: Value = state::load(&path).map_err(|_| "missing launch reference")?;
    if record != json!({"version":1,"workspace":ws,"dev":m.dev(),"ino":m.ino(),"release":old})
        || index.as_ref().is_some_and(|i| &i["refs"][&key] != old)
    {
        return Err("launch reference changed".into());
    }
    record["release"] = next.clone();
    state::save(&path, &record).map_err(|_| "cannot update launch reference")?;
    if let Some(ref mut index) = index {
        index["refs"][key] = next.clone();
        if state::save(&root.join("launch-index.json"), index).is_err() {
            record["release"] = old.clone();
            state::save(&path, &record).map_err(|_| "cannot restore launch reference")?;
            return Err("cannot update launch index".into());
        }
    }
    Ok(())
}

fn lookup(root: &Path) -> Result<Option<Value>, String> {
    let file = root.join("launch-index.json");
    match state::load::<Value>(&file) {
        Ok(v) if v["version"] == 1 && v["refs"].is_object() => Ok(Some(v)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !file.is_symlink() => {
            // Older launchers wrote only individual pins. GC must keep all releases
            // until the last such pin is gone. Never infer completeness from a scan.
            let mut pins = root
                .join("launch-refs")
                .read_dir()
                .map_err(|_| "unreadable pins")?;
            Ok(pins
                .next()
                .is_none()
                .then(|| json!({"version":1,"refs":{}})))
        }
        _ => Err("incomplete launch index".into()),
    }
}
fn reference(ws: &Path, dev: u64, ino: u64) -> String {
    let key = hash(ws.as_os_str().as_encoded_bytes());
    format!("{key}.{dev}.{ino}.json")
}

fn verify_entry(
    root: &Path,
    ws: &Path,
    dev: u64,
    ino: u64,
) -> Result<Option<(PathBuf, Option<Value>, String)>, String> {
    let dir = root.join("launch-refs");
    let prefix = format!("{}.", hash(ws.as_os_str().as_encoded_bytes()));
    if dir
        .symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        if !root
            .join("launch-index.json")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            return Err("incomplete launch index".into());
        }
        return Ok(None);
    }
    private(&dir)?;
    let key = reference(ws, dev, ino);
    let path = dir.join(&key);
    let index = lookup(root)?;
    let r: Value = match state::load(&path) {
        Ok(r) => r,
        Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {
            let has_ref = fs::read_dir(&dir)
                .map_err(|_| "unreadable launch references")?
                .any(|entry| {
                    entry.is_err()
                        || entry.ok().is_some_and(|e| {
                            e.file_name()
                                .to_str()
                                .is_none_or(|n| n.starts_with(&prefix))
                        })
                });
            let has_index = index.as_ref().is_some_and(|v| {
                v["refs"]
                    .as_object()
                    .is_some_and(|refs| refs.keys().any(|k| k.starts_with(&prefix)))
            });
            if has_ref || has_index {
                return Err("missing exact launch reference".into());
            }
            return Ok(None);
        }
        Err(_) => return Err("missing exact launch reference".into()),
    };
    let digest = Digest::try_from(
        index
            .as_ref()
            .map_or(&r["release"], |v| &v["refs"][&key])
            .as_str()
            .ok_or("missing release")?
            .to_owned(),
    )?;
    if r != json!({"version":1,"workspace":ws,"dev":dev,"ino":ino,"release":digest}) {
        return Err("launch reference changed".into());
    }
    Ok(Some((path, index, key)))
}

pub(crate) fn check_removable(
    _guard: &IndexLock,
    ws: &Path,
    dev: u64,
    ino: u64,
) -> Result<(), String> {
    verify_entry(&home()?.state(), ws, dev, ino).map(|_| ())
}

pub(crate) fn removed(_guard: &IndexLock, ws: &Path, dev: u64, ino: u64) -> Result<(), String> {
    release(&home()?.state(), ws, dev, ino)
}

pub(crate) fn retire_absent(ws: &Path) -> Result<bool, String> {
    let root = home()?.state();
    let _guard = lock_index(&root)?;
    retire_absent_in(&root, ws)
}

fn retire_absent_in(root: &Path, ws: &Path) -> Result<bool, String> {
    if !ws
        .symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        return Err("workspace exists, preserve release".into());
    }
    let dir = root.join("launch-refs");
    if dir
        .symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        return Ok(false);
    }
    let Some((dev, ino)) = saved_in(root, ws)? else {
        let prefix = format!("{}.", hash(ws.as_os_str().as_encoded_bytes()));
        if lookup(root)?.is_some_and(|index| {
            index["refs"]
                .as_object()
                .is_some_and(|refs| refs.keys().any(|k| k.starts_with(&prefix)))
        }) {
            return Err("incomplete launch index entry remains for absent workspace".into());
        }
        return Ok(false);
    };
    release(root, ws, dev, ino)?;
    Ok(true)
}

/// The folder identity in the one launch reference of this workspace path.
pub(crate) fn saved(ws: &Path) -> Result<Option<(u64, u64)>, String> {
    saved_in(&home()?.state(), ws)
}

fn saved_in(root: &Path, ws: &Path) -> Result<Option<(u64, u64)>, String> {
    let dir = root.join("launch-refs");
    if absent(&dir) {
        return Ok(None);
    }
    private(&dir)?;
    let prefix = format!("{}.", hash(ws.as_os_str().as_encoded_bytes()));
    let mut matched = None;
    for entry in fs::read_dir(&dir).map_err(|_| "unreadable launch references")? {
        let entry = entry.map_err(|_| "unreadable launch references")?;
        let name = entry.file_name();
        if !name
            .to_str()
            .is_some_and(|n| n.starts_with(&prefix) && referenced(n))
        {
            continue;
        }
        let Some(record) = load(&entry.path())? else {
            continue;
        };
        if record["version"] == 1
            && record["workspace"] == json!(ws)
            && let (Some(dev), Some(ino)) = (record["dev"].as_u64(), record["ino"].as_u64())
            && matched.replace((dev, ino)).is_some()
        {
            return Err("ambiguous launch reference".into());
        }
    }
    Ok(matched)
}

/// Whether a file name has the form that `reference` gives. A stopped write leaves other names behind.
fn referenced(name: &str) -> bool {
    let parts: Vec<_> = name.split('.').collect();
    let number = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
    matches!(parts[..], [key, dev, ino, "json"]
        if key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()) && number(dev) && number(ino))
}

/// Reads one listed reference. Another session can retire it after the listing.
fn load(path: &Path) -> Result<Option<Value>, String> {
    match state::load::<Value>(path) {
        Ok(record) if record["workspace"].is_string() => Ok(Some(record)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        _ => Err(format!(
            "unreadable launch reference {}. Look at it, then move it away",
            crate::repository::sanitize(&path.to_string_lossy())
        )),
    }
}

/// Launched workspaces with the same name in other repositories.
pub(crate) fn namesakes(ws: &Path) -> Result<Vec<PathBuf>, String> {
    let dir = home()?.state().join("launch-refs");
    let mut found = Vec::new();
    if absent(&dir) {
        return Ok(found);
    }
    private(&dir)?;
    for entry in fs::read_dir(&dir).map_err(|_| "unreadable launch references")? {
        let entry = entry.map_err(|_| "unreadable launch references")?;
        if !entry.file_name().to_str().is_some_and(referenced) {
            continue;
        }
        let Some(record) = load(&entry.path())? else {
            continue;
        };
        let other = Path::new(
            record["workspace"]
                .as_str()
                .ok_or("invalid launch reference")?,
        );
        if other != ws && other.file_name() == ws.file_name() {
            found.push(other.to_owned());
        }
    }
    Ok(found)
}

// The caller holds `IndexLock`. Any interrupted update leaves GC unable to delete.
fn release(root: &Path, ws: &Path, dev: u64, ino: u64) -> Result<(), String> {
    if !ws
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Err("workspace reappeared, preserve release".into());
    }
    let entry = verify_entry(root, ws, dev, ino)?;
    let launch = root.join("launch");
    if launch
        .try_exists()
        .map_err(|_| "unknown launch directory")?
        || launch.is_symlink()
    {
        private(&launch)?;
        let id = launch.join(hash(ws.as_os_str().as_encoded_bytes()));
        for path in [id.with_extension("json"), id.with_extension("stopped")] {
            match state::load::<Value>(&path) {
                Ok(record) if record["workspace"] == json!(ws) && record["version"] == 1 => {
                    fs::remove_file(path).map_err(|_| "cannot retire worker identity")?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => (),
                _ => return Err("worker identity changed".into()),
            }
        }
    }
    let Some((path, index, key)) = entry else {
        return Ok(());
    };
    fs::remove_file(path).map_err(|_| "cannot remove launch reference")?;
    let Some(mut index) = index else {
        return Ok(());
    };
    index["refs"].as_object_mut().unwrap().remove(&key);
    state::save(&root.join("launch-index.json"), &index)
        .map_err(|_| "cannot retire launch reference".into())
}

#[test]
fn legacy_references_allow_launch_without_claiming_complete_inventory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let ws = root.join("worker");
    fs::create_dir(&ws).unwrap();
    let digest = Digest::try_from("b".repeat(64)).unwrap();
    publish(&root, &ws, &digest).unwrap();
    let index = root.join("launch-index.json");
    fs::remove_file(&index).unwrap();
    publish(&root, &ws, &digest).unwrap();
    let next = root.join("second");
    fs::create_dir(&next).unwrap();
    publish(&root, &next, &digest).unwrap();
    let m = next.metadata().unwrap();
    fs::remove_dir(&next).unwrap();
    release(&root, &next, m.dev(), m.ino()).unwrap();
    assert!(!index.exists());
    assert_eq!(root.join("launch-refs").read_dir().unwrap().count(), 1);
}

#[test]
fn only_a_retired_reference_counts_as_gone() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("worker");
    assert!(referenced(&reference(&ws, 66306, 1)));
    assert!(!referenced(".tmpQ7x2Lk"));
    let path = dir.path().join(reference(&ws, 66306, 1));
    assert_eq!(load(&path), Ok(None));
    fs::write(&path, "").unwrap();
    assert!(load(&path).is_err());
}

#[test]
fn deletion_requires_absence_and_exact_reference() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let ws = root.join("worker");
    fs::create_dir(&ws).unwrap();
    let m = ws.metadata().unwrap();
    let first = Digest::try_from("b".repeat(64)).unwrap();
    publish(&root, &ws, &first).unwrap();
    assert!(release(&root, &ws, m.dev(), m.ino()).is_err());
    fs::remove_dir(&ws).unwrap();
    assert!(release(&root, &ws, m.dev(), m.ino() + 1).is_err());
    release(&root, &ws, m.dev(), m.ino()).unwrap();
    assert_eq!(root.join("launch-refs").read_dir().unwrap().count(), 0);
    let snap: Value = state::load(&root.join("launch-index.json")).unwrap();
    assert_eq!(snap["refs"], json!({}));
}

#[test]
fn lock_index_waits_for_holder_times_out_and_rejects_unsafe() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();

    // Transient holder releases within the wait window -> waiter succeeds.
    let held = lock_index_within(&root, Duration::from_secs(1)).unwrap();
    let wait_root = root.clone();
    let waiter = std::thread::spawn(move || lock_index_within(&wait_root, Duration::from_secs(2)));
    std::thread::sleep(Duration::from_millis(150));
    drop(held);
    let acquired = waiter.join().unwrap().unwrap();
    drop(acquired);

    // Persistent holder times out with "launch index busy:".
    let held = lock_index_within(&root, Duration::from_secs(1)).unwrap();
    let start = Instant::now();
    let err = lock_index_within(&root, Duration::from_millis(120))
        .err()
        .unwrap();
    assert!(start.elapsed() >= Duration::from_millis(100));
    assert!(err.starts_with("launch index busy:"), "{err}");
    drop(held);

    // Contended hard-linked lock file is classified immediately as unsafe, never busy.
    let lock_path = root.join("launch-index.lock");
    let held = lock_index_within(&root, Duration::from_secs(1)).unwrap();
    let hard = root.join("launch-index.hardlink");
    fs::hard_link(&lock_path, &hard).unwrap();
    let start = Instant::now();
    let hard_err = lock_index_within(&root, Duration::from_secs(5))
        .err()
        .unwrap();
    assert!(hard_err.starts_with("launch index unsafe:"), "{hard_err}");
    assert!(start.elapsed() < Duration::from_millis(500));
    fs::remove_file(&hard).unwrap();
    drop(held);

    // Unsafe symlink fails immediately with "launch index unsafe".
    fs::remove_file(&lock_path).unwrap();
    let target = root.join("elsewhere");
    fs::write(&target, b"").unwrap();
    symlink(&target, &lock_path).unwrap();
    let start = Instant::now();
    let unsafe_err = lock_index_within(&root, Duration::from_secs(5))
        .err()
        .unwrap();
    assert!(
        unsafe_err.starts_with("launch index unsafe:"),
        "{unsafe_err}"
    );
    assert!(start.elapsed() < Duration::from_millis(500));
    fs::remove_file(&lock_path).unwrap();

    // FIFO swapped at the lock path fails immediately without blocking.
    let status = std::process::Command::new("mkfifo")
        .arg(&lock_path)
        .status()
        .unwrap();
    assert!(status.success());
    let start = Instant::now();
    let fifo_err = lock_index_within(&root, Duration::from_secs(5))
        .err()
        .unwrap();
    assert!(fifo_err.starts_with("launch index unsafe:"), "{fifo_err}");
    assert!(start.elapsed() < Duration::from_millis(500));
}

#[test]
fn record_refuses_when_selected_release_was_removed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let ws = root.join("worker");
    fs::create_dir(&ws).unwrap();
    let digest = Digest::try_from("d".repeat(64)).unwrap();
    let err = record_in(&root, &ws, &digest, || {
        Err("pinned workspace binary digest mismatch".into())
    })
    .unwrap_err();
    assert!(
        err.contains("selected release was removed during launch")
            && err.contains("no session started")
            && !err.contains("rm -rf")
            && !err.contains("--force")
            && !err.contains("branch -D"),
        "{err}"
    );
    assert!(!root.join("launch-refs").exists());
    assert!(!root.join("launch-index.json").exists());
}

#[test]
fn retire_absent_recovers_orphaned_reference_and_rejects_live_workspace() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let ws = root.join("worker");
    fs::create_dir(&ws).unwrap();
    let digest = Digest::try_from("c".repeat(64)).unwrap();
    publish(&root, &ws, &digest).unwrap();
    assert!(
        retire_absent_in(&root, &ws)
            .unwrap_err()
            .contains("workspace exists")
    );
    fs::remove_dir(&ws).unwrap();
    assert!(retire_absent_in(&root, &ws).unwrap());
    assert!(!retire_absent_in(&root, &ws).unwrap());
    assert_eq!(root.join("launch-refs").read_dir().unwrap().count(), 0);
    let snap: Value = state::load(&root.join("launch-index.json")).unwrap();
    assert_eq!(snap["refs"], json!({}));

    // Dangling launch-index.json entry without its launch-refs file must fail closed.
    fs::create_dir(&ws).unwrap();
    let meta = ws.metadata().unwrap();
    let key = reference(&ws, meta.dev(), meta.ino());
    publish(&root, &ws, &digest).unwrap();
    fs::remove_dir(&ws).unwrap();
    fs::remove_file(root.join("launch-refs").join(&key)).unwrap();
    assert!(
        retire_absent_in(&root, &ws)
            .unwrap_err()
            .contains("incomplete launch index entry")
    );
}
