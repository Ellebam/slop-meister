use rustix::{
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    process::{Pid, Signal, kill_process_group},
};
use std::io::{self, ErrorKind, Read};
use std::os::{
    fd::AsFd,
    unix::process::{CommandExt, ExitStatusExt},
};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(5);
pub struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn nonblocking(pipe: &impl AsFd) -> io::Result<()> {
    fcntl_setfl(pipe, fcntl_getfl(pipe)? | OFlags::NONBLOCK)?;
    Ok(())
}

fn capture(pipe: &mut impl Read, bytes: &mut Vec<u8>, limit: usize) -> io::Result<Option<usize>> {
    let mut buffer = [0; 8192];
    match pipe.read(&mut buffer) {
        Ok(n) if n > limit - bytes.len() => Err(ErrorKind::FileTooLarge.into()),
        Ok(n) => {
            bytes.extend_from_slice(&buffer[..n]);
            Ok(Some(n))
        }
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Run argv directly with closed stdin. Each output stream has its own byte limit.
pub fn run(command: &mut Command, timeout: Duration, limit: usize) -> io::Result<Output> {
    let start = Instant::now();
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let group = Pid::from_child(&child);
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let mut result = Output {
        code: 124,
        stdout: vec![],
        stderr: vec![],
    };
    let status = (|| -> io::Result<_> {
        nonblocking(&stdout)?;
        nonblocking(&stderr)?;
        loop {
            let out = capture(&mut stdout, &mut result.stdout, limit)?;
            let err = capture(&mut stderr, &mut result.stderr, limit)?;
            // Keep the leader unreaped while a descendant can still hold a pipe open.
            if out == Some(0)
                && err == Some(0)
                && let Some(status) = child.try_wait()?
            {
                return Ok(Some(status));
            }
            if start.elapsed() >= timeout {
                return Ok(None);
            }
            if out.unwrap_or(0) == 0 && err.unwrap_or(0) == 0 {
                std::thread::sleep(POLL.min(timeout.saturating_sub(start.elapsed())));
            }
        }
    })();
    match status {
        Ok(Some(done)) => {
            result.code = done
                .code()
                .unwrap_or_else(|| 128 + done.signal().unwrap_or_default())
        }
        _ => {
            let killed = kill_process_group(group, Signal::KILL);
            if killed.is_err() {
                let _ = child.kill();
            }
            let done = child.wait()?;
            status?;
            // macOS may report EPERM while the leader is finishing a normal exit.
            if let Err(e) = killed
                && e != rustix::io::Errno::SRCH
                && !(cfg!(target_os = "macos")
                    && e == rustix::io::Errno::PERM
                    && done.code().is_some())
            {
                return Err(e.into());
            }
        }
    }
    Ok(result)
}
