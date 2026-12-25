use crate::workspace::{absent, hash, home, pinned, private};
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
}

impl Pin {
    pub fn select(prior: Option<&Value>) -> Result<Self, String> {
        let paths = home()?;
        ensure(&paths.state())?;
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
    /// Keep the installed releases until a state names this one. The caller holds the launch lock
    /// already, so the order is the roster, the launch lock and then the releases.
    pub fn hold(&self, saved: bool) -> Result<Lock, String> {
        let guard = Lock::releases(&home()?.data(), true)
            .map_err(|e| crate::repository::sanitize(&e.to_string()))?;
        if saved {
            self::saved(&self.release)?;
        } else {
            pinned(&self.release).map_err(|e| {
                format!("{e}. An update can have removed it. Run the same command again")
            })?;
        }
        Ok(guard)
    }

    /// Say that this workspace exists. The caller writes its state afterwards. `hooks` are the
    /// releases whose Codex hook can be trusted already, for a launch that deletes the old state.
    pub fn record(&self, ws: &Path, hooks: &[Value]) -> Result<(), String> {
        let root = home()?.state();
        let m = ws.symlink_metadata().map_err(|_| "missing workspace")?;
        if !m.is_dir()
            || ws.canonicalize().ok().as_deref() != Some(ws)
            || m.uid() != rustix::process::getuid().as_raw()
        {
            return Err("unsafe workspace reference".into());
        }
        ensure(&root.join("launch-refs"))?;
        let path = reference(&root, ws, m.dev(), m.ino());
        let mut record = json!({"version":1,"workspace":ws,"dev":m.dev(),"ino":m.ino()});
        // Only `state.json` names the release. A reference of an older program has a copy, and the
        // automatic restart can still run that program. It compares the copy with the state and
        // refuses any other key, so the copy stays correct and a finished launch leaves no `hooks`.
        // A restored folder has another identity but the same state. A new workspace has no state yet.
        let known = references(ws)?;
        let copied =
            |old: &PathBuf| state::load::<Value>(old).is_ok_and(|old| old.get("release").is_some());
        if crate::workspace::location(ws).is_ok_and(|dir| dir.join("state.json").exists())
            && known.iter().any(copied)
        {
            record["release"] = json!(self.release);
        }
        if !hooks.is_empty() {
            record["hooks"] = json!(hooks);
        }
        state::save(&path, &record).map_err(|_| "cannot save the launch reference")?;
        for old in known.iter().filter(|old| **old != path) {
            drop_file(old)?;
        }
        // An older program removes releases only by this file, and it would miss this workspace.
        drop_file(&root.join("launch-index.json"))
    }
}

/// The program of the release that a workspace has saved.
pub(super) fn saved(release: &Digest) -> Result<PathBuf, String> {
    pinned(release).map_err(|e| {
        format!("{e}. The saved release is gone or changed. Restart with --redispatch --upgrade")
    })
}

fn drop_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("cannot remove a launch record: {e}"))
        }
        _ => Ok(()),
    }
}

fn reference(root: &Path, ws: &Path, dev: u64, ino: u64) -> PathBuf {
    let key = hash(ws.as_os_str().as_encoded_bytes());
    root.join(format!("launch-refs/{key}.{dev}.{ino}.json"))
}

/// The launch references of this workspace path.
pub(crate) fn references(ws: &Path) -> Result<Vec<PathBuf>, String> {
    let dir = home()?.state().join("launch-refs");
    if absent(&dir) {
        return Ok(vec![]);
    }
    private(&dir)?;
    let prefix = format!("{}.", hash(ws.as_os_str().as_encoded_bytes()));
    let mut found = vec![];
    for entry in fs::read_dir(&dir).map_err(|_| "unreadable launch references")? {
        let entry = entry.map_err(|_| "unreadable launch references")?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(&prefix))
        {
            found.push(entry.path());
        }
    }
    Ok(found)
}

/// The releases that `record` kept for a launch that stopped before it saved its state. A reference
/// that cannot be read gives none, and then Codex trusts nothing new.
pub(super) fn hooks(ws: &Path) -> Vec<Value> {
    let mut found = vec![];
    for path in references(ws).unwrap_or_default() {
        if let Ok(mut row) = state::load::<Value>(&path)
            && row["workspace"] == json!(ws)
            && let Value::Array(hooks) = row["hooks"].take()
        {
            found.extend(hooks);
        }
    }
    found
}

/// Whether a launch made the folder with this identity, or any folder at this path.
pub(crate) fn launched(ws: &Path, id: Option<(u64, u64)>) -> Result<bool, String> {
    let found = references(ws)?;
    Ok(match id {
        Some((dev, ino)) => found.contains(&reference(&home()?.state(), ws, dev, ino)),
        None => !found.is_empty(),
    })
}

/// Launched workspaces with the same name in other repositories.
pub(crate) fn namesakes(ws: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = state::workspaces(&home()?.state())
        .map_err(|e| crate::repository::sanitize(&e.to_string()))?;
    found.retain(|other| other != ws && other.file_name() == ws.file_name());
    Ok(found.into_iter().collect())
}

/// Another existing workspace with this name. A damaged record names no workspace, so it stops no launch.
/// The folder of a companion has the name of its repository and no launcher files.
pub(super) fn holder(ws: &Path) -> Result<Option<PathBuf>, String> {
    let rows = state::records(&home()?.state())
        .map_err(|e| crate::repository::sanitize(&e.to_string()))?;
    Ok(rows.into_iter().flatten().find(|other| {
        other != ws
            && other.file_name() == ws.file_name()
            && !other
                .parent()
                .is_some_and(|dir| dir.ends_with(crate::repository::STORAGE))
            && !absent(other)
    }))
}

/// The records of the workers that started in this workspace.
pub(crate) fn workers(ws: &Path) -> Result<Vec<PathBuf>, String> {
    let launch = home()?.state().join("launch");
    if absent(&launch) {
        return Ok(vec![]);
    }
    private(&launch)?;
    let id = launch.join(hash(ws.as_os_str().as_encoded_bytes()));
    let mut found = vec![id.with_extension("json"), id.with_extension("stopped")];
    found.retain(|path| !absent(path));
    Ok(found)
}

/// Drop the records of a workspace that is gone.
pub(crate) fn retire(ws: &Path) -> Result<(), String> {
    dismiss(ws)?;
    references(ws)?.iter().try_for_each(|path| drop_file(path))
}

/// Drop the worker records of a workspace that is gone, but not its launch references.
pub(crate) fn dismiss(ws: &Path) -> Result<(), String> {
    if !absent(ws) {
        return Err("workspace exists, preserve its launch reference".into());
    }
    for path in workers(ws)? {
        match state::load::<Value>(&path) {
            Ok(record) if record["workspace"] == json!(ws) && record["version"] == 1 => {
                drop_file(&path)?;
            }
            _ => return Err("worker identity changed".into()),
        }
    }
    Ok(())
}
