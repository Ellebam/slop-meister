mod adversarial;
pub mod api;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Output, Stdio};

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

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
