use crate::workspace;
use slop_core::api::process;
use std::{collections::BTreeMap, path::Path, process::Command, time::Duration};
fn ps(args: &[&str]) -> Result<String, String> {
    let out = process::run(
        Command::new("/bin/ps").args(args),
        Duration::from_secs(8),
        4 << 20,
    )
    .map_err(|_| "process inventory unavailable")?;
    if out.code != 0 {
        return Err("process unavailable".into());
    }
    String::from_utf8(out.stdout).map_err(|_| "invalid process list".into())
}
pub(super) fn arguments(pid: u32, sig: &str) -> Option<String> {
    let args = ps(&["-ww", "-p", &pid.to_string(), "-o", "args="]).ok()?;
    (workspace::signature(pid).ok()? == sig).then(|| args.trim().to_owned())
}
/// The arguments of all processes, read with one `ps`.
pub(super) struct Arguments {
    args: BTreeMap<u32, String>,
    after: BTreeMap<u32, String>,
}
impl Arguments {
    pub(super) fn read() -> Self {
        let rows = ps(&["-ww", "-axo", "pid=,args="]).unwrap_or_default();
        let args = rows
            .lines()
            .filter_map(|row| {
                let (pid, args) = row.trim().split_once(char::is_whitespace)?;
                Some((pid.parse().ok()?, args.trim().to_owned()))
            })
            .collect();
        // Read after the arguments, because a process number can be used again.
        let after = workspace::signatures().unwrap_or_default();
        Self { args, after }
    }
    pub(super) fn of(&self, pid: u32, sig: &str) -> Option<String> {
        match self.args.get(&pid) {
            Some(args) if self.after.get(&pid).is_some_and(|s| s == sig) => Some(args.clone()),
            _ => arguments(pid, sig),
        }
    }
}
pub(super) fn table() -> Result<BTreeMap<u32, (u32, String)>, String> {
    let mut out = BTreeMap::new();
    for row in ps(&["-axo", "pid=,ppid=,comm="])?.lines() {
        let mut fields = row.split_whitespace();
        let mut number = || {
            fields
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .ok_or("invalid process row")
        };
        let pid = number()?;
        let parent = number()?;
        let executable = fields.collect::<Vec<_>>().join(" ");
        let name = Path::new(executable.trim_matches(['(', ')']))
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        out.insert(pid, (parent, name.into()));
    }
    Ok(out)
}

pub(crate) fn idle(ws: &Path, tool: &str) -> Result<&'static str, String> {
    if tool != "claude" {
        return Ok("unsupported-tool");
    }
    let table = table()?;
    let agents = workspace::occupants(ws)?;
    let matches = agents
        .iter()
        .filter(|p| p["command"] == tool && p["cwd"] == ws.to_string_lossy().as_ref())
        .collect::<Vec<_>>();
    let [agent] = matches.as_slice() else {
        return Ok("unknown-agent");
    };
    let root = agent["pid"].as_u64().ok_or("missing pid")? as u32;
    if table.get(&root).is_none_or(|(_, name)| name != tool) {
        return Ok("unknown-agent");
    }
    let mut pending = vec![root];
    while let Some(parent) = pending.pop() {
        for (pid, (ppid, name)) in &table {
            if *ppid == parent {
                if name != "caffeinate" {
                    return Ok("running-command");
                }
                pending.push(*pid)
            }
        }
    }
    Ok("restart")
}

use super::{Identity, stripped};
pub(super) fn ancestor(i: &Identity) -> Result<Option<(u32, String)>, String> {
    let parents = table()?;
    let mut pid = std::process::id();
    for _ in 0..4 {
        let Some((next, _)) = parents.get(&pid) else {
            break;
        };
        pid = *next;
        if pid <= 1 {
            break;
        }
        if parents.get(&pid).is_none_or(|(_, exe)| exe != "claude") {
            continue;
        }
        let Some(p) = workspace::occupants(&i.workspace)?.into_iter().find(|p| {
            p["pid"] == pid
                && p["command"] == "claude"
                && p["cwd"] == serde_json::json!(i.workspace)
        }) else {
            continue;
        };
        let sig = p["signature"].as_str().ok_or("missing process signature")?;
        if arguments(pid, sig).is_some_and(|args| stripped(&args, &i.workspace, &i.session_id)) {
            return Ok(Some((pid, sig.into())));
        }
    }
    Ok(None)
}
pub(super) fn terminate(i: &Identity, pid: u32, sig: &str) -> Result<(), String> {
    use rustix::process::{Pid, Signal, kill_process};
    let target =
        Pid::from_raw(i32::try_from(pid).map_err(|_| "invalid pid")?).ok_or("missing pid")?;
    for signal in [Signal::TERM, Signal::KILL] {
        if Identity::read(&i.workspace).as_ref() != Ok(i)
            || ancestor(i)?
                .as_ref()
                .is_none_or(|(p, s)| *p != pid || s != sig)
            || workspace::signature(pid).as_deref() != Ok(sig)
        {
            return Ok(());
        }
        kill_process(target, signal).map_err(|_| "resume stop unconfirmed")?;
        for _ in 0..25 {
            std::thread::sleep(Duration::from_millis(200));
            if workspace::signature(pid).as_deref() != Ok(sig) {
                return Ok(());
            }
        }
    }
    Err("process stop unconfirmed".into())
}

#[test]
fn a_reused_process_number_gives_no_wrong_arguments() {
    let mut child = Command::new("/bin/sleep").arg("31").spawn().unwrap();
    let pid = child.id();
    let sig = workspace::signature(pid).unwrap();
    let read = Arguments::read();
    let found = read.of(pid, &sig);
    // The number belonged to another process when the caller read its signature.
    let earlier = read.of(pid, "Mon Jan  1 00:00:00 2024 claude");
    // The number went to this process after its arguments were read.
    let args = BTreeMap::from([(pid, "claude --resume old".to_owned())]);
    let after = BTreeMap::from([(pid, "another process".to_owned())]);
    let changed = Arguments { args, after }.of(pid, &sig);
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(found.as_deref(), Some("/bin/sleep 31"));
    assert_eq!(earlier, None);
    assert_eq!(changed.as_deref(), Some("/bin/sleep 31"));
}
