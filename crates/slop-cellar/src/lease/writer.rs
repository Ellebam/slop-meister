// A transaction must keep its flock while a cancelled writer drains.
use crate::repo::{Error, Result};
use rustix::{
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid},
};
use slop_core::process::Output;
use std::{
    io::{self, ErrorKind, Read},
    os::{
        fd::AsFd,
        unix::process::{CommandExt, ExitStatusExt},
    },
    process::{Command, Stdio},
    sync::atomic::{AtomicI32, Ordering},
    time::{Duration, Instant},
};

static STOP: AtomicI32 = AtomicI32::new(0);
extern "C" fn cancel(n: i32) {
    STOP.store(n, Ordering::Relaxed)
}
unsafe extern "C" {
    fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
}

pub(crate) fn install() -> io::Result<()> {
    for sig in [Signal::HUP, Signal::INT, Signal::TERM] {
        // SAFETY: the CLI owns these dispositions until exit. The handler only stores an atomic.
        if unsafe { signal(sig.as_raw(), cancel) } == usize::MAX {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn read(pipe: &mut (impl Read + AsFd), dst: &mut Vec<u8>, max: usize) -> io::Result<usize> {
    let mut buf = [0; 16384];
    match pipe.read(&mut buf) {
        Ok(n) if n > max - dst.len() => Err(ErrorKind::FileTooLarge.into()),
        Ok(n) => {
            dst.extend_from_slice(&buf[..n]);
            Ok(n)
        }
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(0),
        Err(e) => Err(e),
    }
}
fn interruption(start: Instant, timeout: Duration) -> Result<()> {
    let signal = STOP.load(Ordering::Relaxed);
    if signal != 0 || start.elapsed() >= timeout {
        return Err(Error(
            if signal == 0 { 124 } else { 128 + signal as u8 },
            "interrupted, inspect partial writes".into(),
        ));
    }
    Ok(())
}
pub(crate) fn run(cmd: &mut Command, timeout: Duration, limit: usize) -> Result<Output> {
    let start = Instant::now();
    interruption(start, timeout)?;
    let mut child = cmd
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let pid = Pid::from_child(&child);
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let mut result = Output {
        code: 0,
        stdout: vec![],
        stderr: vec![],
    };
    // Keep the leader unreaped so the group ID cannot be reused during cleanup.
    let exited = || {
        waitid(
            WaitId::Pid(pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG,
        )
        .map(|s| s.is_some())
    };
    let status = (|| -> Result<()> {
        for fd in [out.as_fd(), err.as_fd()] {
            fcntl_setfl(
                fd,
                fcntl_getfl(fd).map_err(io::Error::from)? | OFlags::NONBLOCK,
            )
            .map_err(io::Error::from)?;
        }
        loop {
            interruption(start, timeout)?;
            let done = exited().map_err(io::Error::from)?;
            let n = read(&mut out, &mut result.stdout, limit)?
                + read(&mut err, &mut result.stderr, limit)?;
            if n == 0 {
                if done {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(3));
            }
        }
    })();
    if status.is_err() {
        let _ = kill_process_group(pid, Signal::TERM);
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end && matches!(exited(), Ok(false)) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let _ = kill_process_group(pid, Signal::KILL);
    let done = child.wait()?;
    status?;
    interruption(start, timeout)?;
    if let Some(signal) = done.signal() {
        return Err(Error(
            128 + signal as u8,
            "interrupted, inspect partial writes".into(),
        ));
    }
    result.code = done
        .code()
        .ok_or_else(|| io::Error::other("missing child status"))?;
    Ok(result)
}
