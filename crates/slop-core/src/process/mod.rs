use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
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

const MAX_EXIT_BACKOFF: Duration = Duration::from_millis(2);
pub struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn nonblocking(pipe: &impl AsFd) -> io::Result<()> {
    fcntl_setfl(pipe, fcntl_getfl(pipe)? | OFlags::NONBLOCK)?;
    Ok(())
}

/// Drain all immediately available bytes from a non-blocking pipe.
/// Returns `Ok(true)` once EOF is reached, `Ok(false)` on `WouldBlock`.
fn drain(pipe: &mut impl Read, bytes: &mut Vec<u8>, limit: usize) -> io::Result<bool> {
    let mut buffer = [0u8; 8192];
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => return Ok(true),
            Ok(n) if n > limit - bytes.len() => return Err(ErrorKind::FileTooLarge.into()),
            Ok(n) => bytes.extend_from_slice(&buffer[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(false),
            Err(e) => return Err(e),
        }
    }
}

/// `Ok(false)` means the time is over. `Ok(true)` can come with nothing ready, so never block after it.
pub fn poll_fds(fds: &mut [PollFd<'_>], start: Instant, timeout: Duration) -> io::Result<bool> {
    loop {
        let Some(rem) = timeout.checked_sub(start.elapsed()) else {
            return Ok(false);
        };
        if rem.is_zero() {
            return Ok(false);
        }
        let ts = Timespec {
            tv_sec: rem.as_secs().min(i64::MAX as u64) as _,
            tv_nsec: rem.subsec_nanos() as _,
        };
        match poll(fds, Some(&ts)) {
            Ok(_) => return Ok(true),
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
        }
    }
}

/// Run argv directly with closed stdin. Each output stream has its own byte limit.
pub fn run(command: &mut Command, timeout: Duration, limit: usize) -> io::Result<Output> {
    run_group(command, timeout, limit, |_| Ok(()))
}

/// `run` that also tells the process group of the command when it has started. An error there ends it.
pub fn run_group(
    command: &mut Command,
    timeout: Duration,
    limit: usize,
    started: impl FnOnce(Pid) -> io::Result<()>,
) -> io::Result<Output> {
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
        started(group)?;
        nonblocking(&stdout)?;
        nonblocking(&stderr)?;
        let mut out_eof = false;
        let mut err_eof = false;
        let mut exit_wait = Duration::from_micros(100);
        loop {
            if !out_eof {
                out_eof = drain(&mut stdout, &mut result.stdout, limit)?;
            }
            if !err_eof {
                err_eof = drain(&mut stderr, &mut result.stderr, limit)?;
            }
            // Keep the leader unreaped while a descendant can still hold a pipe open.
            if out_eof && err_eof {
                if let Some(status) = child.try_wait()? {
                    return Ok(Some(status));
                }
                let Some(rem) = timeout.checked_sub(start.elapsed()) else {
                    return Ok(None);
                };
                if rem.is_zero() {
                    return Ok(None);
                }
                std::thread::sleep(exit_wait.min(rem));
                exit_wait = (exit_wait * 2).min(MAX_EXIT_BACKOFF);
                continue;
            }
            let ready = match (out_eof, err_eof) {
                (false, false) => poll_fds(
                    &mut [
                        PollFd::new(&stdout, PollFlags::IN),
                        PollFd::new(&stderr, PollFlags::IN),
                    ],
                    start,
                    timeout,
                )?,
                (false, true) => {
                    poll_fds(&mut [PollFd::new(&stdout, PollFlags::IN)], start, timeout)?
                }
                (true, false) => {
                    poll_fds(&mut [PollFd::new(&stderr, PollFlags::IN)], start, timeout)?
                }
                (true, true) => unreachable!(),
            };
            if !ready {
                return Ok(None);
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
            let fallback = killed.is_err() && child.kill().is_ok();
            child.wait()?;
            status?;
            // macOS may report EPERM for a group with only an unreaped leader.
            if let Err(e) = killed
                && e != rustix::io::Errno::SRCH
                && !(cfg!(target_os = "macos") && e == rustix::io::Errno::PERM && fallback)
            {
                return Err(e.into());
            }
        }
    }
    Ok(result)
}

#[test]
fn a_command_whose_start_cannot_be_recorded_is_ended() {
    let (mut group, start) = (None, Instant::now());
    let full = |pid| {
        group = Some(pid);
        Err(io::Error::other("disk full"))
    };
    let limit = Duration::from_secs(60);
    let out = run_group(Command::new("sleep").arg("60"), limit, 1024, full);
    assert_eq!(out.err().unwrap().to_string(), "disk full");
    assert!(start.elapsed() < limit / 2);
    assert!(rustix::process::test_kill_process_group(group.unwrap()).is_err());
}
