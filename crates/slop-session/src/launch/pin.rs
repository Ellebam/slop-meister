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
    let key = hash(ws.as_os_str().as_encoded_bytes());
    let path = dir.join(format!("{key}.{}.{}.json", m.dev(), m.ino()));
    let record = json!({"version":1,"workspace":ws,"dev":m.dev(),"ino":m.ino(),"release":digest});
    match state::load::<Value>(&path) {
        Ok(old) if old == record => Ok(()),
        Ok(_) => Err("workspace pinned to a different release".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            state::save(&path, &record).map_err(|_| "failed to publish launch reference".into())
        }
        Err(_) => Err("unreadable launch reference".into()),
    }
}

// Retain the release until the reference collector can account for every live inode.
pub(crate) fn removed(ws: &Path, _dev: u64, _ino: u64) -> Result<(), String> {
    if ws
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        Ok(())
    } else {
        Err("workspace reappeared, preserve release".into())
    }
}
