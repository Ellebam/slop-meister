use slop_core::{Command, config::Config, paths::Paths, process};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const COMMANDS: &[Command] = &[Command {
    path: &["cellar", "init"],
    flags: &[("from-bundle", 1)],
}];

#[derive(Debug)]
pub(crate) struct Error(pub u8, pub String);
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self(
            if e.kind() == io::ErrorKind::WouldBlock {
                75
            } else {
                1
            },
            e.to_string(),
        )
    }
}
pub(crate) type Result<T> = std::result::Result<T, Error>;
pub(crate) fn fail(msg: &str) -> Error {
    Error(1, msg.into())
}
pub(crate) fn usage() -> Error {
    Error(2, "invalid mainframe arguments".into())
}
pub(crate) fn reserved(name: &std::ffi::OsStr) -> bool {
    name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case(".gitmodules")
}

pub(crate) struct Repo {
    pub root: PathBuf,
    pub dir: PathBuf,
    pub timeout: Duration,
    pub config: Config,
    pub state: PathBuf,
    pub host: PathBuf,
    pub mode: String,
    pub index: Option<PathBuf>,
}
impl Repo {
    pub fn load(paths: &Paths) -> Result<Self> {
        let cell = env::var("SLOP_CELLAR").ok();
        let config = Config::load(paths, cell.as_deref().map(|v| ("SLOP_CELLAR", v)))?;
        let path = |key| config.get(key).and_then(|v| v.as_str()).map(PathBuf::from);
        let mode = match config.get("cellar.sync") {
            None => "git",
            Some(v) => match v.as_str() {
                Some(m @ ("git" | "drive" | "none")) => m,
                _ => return Err(fail("invalid cellar.sync")),
            },
        };
        Ok(Self {
            root: path("paths.cellar").ok_or_else(usage)?,
            dir: path("paths.cellar_git").unwrap_or(paths.data().join("cellar.git")),
            timeout: Duration::from_secs(300),
            mode: mode.into(),
            config,
            state: paths.state(),
            host: paths.config().with_file_name("slopmeister").join("host"),
            index: None,
        })
    }
    pub fn command(&self) -> std::process::Command {
        let mut c = std::process::Command::new("git");
        for (key, _) in env::vars_os() {
            let name = key.to_string_lossy();
            if name.starts_with("GIT_")
                && !name.starts_with("GIT_AUTHOR_")
                && !name.starts_with("GIT_COMMITTER_")
                || name.starts_with("PYTHON")
                || matches!(name.as_ref(), "ENV" | "BASH_ENV")
            {
                c.env_remove(key);
            }
        }
        c.current_dir(&self.root)
            .env("GIT_LITERAL_PATHSPECS", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_PAGER", "cat")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .args([
                "-c",
                "gc.auto=0",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.symlinks=false",
                "--git-dir",
            ])
            .arg(&self.dir)
            .arg("--work-tree")
            .arg(&self.root);
        if let Some(index) = &self.index {
            c.env("GIT_INDEX_FILE", index);
        }
        c
    }
    pub fn output(&self, args: &[&str]) -> Result<process::Output> {
        crate::lease::run(self.command().args(args), self.timeout, 32 * 1024 * 1024)
    }
    pub fn git(&self, args: &[&str]) -> Result<String> {
        let output = self.output(args)?;
        if output.code != 0 {
            return Err(fail(&format!("git {} failed", args[0])));
        }
        String::from_utf8(output.stdout).map_err(|_| fail("invalid Git output"))
    }
    pub fn head(&self) -> Result<String> {
        Ok(self
            .git(&["rev-parse", "--verify", "HEAD"])?
            .trim()
            .to_owned())
    }
    pub fn safe_tree(&self, id: &str) -> Result<()> {
        for row in self.git(&["ls-tree", "-rz", id])?.split_terminator('\0') {
            let (meta, path) = row.split_once('\t').ok_or_else(usage)?;
            if !meta.starts_with("100") || path.split('/').any(|p| reserved(p.as_ref())) {
                return Err(fail("unsafe tree entry"));
            }
        }
        Ok(())
    }
    fn check_root(&self) -> Result<()> {
        // Existing Python bare repositories do not have a configured worktree.
        let configured = self.output(&["config", "--local", "--get", "core.worktree"])?;
        if configured.code == 1 {
            return Ok(());
        }
        let value = String::from_utf8(configured.stdout).map_err(|_| usage())?;
        if configured.code != 0
            || Path::new(value.trim_end_matches('\n')).canonicalize()?
                != self.root.canonicalize()?
        {
            return Err(fail("Git directory belongs to another mainframe"));
        }
        Ok(())
    }
    fn init(&mut self, bundle: Option<&str>) -> Result<String> {
        if self.dir.symlink_metadata().is_ok() || self.root.join(".git").symlink_metadata().is_ok()
        {
            return Err(fail("repository already exists"));
        }
        fs::create_dir_all(&self.root)?;
        let empty = self.root.read_dir()?.next().is_none();
        if bundle.is_some() && !empty {
            return Err(fail("restore needs an empty folder"));
        }
        if !empty && !self.root.join("_system").symlink_metadata()?.is_dir() {
            return Err(fail("missing _system"));
        }
        let parent = self.dir.parent().ok_or_else(usage)?;
        fs::create_dir_all(parent)?;
        let stage = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir_in(parent)?;
        let target = std::mem::replace(&mut self.dir, stage.path().to_owned());
        let _lease = crate::lease::lock(&self.dir)?;
        self.git(&["init", "-q", "-b", "main"])?;
        fs::write(self.dir.join("info/exclude"), include_bytes!("exclude"))?;
        if let Some(file) = bundle {
            let file = Path::new(file);
            if !file.symlink_metadata()?.is_file() {
                return Err(fail("invalid bundle"));
            }
            let file = file.canonicalize()?;
            let name = file.to_str().ok_or_else(usage)?;
            self.git(&["bundle", "verify", name])?;
            self.git(&[
                "fetch",
                "-q",
                "--update-head-ok",
                name,
                "refs/heads/*:refs/heads/*",
            ])?;
            self.safe_tree("HEAD")?;
            if self.git(&["cat-file", "-t", "HEAD:_system"])?.trim() != "tree" {
                return Err(fail("bundle lacks _system"));
            }
            self.git(&["read-tree", "-m", "-u", "HEAD"])?;
        } else {
            if empty {
                fs::create_dir(self.root.join("_system"))?;
                fs::write(self.root.join("_system/README.md"), "# Mainframe\n")?;
            }
            self.git(&["add", "-A"])?;
            self.safe_tree(self.git(&["write-tree"])?.trim())?;
            self.git(&["commit", "-qm", &format!("Vault baseline {}", date("+%F")?)])?;
        }
        fs::rename(stage.path(), target)?;
        Ok("mainframe ready\n".into())
    }
}
pub(crate) fn date(format: &str) -> Result<String> {
    let day = process::run(
        std::process::Command::new("date").arg(format),
        Duration::from_secs(5),
        64,
    )?;
    if day.code != 0 {
        return Err(fail("date failed"));
    }
    Ok(String::from_utf8_lossy(&day.stdout).trim().into())
}
fn resolved(path: &Path) -> io::Result<PathBuf> {
    if path.try_exists()? {
        return path.canonicalize();
    }
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    Ok(resolved(parent)?.join(path.file_name().ok_or(io::ErrorKind::InvalidInput)?))
}
pub(crate) fn dispatch(cmd: &str, args: &[&str]) -> Result<String> {
    let paths = Paths::new(Path::new(&env::var_os("HOME").ok_or_else(usage)?))?;
    let mut r = Repo::load(&paths)?;
    let saved = r.root.clone();
    let settings = paths.config_shown();
    let mut bundle = None;
    if cmd == "init" {
        let rest = if let ["--from-bundle", file, rest @ ..] = args {
            bundle = Some(*file);
            rest
        } else {
            args
        };
        match rest {
            [folder] if !folder.starts_with('-') => r.root = std::path::absolute(folder)?,
            [] => {}
            _ => return Err(usage()),
        }
    }
    let scheduled = cmd == "sweep" && args == ["--kind", "scheduled"];
    if scheduled && r.root.join("_system").read_dir().is_err() {
        return Ok("skipped: no access\n".into());
    }
    let root = resolved(&r.root)?;
    let dir = resolved(&r.dir)?;
    if dir.starts_with(&root) || root.starts_with(&dir) || r.dir.is_symlink() {
        return Err(fail("Git directory must be separate"));
    }
    // These two create the folder themselves.
    if cmd != "init" && cmd != "drive-sync" && !root.try_exists()? {
        return Err(fail(&format!(
            "no vault at {}, set paths.cellar in {settings}/config.toml",
            r.root.display()
        )));
    }
    crate::lint::tell_copies(&r.root);
    match (cmd, args) {
        ("init", _) => {
            crate::lease::install()?;
            let ready = r.init(bundle)?;
            if resolved(&saved)? == resolved(&r.root)? {
                return Ok(ready);
            }
            return Ok(format!(
                "{ready}Now set paths.cellar to {} in {settings}/config.toml. The other commands use {}\n",
                r.root.display(),
                saved.display()
            ));
        }
        ("status", [] | ["--porcelain"] | ["--", ..] | ["--porcelain", "--", ..]) => {
            return r.git(&[&["status"][..], args].concat());
        }
        ("questions", _) => return crate::questions::run(&r, args),
        ("lint", _) => return crate::lint::run(&r, args),
        ("log", []) => return r.git(&["log", "--oneline"]),
        ("log", ["--", names @ ..] | names)
            if args[0] == "--" || !names.iter().any(|n| n.starts_with('-')) =>
        {
            crate::commit::validate(&r, names)?;
            let rows = r.git(&[&["log", "--oneline", "--"][..], names].concat())?;
            return if rows.is_empty() {
                Err(fail("no commit has this note"))
            } else {
                Ok(rows)
            };
        }
        ("adopt", ["--", names @ ..]) if r.mode != "drive" => {
            crate::commit::validate(&r, names)?;
            let text = "nothing to adopt without `cellar.sync = \"drive\"`, so leave and report another session's change";
            return if r
                .git(&[&["status", "--porcelain"][..], args].concat())?
                .is_empty()
            {
                Ok(format!("{text}\n"))
            } else {
                Err(fail(text))
            };
        }
        _ => {}
    }
    crate::lease::install()?;
    let resync = cmd == "drive-sync" && args == ["--resync"] && r.mode == "drive";
    // The first download precedes init. Once history exists, use its writer lock.
    if resync && !r.dir.try_exists()? {
        return crate::drive::run(&r, true);
    }
    if scheduled {
        r.timeout = Duration::from_secs(900);
    }
    let _lease = match crate::lease::lock(&r.dir) {
        Err(e) if scheduled && e.kind() == io::ErrorKind::WouldBlock => {
            return Ok("skipped: busy\n".into());
        }
        other => other?,
    };
    r.check_root()?;
    match (cmd, args) {
        ("todos", _) => crate::todos::run(&r, args),
        ("drive-sync", [] | ["--resync"]) if r.mode == "drive" => crate::drive::run(&r, resync),
        ("adopt", ["--", names @ ..]) if r.mode == "drive" => crate::adopt::run(&mut r, names),
        ("commit", [msg, "--", names @ ..]) => crate::commit::named(&mut r, msg, names),
        ("sweep", []) | ("sweep", ["--kind", "scheduled"]) => crate::sweep::run(&mut r, scheduled),
        ("sync", []) if r.mode == "git" => crate::sync::run(&r),
        _ => Err(usage()),
    }
}
