#[test]
fn refuses_a_second_release_for_same_workspace_inode() {
    let root = tempfile::tempdir().unwrap();
    let ws = root.path().join("worker");
    fs::create_dir(&ws).unwrap();
    let first = Digest::try_from("a".repeat(64)).unwrap();
    publish(root.path(), &ws, &first).unwrap();
    publish(root.path(), &ws, &first).unwrap();
    let other = Digest::try_from("b".repeat(64)).unwrap();
    assert!(
        publish(root.path(), &ws, &other)
            .unwrap_err()
            .contains("different release")
    );
    assert_eq!(
        root.path().join("launch-refs").read_dir().unwrap().count(),
        1
    );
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

fn live_holder(path: &Path) -> Option<String> {
    let raw = Lock::read_holder(path)?;
    let (pid_part, op) = raw.split_once(' ')?;
    let pid = pid_part.strip_prefix("pid=")?.parse::<u32>().ok()?;
    if pid == 0
        || absent(pid)
        || op.is_empty()
        || op.len() > 64
        || !op
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return None;
    }
    Some(format!("pid={pid} {op}"))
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
pub(crate) fn lock_index_within(
    root: &Path,
    wait: Duration,
    op: &str,
) -> Result<IndexLock, String> {
    ensure(root)?;
    let path = root.join("launch-index.lock");
    let deadline = Instant::now() + wait;
    loop {
        match Lock::acquire(&path) {
            Ok(mut guard) => {
                guard.set_holder(op);
                return Ok(IndexLock { _guard: guard });
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                let now = Instant::now();
                if now >= deadline {
                    let waited = if wait.is_zero() {
                        String::new()
                    } else {
                        format!(" after {}s", wait.as_secs())
                    };
                    let holder = live_holder(&path)
                        .map(|h| format!(" (last recorded holder: {h})"))
                        .unwrap_or_default();
                    return Err(format!(
                        "launch index busy: launch-index.lock held{waited}{holder}"
                    ));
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

pub(crate) fn lock_index(root: &Path, op: &str) -> Result<IndexLock, String> {
    lock_index_within(root, INDEX_WAIT, op)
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
    pub fn try_select(prior: Option<&Value>) -> Result<Self, String> {
        let paths = home()?;
        let _guard = lock_index_within(&paths.state(), Duration::ZERO, "plots")?;
        Self::select(prior)
    }
    pub fn record(&self, ws: &Path) -> Result<(), String> {
        let root = home()?.state();
        let _guard = lock_index(&root, "publish")?;
        pinned(&self.release)?;
        publish(&root, ws, &self.release)
    }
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
) -> Result<(PathBuf, Option<Value>, String), String> {
    let dir = root.join("launch-refs");
    private(&dir)?;
    let key = reference(ws, dev, ino);
    let path = dir.join(&key);
    let index = lookup(root)?;
    let r: Value = state::load(&path).map_err(|_| "missing exact launch reference")?;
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
    Ok((path, index, key))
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
    let _guard = lock_index(&root, "forget")?;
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
    private(&dir)?;
    let prefix = format!("{}.", hash(ws.as_os_str().as_encoded_bytes()));
    let mut matched = None;
    for entry in fs::read_dir(&dir).map_err(|_| "unreadable launch references")? {
        let entry = entry.map_err(|_| "unreadable launch references")?;
        let name = entry.file_name();
        if !name.to_str().is_some_and(|n| n.starts_with(&prefix)) {
            continue;
        }
        let record: Value =
            state::load(&entry.path()).map_err(|_| "unreadable launch reference")?;
        if record["version"] == 1
            && record["workspace"] == json!(ws)
            && let (Some(dev), Some(ino)) = (record["dev"].as_u64(), record["ino"].as_u64())
            && matched.replace((dev, ino)).is_some()
        {
            return Err("ambiguous launch reference".into());
        }
    }
    let Some((dev, ino)) = matched else {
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

// The caller holds `IndexLock`. Any interrupted update leaves GC unable to delete.
fn release(root: &Path, ws: &Path, dev: u64, ino: u64) -> Result<(), String> {
    if !ws
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Err("workspace reappeared, preserve release".into());
    }
    let (path, index, key) = verify_entry(root, ws, dev, ino)?;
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
    let root = tempfile::tempdir().unwrap();
    let ws = root.path().join("worker");
    fs::create_dir(&ws).unwrap();
    let digest = Digest::try_from("b".repeat(64)).unwrap();
    publish(root.path(), &ws, &digest).unwrap();
    let index = root.path().join("launch-index.json");
    fs::remove_file(&index).unwrap();
    publish(root.path(), &ws, &digest).unwrap();
    let next = root.path().join("second");
    fs::create_dir(&next).unwrap();
    publish(root.path(), &next, &digest).unwrap();
    let m = next.metadata().unwrap();
    fs::remove_dir(&next).unwrap();
    release(root.path(), &next, m.dev(), m.ino()).unwrap();
    assert!(!index.exists());
    assert_eq!(
        root.path().join("launch-refs").read_dir().unwrap().count(),
        1
    );
}

#[test]
fn deletion_requires_absence_and_exact_reference() {
    let root = tempfile::tempdir().unwrap();
    let ws = root.path().join("worker");
    fs::create_dir(&ws).unwrap();
    let m = ws.metadata().unwrap();
    let first = Digest::try_from("b".repeat(64)).unwrap();
    publish(root.path(), &ws, &first).unwrap();
    assert!(release(root.path(), &ws, m.dev(), m.ino()).is_err());
    fs::remove_dir(&ws).unwrap();
    assert!(release(root.path(), &ws, m.dev(), m.ino() + 1).is_err());
    release(root.path(), &ws, m.dev(), m.ino()).unwrap();
    assert_eq!(
        root.path().join("launch-refs").read_dir().unwrap().count(),
        0
    );
    let snap: Value = state::load(&root.path().join("launch-index.json")).unwrap();
    assert_eq!(snap["refs"], json!({}));
}

#[test]
fn lock_index_waits_for_holder_times_out_with_holder_and_rejects_unsafe() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();

    // Transient holder releases within the wait window -> waiter succeeds.
    let held = lock_index_within(&root, Duration::from_secs(1), "remove").unwrap();
    let wait_root = root.clone();
    let waiter =
        std::thread::spawn(move || lock_index_within(&wait_root, Duration::from_secs(2), "launch"));
    std::thread::sleep(Duration::from_millis(150));
    drop(held);
    let acquired = waiter.join().unwrap().unwrap();
    drop(acquired);

    // Persistent holder times out with busy message naming a valid live holder.
    let held = lock_index_within(&root, Duration::from_secs(1), "workspace-remove").unwrap();
    let start = Instant::now();
    let err = lock_index_within(&root, Duration::from_millis(120), "launch")
        .err()
        .unwrap();
    assert!(start.elapsed() >= Duration::from_millis(100));
    assert!(
        err.starts_with("launch index busy:")
            && err.contains(&format!(
                "last recorded holder: pid={} workspace-remove",
                std::process::id()
            )),
        "{err}"
    );
    drop(held);

    // Unstructured or control-character holder text is omitted from busy errors.
    let lock_path = root.join("launch-index.lock");
    let raw_lock = Lock::acquire(&lock_path).unwrap();
    fs::write(
        &lock_path,
        format!("pid={} bad\x1b[2J\u{202e}op\n", std::process::id()),
    )
    .unwrap();
    let tainted_err = lock_index_within(&root, Duration::from_millis(60), "launch")
        .err()
        .unwrap();
    assert!(
        tainted_err.starts_with("launch index busy:")
            && !tainted_err.contains("last recorded holder")
            && !tainted_err.contains('\x1b')
            && !tainted_err.contains('\u{202e}'),
        "{tainted_err}"
    );
    drop(raw_lock);

    // Contended hard-linked lock file is classified immediately as unsafe, never busy.
    let held = lock_index_within(&root, Duration::from_secs(1), "remove").unwrap();
    let hard = root.join("launch-index.hardlink");
    fs::hard_link(&lock_path, &hard).unwrap();
    let start = Instant::now();
    let hard_err = lock_index_within(&root, Duration::from_secs(5), "launch")
        .err()
        .unwrap();
    assert!(hard_err.starts_with("launch index unsafe:"), "{hard_err}");
    assert!(start.elapsed() < Duration::from_millis(500));
    fs::remove_file(&hard).unwrap();
    drop(held);

    // Stale dead PID left in the lock file (e.g. after SIGKILL) is omitted from busy errors.
    let dead_pid = std::process::Command::new("sh")
        .args(["-c", "exit 0"])
        .spawn()
        .unwrap();
    let dead_id = dead_pid.id();
    let mut dead_child = dead_pid;
    let _ = dead_child.wait();
    let raw_lock = Lock::acquire(&lock_path).unwrap();
    fs::write(&lock_path, format!("pid={dead_id} crashed-op\n")).unwrap();
    let stale_err = lock_index_within(&root, Duration::from_millis(60), "launch")
        .err()
        .unwrap();
    assert!(
        stale_err.starts_with("launch index busy:") && !stale_err.contains("crashed-op"),
        "{stale_err}"
    );
    drop(raw_lock);

    // Unsafe symlink fails immediately with "launch index unsafe".
    fs::remove_file(&lock_path).unwrap();
    let target = root.join("elsewhere");
    fs::write(&target, b"").unwrap();
    symlink(&target, &lock_path).unwrap();
    let start = Instant::now();
    let unsafe_err = lock_index_within(&root, Duration::from_secs(5), "launch")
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
    let fifo_err = lock_index_within(&root, Duration::from_secs(5), "launch")
        .err()
        .unwrap();
    assert!(fifo_err.starts_with("launch index unsafe:"), "{fifo_err}");
    assert!(start.elapsed() < Duration::from_millis(500));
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
