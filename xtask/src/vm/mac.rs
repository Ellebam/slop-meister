use super::ownership::{launched, owned, owner, record, request, system};
use crate::Result;
use rustix::process::{Flock, FlockOffsetType, FlockType, fcntl_getlk, getuid};
use serde_json::Value;
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

fn query(program: &str, args: &[&str]) -> Result<String> {
    let out = system(program).args(args).output()?;
    if !out.status.success() {
        return Err("cannot verify machine owner".into());
    }
    Ok(String::from_utf8(out.stdout)?)
}

fn runner(file: &File) -> Result<u32> {
    let lock = Flock {
        start: 0,
        length: 0,
        pid: None,
        typ: FlockType::ReadLock,
        offset_type: FlockOffsetType::Set,
    };
    Ok(fcntl_getlk(file, &lock)?
        .and_then(|l| l.pid)
        .ok_or("Tart machine is not running")?
        .as_raw_nonzero()
        .get()
        .try_into()?)
}

pub(super) fn login(name: &str) -> Result<()> {
    let uid = getuid().as_raw();
    let user = query(
        "/usr/bin/dscacheutil",
        &["-q", "user", "-a", "uid", &uid.to_string()],
    )?;
    let dirs: Vec<_> = user
        .lines()
        .filter_map(|s| s.strip_prefix("dir: "))
        .collect();
    let [dir] = dirs.as_slice() else {
        return Err("ambiguous account home".into());
    };
    let home = Path::new(dir);
    owned(home)?;
    let machine = home.join(".tart/vms").join(name);
    let born = owned(&machine)?.created()?;
    let path = machine.join("config.json");
    let file = record(&path)?;
    let config: Value = serde_json::from_reader(&file)?;
    if config["os"] != "darwin" {
        return Err("not a macOS guest".into());
    }
    let pid = runner(&file)?;
    let rows = query("/bin/ps", &["-axww", "-o", "pid=,ppid=,uid=,comm="])?;
    let (worker, tool) = owner(&rows, std::process::id(), pid, uid)?;
    let cwd = query(
        "/usr/sbin/lsof",
        &["-nP", "-a", "-p", &worker.to_string(), "-d", "cwd", "-Fn"],
    )?;
    let mut paths = cwd.lines().filter_map(|s| s.strip_prefix('n'));
    let ws = Path::new(paths.next().ok_or("missing worker directory")?);
    if paths.next().is_some() || born <= ws.metadata()?.created()? {
        return Err("machine must be newer than the calling workspace".into());
    }
    launched(home, ws, tool)?;
    let now = owned(&path)?;
    let original = file.metadata()?;
    if now.dev() != original.dev() || now.ino() != original.ino() || runner(&file)? != pid {
        return Err("machine changed".into());
    }
    if !request(home, name).status()?.success() {
        return Err("guest login failed".into());
    }
    Ok(())
}
