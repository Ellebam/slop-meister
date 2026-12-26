#[path = "install/binary.rs"]
mod binary;

use slop_core::api::{paths::Paths, release::Digest};
use slop_testkit::api::{Sandbox, write_program};
use std::{fs, path::Path, process::Command};

use std::{
    io::{Read, Write},
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    process::Stdio,
};

fn put(path: impl AsRef<Path>, data: impl AsRef<[u8]>) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
    mode(path, 0o600);
}

fn mode(path: impl AsRef<Path>, bits: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
}

fn text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) {
    assert!(
        Command::new("cp")
            .arg("-R")
            .arg(from.as_ref())
            .arg(to.as_ref())
            .status()
            .unwrap()
            .success()
    );
}

struct Setup {
    _sandbox: Sandbox,
    root: PathBuf,
    home: PathBuf,
    cwd: PathBuf,
    slop: PathBuf,
}

impl Setup {
    fn new() -> Self {
        let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
        let root = sandbox.home().canonicalize().unwrap();
        let tools = root.join("clients");
        fs::create_dir(&tools).unwrap();
        for (name, result) in [
            ("glab", "Logged in to example.test"),
            ("gh", "ok"),
            ("az", "{}"),
            ("claude", r#"{"loggedIn":true}"#),
            ("agy", "ok"),
            ("rclone", "drive:"),
            ("tailscale", r#"{"BackendState":"Running"}"#),
        ] {
            let path = tools.join(name);
            write_program(&path, format!("#!/bin/sh\necho '{result}'\n"), 0o700);
        }
        let home = root.join("home");
        fs::create_dir(&home).unwrap();
        mode(&home, 0o700);
        let slop = std::env::var_os("SLOP_SETUP_BINARY")
            .map(PathBuf::from)
            .unwrap_or_else(|| binary::slop(&sandbox));
        Self {
            _sandbox: sandbox,
            root,
            home: home.clone(),
            cwd: home,
            slop,
        }
    }
    // An installed release has its own folder and is always called `slop`.
    fn release(&mut self) {
        self.cwd = self.root.join("release");
        fs::create_dir(&self.cwd).unwrap();
        let slop = self.cwd.join("slop");
        copy(&self.slop, &slop);
        self.slop = slop;
    }
    fn cmd(&self, program: impl AsRef<Path>) -> Command {
        let mut cmd = Command::new(program.as_ref());
        cmd.env_clear()
            .env(
                "PATH",
                format!("{}/clients:/usr/bin:/bin", self.root.display()),
            )
            .env("HOME", &self.home)
            .env("XDG_STATE_HOME", &self.home)
            .env("SLOPMEISTER_PRIVATE_PATTERNS", self.root.join("patterns"))
            .current_dir(&self.cwd);
        cmd
    }
    fn check(&self, args: &[&str], error: &str) -> String {
        let mut cmd = self.cmd(&self.slop);
        cmd.args(args);
        self.run(cmd, "", error)
    }
    fn run(&self, mut cmd: Command, input: &str, error: &str) -> String {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if !input.is_empty()
            && let Err(e) = child.stdin.take().unwrap().write_all(input.as_bytes())
        {
            // An expected refusal can close stdin before reading the request.
            assert!(
                !error.is_empty() && e.kind() == std::io::ErrorKind::BrokenPipe,
                "{cmd:?} {e}"
            );
        }
        let out = child.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains("SYNTHETIC_99"));
        assert_eq!(out.status.success(), error.is_empty(), "{cmd:?} {stderr}");
        assert!(stderr.contains(error), "{cmd:?} {stderr}");
        String::from_utf8(out.stdout).unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        self.check(args, "")
    }
    // A lean check proves the reviewed fence in bubblewrap, which only Linux has.
    // Elsewhere it must refuse rather than skip the proof.
    fn lean_check(&self) {
        if cfg!(target_os = "linux") {
            self.ok(&["check"]);
        } else {
            self.check(
                &["check"],
                "reviewed fence requires working bubblewrap isolation",
            );
        }
    }
    fn git(&self, args: &[&str]) -> String {
        let mut cmd = self.cmd("git");
        cmd.args([
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=test@example.test",
        ])
        .args(args);
        self.run(cmd, "", "").trim().to_owned()
    }
}

fn snapshot(root: &Path) -> std::collections::BTreeMap<PathBuf, (u32, Vec<u8>)> {
    let mut files = std::collections::BTreeMap::new();
    for entry in root.read_dir().unwrap() {
        let path = entry.unwrap().path();
        let meta = path.symlink_metadata().unwrap();
        let data = if meta.is_dir() {
            files.extend(snapshot(&path));
            vec![]
        } else {
            fs::read(&path).unwrap()
        };
        files.insert(path, (meta.permissions().mode(), data));
    }
    files
}

#[path = "setup/adopt.rs"]
mod adopt;
#[path = "setup/names.rs"]
mod names;
#[path = "setup/overlay.rs"]
mod overlay;
#[path = "setup/quality.rs"]
mod quality;
#[path = "setup/stored.rs"]
mod stored;

fn minimal() -> Setup {
    let mut t = Setup::new();
    t.cwd = t.root.join("work");
    copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/minimal-workspace"
        ),
        &t.cwd,
    );
    t.check(&["quality"], "private identifier patterns");
    put(t.root.join("patterns"), "SYNTHETIC_99\n");
    t.ok(&["render"]);
    t
}

#[path = "setup/bots.rs"]
mod bots;
#[path = "setup/history.rs"]
mod history;
