use super::{
    DENIED, PEER_DISCONNECTED, PEER_FAILED, PEER_INVALID_PID, PEER_NOT_SOCKET,
    PEER_PERMISSION_DENIED, Result,
};
use std::{ffi::c_void, path::PathBuf};

#[link(name = "proc")]
unsafe extern "C" {
    fn proc_pidpath(pid: i32, buf: *mut u8, size: u32) -> i32;
    fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buf: *mut u8, size: i32) -> i32;
    fn proc_pidfdinfo(pid: i32, fd: i32, flavor: i32, buf: *mut u8, size: i32) -> i32;
    fn sysctl(
        mib: *mut i32,
        len: u32,
        old: *mut u8,
        size: *mut usize,
        new: *mut c_void,
        count: usize,
    ) -> i32;
    fn getsockopt(fd: i32, level: i32, key: i32, buf: *mut i32, size: *mut u32) -> i32;
}
pub(super) fn peer() -> Result<i32> {
    let mut pid = 0;
    let mut size = 4;
    // LOCAL_PEERPID returns one pid_t for the connected Unix socket.
    if unsafe { getsockopt(0, 0, 2, &mut pid, &mut size) } != 0 {
        return Err(match std::io::Error::last_os_error().raw_os_error() {
            // Darwin sys/errno.h: EBADF=9, ENOTSOCK=38, EINVAL=22, EPIPE=32, ECONNRESET=54, ENOTCONN=57, EPERM=1, EACCES=13.
            Some(9 | 38) => PEER_NOT_SOCKET,
            Some(22 | 32 | 54 | 57) => PEER_DISCONNECTED,
            Some(1 | 13) => PEER_PERMISSION_DENIED,
            _ => PEER_FAILED,
        });
    }
    if size != 4 || pid <= 0 {
        return Err(PEER_INVALID_PID);
    }
    Ok(pid)
}
pub(super) fn process(pid: i32) -> Result<(PathBuf, Vec<String>)> {
    const MAX_ARGMAX: i32 = 16 * 1024 * 1024;
    let mut path = [0u8; 4096];
    let n = unsafe { proc_pidpath(pid, path.as_mut_ptr(), path.len() as u32) };
    if n <= 0 || n as usize >= path.len() {
        return Err(DENIED);
    }
    // Size the KERN_PROCARGS2 buffer from CTL_KERN / KERN_ARGMAX instead of a fixed 64 KiB cap.
    let mut argmax: i32 = 0;
    let mut argmax_len = std::mem::size_of::<i32>();
    let mut argmax_mib = [1, 8];
    if unsafe {
        sysctl(
            argmax_mib.as_mut_ptr(),
            2,
            std::ptr::from_mut(&mut argmax).cast::<u8>(),
            &mut argmax_len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || argmax_len != std::mem::size_of::<i32>()
        || !(4..=MAX_ARGMAX).contains(&argmax)
    {
        return Err(DENIED);
    }
    let mut buf = vec![0u8; argmax as usize];
    let mut len = buf.len();
    let mut mib = [1, 49, pid];
    // KERN_PROCARGS2 begins with argc and the executable, then NUL-separated argv and env.
    if unsafe {
        sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || len < 4
        || len > buf.len()
    {
        return Err(DENIED);
    }
    let count = u32::from_ne_bytes(buf[..4].try_into().unwrap()) as usize;
    let args = buf[4..len]
        .split(|b| *b == 0)
        .skip(1)
        .skip_while(|v| v.is_empty())
        .take(count)
        .map(|s| String::from_utf8(s.to_vec()).map_err(|_| DENIED))
        .collect::<Result<Vec<_>>>()?;
    if args.len() != count {
        return Err(DENIED);
    }
    Ok((
        PathBuf::from(std::str::from_utf8(&path[..n as usize]).map_err(|_| DENIED)?),
        args,
    ))
}

pub(super) struct Channel;
impl Channel {
    pub fn bind(pid: i32, codex: bool) -> Result<Self> {
        let (kind, flavor, size, peer_offset) = if codex {
            (6, 6, 184, 168)
        } else {
            (2, 3, 792, 264)
        };
        let mut info = [0u8; 792];
        // proc_pidfdinfo exposes the peer handle of this pipe or socket in the Darwin ABI.
        if unsafe {
            proc_pidfdinfo(
                std::process::id() as i32,
                0,
                flavor,
                info.as_mut_ptr(),
                size,
            )
        } != size
        {
            return Err(DENIED);
        }
        if !codex && i32::from_ne_bytes(info[256..260].try_into().unwrap()) != 3 {
            return Err(DENIED);
        }
        let other = u64::from_ne_bytes(info[peer_offset..peer_offset + 8].try_into().unwrap());
        let mut fds = [0u8; 65536];
        let n = unsafe { proc_pidinfo(pid, 1, 0, fds.as_mut_ptr(), fds.len() as i32) };
        if other == 0 || n <= 0 || n as usize > fds.len() {
            return Err(DENIED);
        }
        for chunk in fds[..n as usize].as_chunks::<8>().0 {
            let fd = i32::from_ne_bytes(chunk[..4].try_into().unwrap());
            if i32::from_ne_bytes(chunk[4..].try_into().unwrap()) == kind
                && unsafe { proc_pidfdinfo(pid, fd, flavor, info.as_mut_ptr(), size) } == size
                && u64::from_ne_bytes(info[160..168].try_into().unwrap()) == other
            {
                return Ok(Self);
            }
        }
        Err(DENIED)
    }
    pub fn valid(&self) -> bool {
        true
    }
}
