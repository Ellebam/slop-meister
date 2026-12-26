use crate::{Result, digest, profile::Resolved, read};
use serde::{Deserialize, Serialize};
use slop_core::api::{lock::Lock, release::Digest, state};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Deserialize, Serialize, Debug)]
pub struct Target {
    pub branch: String,
    pub push: Option<String>,
    pub remote: String,
}
#[derive(Deserialize, Serialize, Debug)]
pub struct Launch {
    pub allocation: Option<String>,
    pub session: Option<PathBuf>,
    pub repositories: Option<Vec<serde_json::Value>>,
    pub task: String,
    pub run: String,
    pub environment: String,
    pub worktree: PathBuf,
    pub release: Digest,
    pub spine_digest: String,
    pub commit: String,
    pub shipping: String,
    #[serde(default)]
    pub shipping_order: Option<serde_json::Value>,
    #[serde(default)]
    pub ship_target: Option<Target>,
    pub roots: Vec<String>,
    #[serde(default)]
    pub baseline: Option<String>,
    #[serde(default)]
    pub directory: bool,
    #[serde(default)]
    pub proof_runs: Vec<String>,
    #[serde(default)]
    pub repins: Vec<serde_json::Value>,
}
pub struct Session {
    pub(crate) companions: Vec<Self>,
    pub dir: PathBuf,
    pub launch: Launch,
    pub settings: Resolved,
    _lock: Option<Lock>,
}
pub fn digest_of(settings: &Resolved) -> Result<String> {
    let bytes = toml::to_string(settings).map_err(|e| e.to_string())?;
    Ok(digest(bytes))
}
pub fn pin(dir: &Path, settings: &Resolved) -> Result<String> {
    let bytes = toml::to_string(settings).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    tmp.write_all(bytes.as_bytes()).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist_noclobber(dir.join("spine.lock.toml"))
        .map_err(|e| e.to_string())?;
    Ok(digest(bytes))
}
/// Atomically replace an existing regular `spine.lock.toml` during an explicit `--repin`.
pub fn replace(dir: &Path, settings: &Resolved) -> Result<String> {
    let target = dir.join("spine.lock.toml");
    if !target
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.uid() == rustix::process::getuid().as_raw())
    {
        return Err("missing or unsafe pinned profile".into());
    }
    let bytes = toml::to_string(settings).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    tmp.write_all(bytes.as_bytes()).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(&target).map_err(|e| e.to_string())?;
    Ok(digest(bytes))
}
pub fn guard(path: &Path) -> Result<Lock> {
    Lock::acquire(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::WouldBlock => {
            "a review, gate or delivery of this session is still running, repeat this command when it has ended".into()
        }
        _ => format!("cannot lock {}: {e}", path.display()),
    })
}

fn workspace(repo: &Path) -> Result<PathBuf> {
    let repo = repo.canonicalize().map_err(|e| e.to_string())?;
    if repo != std::env::current_dir().map_err(|e| e.to_string())? {
        return Err("operate from the session workspace".into());
    }
    Ok(repo)
}

impl Session {
    pub(crate) fn local(repo: &Path) -> Result<Self> {
        Self::related(&workspace(repo)?, "spine.guard")
    }
    /// For a command that only reads, so it answers while a gate, review or delivery runs. Each
    /// record is replaced whole and the state names the digest of the profile, so a mixed pair
    /// fails here. Then the lock decides, because a re-pin holds it.
    pub(crate) fn reading(repo: &Path) -> Result<Self> {
        let repo = workspace(repo)?;
        Self::open(&repo, |dir| {
            Lock::check(&dir.join("spine.guard")).map_err(|e| e.to_string())?;
            Ok(None)
        })
        .or_else(|_| Self::related(&repo, "spine.guard"))
    }
    pub(crate) fn related(path: &Path, guard_name: &str) -> Result<Self> {
        Self::open(path, |dir| guard(&dir.join(guard_name)).map(Some))
    }
    fn open(path: &Path, lock: impl Fn(&Path) -> Result<Option<Lock>>) -> Result<Self> {
        let repo = path.canonicalize().map_err(|e| e.to_string())?;
        if repo != path {
            return Err("noncanonical workspace".into());
        }
        let is_dir = repo
            .join(".git")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        let dir = if is_dir {
            repo.join(".slopmeister-config")
        } else {
            let git = crate::ship::git(&repo, &["rev-parse", "--absolute-git-dir"])?;
            Path::new(&git).join("slopmeister-config")
        };
        let meta = dir
            .symlink_metadata()
            .map_err(|_| "missing session state")?;
        if !meta.is_dir()
            || meta.mode() & 0o077 != 0
            || meta.uid() != rustix::process::getuid().as_raw()
        {
            return Err("unsafe session directory".into());
        }
        let guard = lock(&dir)?;
        let launch: Launch =
            state::load(&dir.join("state.json")).map_err(|_| "invalid session state")?;
        if !is_dir && (launch.ship_target.is_none() || launch.baseline.is_none()) {
            return Err("invalid session state".into());
        }
        if launch.worktree != repo
            || launch.directory != is_dir
            || !crate::valid_id(&launch.task)
            || launch.run.is_empty()
        {
            return Err("foreign workspace or task".into());
        }
        let text = read(&dir.join("spine.lock.toml"), true)?;
        if digest(&text) != launch.spine_digest {
            return Err("profile digest changed".into());
        }
        let settings = toml::from_str(&text).map_err(|_| "invalid pinned profile")?;
        Ok(Self {
            companions: Vec::new(),
            dir,
            launch,
            settings,
            _lock: guard,
        })
    }
    pub fn repo(&self) -> &Path {
        &self.launch.worktree
    }
    pub(crate) fn label(&self) -> &str {
        self.repo()
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace")
    }
    pub fn git(&self, args: &[&str]) -> Result<String> {
        if self.launch.directory {
            return Err("directory session has no Git repository".into());
        }
        use crate::ship;
        ship::output_with_limit(
            ship::git_command(self.repo())?.args(args),
            ship::GIT_OUTPUT_LIMIT,
        )
    }
    pub fn load<T: serde::de::DeserializeOwned>(&self, file: &str) -> Result<T> {
        state::load(&self.dir.join(file)).map_err(|_| format!("missing or invalid {file}"))
    }
    pub fn save(&self, file: &str, data: &impl Serialize) -> Result<()> {
        state::save(&self.dir.join(file), data).map_err(|_| format!("cannot save {file}"))
    }
    pub fn binding(&self) -> String {
        digest(format!(
            "{}\0{}\0{}\0{}\0{}",
            self.launch.task,
            self.launch.run,
            self.repo().display(),
            self.launch.environment,
            self.launch.spine_digest
        ))
    }
}

#[test]
fn a_running_command_is_not_reported_as_a_file_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spine.guard");
    let held = guard(&path).unwrap();
    let busy = guard(&path).err().unwrap();
    assert!(
        busy.contains("review, gate or delivery") && busy.contains("still running"),
        "{busy}"
    );
    drop(held);
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
    let unsafe_file = guard(&path).err().unwrap();
    assert!(
        unsafe_file.contains("spine.guard") && !unsafe_file.contains("running"),
        "{unsafe_file}"
    );
}
