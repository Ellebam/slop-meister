mod adversarial;
pub mod api;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

pub struct Sandbox(tempfile::TempDir);

impl Sandbox {
    pub fn new(mock: &Path) -> io::Result<Self> {
        Self::with_mock(|_| mock.canonicalize())
    }

    fn with_mock(create: impl FnOnce(&Path) -> io::Result<std::path::PathBuf>) -> io::Result<Self> {
        // A launcher TMPDIR can exceed the Unix socket path limit.
        // Install refuses symlinked parents, and macOS /tmp links to /private/tmp.
        let root = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(Path::new("/tmp").canonicalize()?)?;
        for dir in ["bin", "config", "run", "state", "tmp"] {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(root.path().join(dir))?;
        }
        let target = create(root.path())?;
        for program in [
            "git",
            "gh",
            "ssh",
            "rclone",
            "docker",
            "tailscale",
            "op",
            "curl",
        ] {
            symlink(&target, root.path().join("bin").join(program))?;
        }
        Ok(Self(root))
    }

    pub fn home(&self) -> &Path {
        self.0.path()
    }

    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let home = self.home();
        let mut command = Command::new(program);
        command
            .current_dir(home)
            .env_clear()
            .env("HOME", home)
            .env("PATH", home.join("bin"))
            .env("TMPDIR", home.join("tmp"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_RUNTIME_DIR", home.join("run"))
            .env("XDG_STATE_HOME", home.join("state"));
        command
    }
}
