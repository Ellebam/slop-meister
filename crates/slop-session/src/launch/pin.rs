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

use crate::workspace::{hash, home, pinned, private};
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, release::Digest, state};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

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
    _guard: Lock,
}

impl Pin {
    pub fn select(prior: Option<&Value>) -> Result<Self, String> {
        let paths = home()?;
        ensure(&paths.state())?;
        let guard = Lock::acquire(&paths.state().join("launch-index.lock"))
            .map_err(|_| "launch index busy or unsafe")?;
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
            _guard: guard,
        })
    }
    pub fn record(&self, ws: &Path) -> Result<(), String> {
        publish(&home()?.state(), ws, &self.release)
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

// The caller holds launch-index.lock across all members. A mismatch makes GC fail closed.
pub(crate) fn repin(ws: &Path, old: &Value, next: &Value) -> Result<(), String> {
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

pub(crate) fn removed(ws: &Path, dev: u64, ino: u64) -> Result<(), String> {
    release(&home()?.state(), ws, dev, ino)
}

// The caller still holds launch-index.lock. Any interrupted update leaves GC unable to delete.
fn release(root: &Path, ws: &Path, dev: u64, ino: u64) -> Result<(), String> {
    if !ws
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Err("workspace reappeared, preserve release".into());
    }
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
