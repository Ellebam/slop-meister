mod adversarial;
pub mod api;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Waits until the server at `socket` takes connections. Its file is there a moment earlier.
pub fn wait_for_socket(socket: &Path, limit: Duration, mut running: impl FnMut() -> bool) {
    let start = Instant::now();
    while let Err(e) = UnixStream::connect(socket) {
        let early = [io::ErrorKind::NotFound, io::ErrorKind::ConnectionRefused];
        assert!(early.contains(&e.kind()), "cannot connect: {e}");
        assert!(running(), "server exited before it took connections");
        assert!(start.elapsed() < limit, "no server at the socket: {e}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs a command that reads `input`. Only a refused command may leave some of it unread.
pub fn run_with_input(command: &mut Command, input: impl AsRef<[u8]>) -> Output {
    let input = input.as_ref();
    let (reader, mut writer) = io::pipe().unwrap();
    // This second read end shows afterwards what the command did not take.
    let mut unread = reader.try_clone().unwrap();
    let child = command
        .stdin(reader)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("{command:?} {e}"));
    std::thread::scope(|scope| {
        scope.spawn(move || writer.write_all(input).unwrap());
        let out = child.wait_with_output().unwrap();
        let mut left = vec![];
        unread.read_to_end(&mut left).unwrap();
        assert!(
            !out.status.success() || left.is_empty(),
            "{command:?} left {} bytes of its input, {out:?}",
            left.len()
        );
        out
    })
}

/// The text to send with these `slop` arguments. The other commands of the session tests do not read it.
pub fn text_for<'a>(args: &[&str], text: &'a str) -> &'a str {
    let without = [
        "--preflight",
        "--issue",
        "--note",
        "--reload",
        "--confirm",
        "--abandon",
        "--resume",
    ];
    let starts = args.starts_with(&["launch"]) || args.starts_with(&["slot", "up"]);
    if starts && !args.iter().any(|a| without.contains(a)) || args.contains(&"--self") {
        text
    } else {
        ""
    }
}

/// Writes a program that a test starts. A child process writes it, because a process that another
/// thread starts meanwhile would inherit the open file and the start would fail as "Text file busy".
pub fn write_program(path: &Path, bytes: impl AsRef<[u8]>, mode: u32) {
    let script = r#"cat > "$1" && chmod "$2" "$1""#;
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", script, "sh"])
        .arg(path)
        .arg(format!("{mode:o}"));
    let out = run_with_input(&mut command, bytes);
    assert!(out.status.success(), "{out:?}");
}

const HOME: &str = "slopt-";
/// The file in a test home that holds the name of its folder.
const MARK: &str = ".slopt-home";

/// A private folder directly in `SLOP_TEST_ROOT` or `/tmp`, because a launcher TMPDIR can exceed the
/// Unix socket path limit. A killed test cannot remove its folder, so the next test does. The lock
/// on the folder ends with the test process and tells whether it still runs.
pub struct TestHome {
    // Fields drop in this order, so the folder goes while its lock still holds.
    dir: tempfile::TempDir,
    _lock: fs::File,
}

impl TestHome {
    pub fn new() -> io::Result<Self> {
        // Install refuses symlinked parents, and macOS /tmp links to /private/tmp.
        let root = std::env::var_os("SLOP_TEST_ROOT").unwrap_or_else(|| "/tmp".into());
        let root = Path::new(&root).canonicalize()?;
        let dir = tempfile::Builder::new()
            .prefix(HOME)
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(&root)?;
        let lock = fs::File::open(dir.path())?;
        // No other test takes a folder without a mark, so the lock comes first.
        lock.try_lock()?;
        let name = dir.path().file_name().unwrap_or_default();
        fs::write(dir.path().join(MARK), name.as_encoded_bytes())?;
        sweep(&root, lock.metadata()?.uid())?;
        Ok(Self { dir, _lock: lock })
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

fn same(path: &Path, file: &fs::File) -> bool {
    let id = |m: fs::Metadata| (m.dev(), m.ino());
    path.symlink_metadata().map(id).ok() == file.metadata().map(id).ok()
}

/// Removes the test homes of this user whose test has ended. A folder that no test made has no mark
/// with its own name, so it stays.
fn sweep(root: &Path, uid: u32) -> io::Result<()> {
    for entry in root.read_dir()?.flatten() {
        let path = entry.path();
        if !entry.file_name().to_string_lossy().starts_with(HOME)
            || !path
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir() && m.uid() == uid)
            // A link or a pipe is no mark.
            || !path
                .join(MARK)
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
            || !fs::read(path.join(MARK))
                .is_ok_and(|name| name == entry.file_name().as_encoded_bytes())
        {
            continue;
        }
        if let Ok(file) = fs::File::open(&path)
            && file.try_lock().is_ok()
            && same(&path, &file)
        {
            // What cannot go now stays for a later test.
            let _ = fs::remove_dir_all(&path);
        }
    }
    Ok(())
}

pub struct Sandbox(TestHome);

impl Sandbox {
    pub fn new(mock: &Path) -> io::Result<Self> {
        Self::with_mock(|_| mock.canonicalize())
    }

    fn with_mock(create: impl FnOnce(&Path) -> io::Result<std::path::PathBuf>) -> io::Result<Self> {
        let root = TestHome::new()?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn the_sweep_takes_only_marked_folders() {
        let root = tempfile::tempdir().unwrap();
        let folder = |name: &str, mark: Option<&str>| {
            let dir = root.path().join(name);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("file"), "work").unwrap();
            if let Some(mark) = mark {
                fs::write(dir.join(MARK), mark).unwrap();
            }
            dir
        };
        let ended = folder("slopt-ended", Some("slopt-ended"));
        let running = folder("slopt-running", Some("slopt-running"));
        let lock = fs::File::open(&running).unwrap();
        lock.try_lock().unwrap();
        let foreign = folder("slopt-foreign", None);
        // A person saved a test home under a new name, and its mark went along.
        let copy = folder("slopt-copy", Some("slopt-ended"));
        let linked = folder("slopt-linked", None);
        fs::write(root.path().join("name"), "slopt-linked").unwrap();
        symlink(root.path().join("name"), linked.join(MARK)).unwrap();
        sweep(root.path(), root.path().metadata().unwrap().uid()).unwrap();
        assert!(!ended.exists());
        for kept in [running, foreign, copy, linked] {
            assert!(kept.join("file").exists(), "{}", kept.display());
        }
    }

    #[test]
    fn new_program_starts_while_other_threads_start_processes() {
        let dir = tempfile::tempdir().unwrap();
        let done = AtomicBool::new(false);
        let failed: Vec<_> = std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        Command::new("/bin/sh").args(["-c", ":"]).status().unwrap();
                    }
                });
            }
            // Its own thread, so that a panic here still ends the two loops.
            let starts = scope.spawn(|| {
                (0..300)
                    .filter_map(|n| {
                        let program = dir.path().join(n.to_string());
                        write_program(&program, "#!/bin/sh\n", 0o700);
                        Command::new(program).status().err()
                    })
                    .collect()
            });
            let failed = starts.join();
            done.store(true, Ordering::Relaxed);
            failed.unwrap()
        });
        assert!(
            failed.is_empty(),
            "{} of 300: {:?}",
            failed.len(),
            failed.first()
        );
    }

    #[test]
    fn only_a_refused_command_may_leave_its_input() {
        // The short text fits into the pipe, the long one does not.
        for input in [vec![b'x'; 10], vec![b'x'; 1024 * 1024]] {
            let run = |script| run_with_input(Command::new("/bin/sh").args(["-c", script]), &input);
            assert_eq!(run("exit 3").status.code(), Some(3));
            assert_eq!(
                run("wc -c").stdout.trim_ascii(),
                input.len().to_string().as_bytes()
            );
            assert!(std::panic::catch_unwind(|| run("exit 0")).is_err());
        }
    }
}
