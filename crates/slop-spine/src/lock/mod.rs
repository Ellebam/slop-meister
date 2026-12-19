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
    pub ship_target: Target,
    pub roots: Vec<String>,
    pub baseline: String,
    #[serde(default)]
    pub directory: bool,
    #[serde(default)]
    pub proof_runs: Vec<String>,
}
pub struct Session {
    pub(crate) guided_claude: bool,
    pub(crate) companions: Vec<Self>,
    pub dir: PathBuf,
    pub launch: Launch,
    pub settings: Resolved,
    _lock: Lock,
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
impl Session {
    // Board pickup must compare the same combined subject as review replacement.
    pub fn open(repo: &Path) -> Result<Self> {
        let s = Self::local(repo, false)?;
        if s.launch.session.is_some() {
            return Err("use the primary workspace for review pickup".into());
        }
        Ok(crate::review::members::Group::open(s)?.primary)
    }
    pub(crate) fn local(repo: &Path, guided: bool) -> Result<Self> {
        let repo = repo.canonicalize().map_err(|e| e.to_string())?;
        if repo != std::env::current_dir().map_err(|e| e.to_string())? {
            return Err("operate from the session workspace".into());
        }
        Self::discover(&repo, "spine.guard", guided)
    }
    pub(crate) fn related(path: &Path, guard_name: &str) -> Result<Self> {
        Self::discover(path, guard_name, false)
    }
    pub(crate) fn discover(path: &Path, guard_name: &str, guided: bool) -> Result<Self> {
        let repo = path.canonicalize().map_err(|e| e.to_string())?;
        if repo != path {
            return Err("noncanonical workspace".into());
        }
        // The support tool pin is inside the Git directory we are looking up.
        let mut cmd = if guided {
            crate::review::review_git(&repo)?
        } else {
            crate::ship::child(&repo, "git")?
        };
        let git = crate::ship::output(cmd.args(["rev-parse", "--absolute-git-dir"]))?;
        let dir = Path::new(&git).join("slopmeister-config");
        let meta = dir
            .symlink_metadata()
            .map_err(|_| "missing session state")?;
        if !meta.is_dir()
            || meta.mode() & 0o077 != 0
            || meta.uid() != rustix::process::getuid().as_raw()
        {
            return Err("unsafe session directory".into());
        }
        let guard = Lock::acquire(&dir.join(guard_name)).map_err(|_| "session busy or unsafe")?;
        let launch: Launch =
            state::load(&dir.join("state.json")).map_err(|_| "invalid session state")?;
        if launch.worktree != repo
            || launch.directory
            || !crate::valid_id(&launch.task)
            || launch.run.is_empty()
        {
            return Err("foreign workspace or task".into());
        }
        let text = read(&dir.join("spine.lock.toml"), true)?;
        if digest(&text) != launch.spine_digest {
            return Err("profile digest changed".into());
        }
        let settings: Resolved = toml::from_str(&text).map_err(|_| "invalid pinned profile")?;
        Ok(Self {
            guided_claude: guided
                && settings
                    .roles
                    .get("support")
                    .is_some_and(|r| r.tool == "claude"),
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
    pub(crate) fn git_command(&self, root: &Path) -> Result<std::process::Command> {
        if self.guided_claude {
            crate::review::review_git(root)
        } else {
            crate::ship::child(root, "git")
        }
    }
    pub fn git(&self, args: &[&str]) -> Result<String> {
        crate::ship::output(self.git_command(self.repo())?.args(args))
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
