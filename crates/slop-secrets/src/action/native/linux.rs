use super::{
    DENIED, PEER_DISCONNECTED, PEER_FAILED, PEER_INVALID_PID, PEER_NOT_SOCKET,
    PEER_PERMISSION_DENIED, Result,
};
use rustix::fs::{self as rfs, inotify};
use std::{fs, os::unix::fs::MetadataExt, path::PathBuf};

pub(super) fn peer() -> Result<i32> {
    let cred =
        rustix::net::sockopt::socket_peercred(std::io::stdin()).map_err(|err| match err {
            rustix::io::Errno::BADF | rustix::io::Errno::NOTSOCK => PEER_NOT_SOCKET,
            rustix::io::Errno::NOTCONN | rustix::io::Errno::CONNRESET | rustix::io::Errno::PIPE => {
                PEER_DISCONNECTED
            }
            rustix::io::Errno::PERM | rustix::io::Errno::ACCESS => PEER_PERMISSION_DENIED,
            _ => PEER_FAILED,
        })?;
    let pid = cred.pid.as_raw_nonzero().get();
    if pid <= 0 {
        return Err(PEER_INVALID_PID);
    }
    Ok(pid)
}
pub(super) fn process(pid: i32) -> Result<(PathBuf, Vec<String>)> {
    let root = PathBuf::from(format!("/proc/{pid}"));
    let exe = fs::read_link(root.join("exe")).map_err(|_| DENIED)?;
    let args = fs::read_to_string(root.join("cmdline")).map_err(|_| DENIED)?;
    if args.len() > 65536 || !args.ends_with('\0') {
        return Err(DENIED);
    }
    Ok((exe, args.split_terminator('\0').map(String::from).collect()))
}
pub(super) struct Channel(Option<fs::File>);
impl Channel {
    pub fn bind(pid: i32, codex: bool) -> Result<Self> {
        if fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or_default()
            == 0
        {
            return Err(DENIED);
        }
        if !codex {
            return (peer().map_err(|_| DENIED)? == pid)
                .then_some(Self(None))
                .ok_or(DENIED);
        }
        let own = fs::metadata("/proc/self/fd/0").map_err(|_| DENIED)?;
        if own.mode() & 0o170000 != 0o010000 {
            return Err(DENIED);
        }
        let root = PathBuf::from(format!("/proc/{pid}"));
        let mut owned = false;
        for entry in fs::read_dir(root.join("fd")).map_err(|_| DENIED)?.flatten() {
            if let Ok(other) = fs::metadata(entry.path())
                && (own.dev(), own.ino()) == (other.dev(), other.ino())
            {
                let flags = fs::read_to_string(root.join("fdinfo").join(entry.file_name()))
                    .map_err(|_| DENIED)?;
                owned |= flags
                    .lines()
                    .find_map(|s| s.strip_prefix("flags:"))
                    .and_then(|s| u32::from_str_radix(s.trim(), 8).ok())
                    .is_some_and(|v| v & 3 != 0);
            }
        }
        if !owned {
            return Err(DENIED);
        }
        let watch = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC)
            .map_err(|_| DENIED)?;
        inotify::add_watch(&watch, "/proc/self/fd/0", inotify::WatchFlags::OPEN)
            .map_err(|_| DENIED)?;
        rfs::fchmod(std::io::stdin(), rfs::Mode::empty()).map_err(|_| DENIED)?;
        Ok(Self(Some(watch.into())))
    }
    pub fn valid(&self) -> bool {
        self.0
            .as_ref()
            .is_none_or(|f| rustix::io::read(f, &mut [0u8; 4096]) == Err(rustix::io::Errno::AGAIN))
    }
}
