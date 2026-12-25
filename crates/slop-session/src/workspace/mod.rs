use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["workspace", "remove"],
        flags: &[("force", 0), ("self", 0), ("stop-only", 0)],
    },
    Command {
        path: &["workspace", "occupants"],
        flags: &[],
    },
    Command {
        path: &["workspace", "check"],
        flags: &[("verify-only", 0)],
    },
    Command {
        path: &["workspace", "forget"],
        flags: &[],
    },
];

use serde_json::{Value, json};
use slop_spine::ship::output;
use std::path::Path;
use std::process::Command as Process;

pub(crate) fn hash(bytes: &[u8]) -> String {
    slop_core::api::hex::sha256(bytes)
}

fn exited(pid: u32) -> bool {
    i32::try_from(pid)
        .ok()
        .filter(|&raw| raw > 0)
        .and_then(rustix::process::Pid::from_raw)
        .is_some_and(|target| {
            matches!(
                rustix::process::test_kill_process(target),
                Err(rustix::io::Errno::SRCH)
            )
        })
}

pub(crate) fn signature_if_present(pid: u32) -> Result<Option<String>, String> {
    if exited(pid) {
        return Ok(None);
    }
    let mut cmd = Process::new("ps");
    cmd.args(["-ww", "-p", &pid.to_string(), "-o", "stat=,lstart=,comm="]);
    const PS_OUTPUT_LIMIT: usize = 1024 * 1024;
    let out = slop_core::api::process::run(
        &mut cmd,
        std::time::Duration::from_secs(90),
        PS_OUTPUT_LIMIT,
    )
    .map_err(|e| {
        if e.kind() == std::io::ErrorKind::FileTooLarge {
            format!("cannot run ps: output exceeded {PS_OUTPUT_LIMIT} bytes")
        } else {
            format!("cannot run ps: {e}")
        }
    })?;
    if out.code != 0 {
        if out.code == 1 && exited(pid) {
            return Ok(None);
        }
        return Err(format!("ps failed ({})", out.code));
    }
    let text = String::from_utf8(out.stdout).map_err(|_| "invalid command output from ps")?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return if exited(pid) {
            Ok(None)
        } else {
            Err("invalid process signature".into())
        };
    }
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let state = parts.next().unwrap_or_default();
    if state.starts_with('Z') {
        return Ok(None);
    }
    let identity = parts.next().map(str::trim).unwrap_or_default();
    if identity.is_empty() {
        return if exited(pid) {
            Ok(None)
        } else {
            Err("invalid process signature".into())
        };
    }
    Ok(Some(identity.into()))
}

pub(crate) fn signature(pid: u32) -> Result<String, String> {
    signature_if_present(pid)?.ok_or_else(|| "process exited".into())
}

// `agy` starts itself once more for a moment to look for an update. Only that exact start is no worker.
// A failed read, another place of the option or a path with a space counts as a worker.
fn is_agy_updater(pid: u32) -> bool {
    let args = output(Process::new("ps").args(["-ww", "-p", &pid.to_string(), "-o", "args="]));
    args.is_ok_and(|line| {
        let mut words = line.split_whitespace();
        words
            .next()
            .is_some_and(|program| program.rsplit('/').next() == Some("agy"))
            && words.next() == Some("--bg-updater")
    })
}

// The OpenCode window starts its own server in the same folder and takes it along when it ends. Only the window counts.
// A server without such a window or a failed read counts as a worker.
fn is_opencode_server(pid: u32, windows: &[Value]) -> bool {
    let row = output(Process::new("ps").args(["-ww", "-p", &pid.to_string(), "-o", "ppid=,args="]));
    row.is_ok_and(|line| {
        let Some((parent, args)) = line.trim_start().split_once(' ') else {
            return false;
        };
        let parent = parent.parse::<u32>().ok();
        // The path of the program can hold a space. The first place that ends like the name is the program.
        let args = args.trim_start();
        let args = args
            .strip_prefix("opencode ")
            .or_else(|| Some(args.split_once("/opencode ")?.1));
        args.is_some_and(|args| args.split_whitespace().take(2).eq(["serve", "--stdio"]))
            && windows
                .iter()
                .any(|w| w["command"] == "opencode" && w["pid"] == json!(parent))
    })
}

pub(super) fn collect_occupants(ws: &Path, rows: &str) -> Result<Vec<Value>, String> {
    let mut pid = 0;
    let mut name = "";
    let mut found = Vec::new();
    for line in rows.lines() {
        if let Some(id) = line.strip_prefix('p') {
            pid = id.parse().map_err(|_| "invalid process list")?;
            name = "";
        }
        if let Some(cmd) = line.strip_prefix('c') {
            name = cmd;
        }
        if let Some(cwd) = line.strip_prefix('n')
            // Linux adds this mark when the folder of a running process is gone.
            && Path::new(cwd.strip_suffix(" (deleted)").unwrap_or(cwd)).starts_with(ws)
            && pid != std::process::id()
            && matches!(name, "codex" | "claude" | "agy" | "opencode")
            && !(name == "agy" && is_agy_updater(pid))
            && let Some(sig) = signature_if_present(pid)?
        {
            found.push(json!({"pid":pid,"command":name,"cwd":cwd,"signature":sig,"inside":true}));
        }
    }
    let windows = found.clone();
    found.retain(|row| {
        row["command"] != "opencode"
            || !row["pid"]
                .as_u64()
                .and_then(|pid| pid.try_into().ok())
                .is_some_and(|pid| is_opencode_server(pid, &windows))
    });
    Ok(found)
}

pub(crate) fn occupants_rows() -> Result<String, String> {
    output(Process::new("lsof").args([
        "-nP",
        "-d",
        "cwd",
        "-a",
        "-u",
        &rustix::process::getuid().as_raw().to_string(),
        "-Fpcn",
    ]))
}

pub(crate) fn occupants_in(ws: &Path, rows: &str) -> Result<Vec<Value>, String> {
    let ws = ws.canonicalize().map_err(|_| "missing workspace")?;
    if !ws.is_dir() {
        return Err("not a workspace".into());
    }
    collect_occupants(&ws, rows)
}

pub(crate) fn occupants(ws: &Path) -> Result<Vec<Value>, String> {
    let ws = ws.canonicalize().map_err(|_| "missing workspace")?;
    if !ws.is_dir() {
        return Err("not a workspace".into());
    }
    collect_occupants(&ws, &occupants_rows()?)
}

mod check;
pub(crate) use check::*;

#[test]
fn legacy_snapshot_rejects_replaced_modules_and_changed_permissions() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().canonicalize().unwrap();
    let dir = ws.join(".slopmeister-config");
    let snapshot = dir.join("snapshot");
    fs::create_dir_all(&snapshot).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    for native in REQUIRED {
        fs::create_dir_all(ws.join(native)).unwrap();
    }
    let manifest = json!({"worker.py":hash(b"payload")}).to_string();
    fs::write(snapshot.join("manifest.json"), &manifest).unwrap();
    fs::write(snapshot.join("worker.py"), "payload").unwrap();
    fs::write(dir.join("config-install.py"), "helper").unwrap();
    fs::write(ws.join("AGENTS.md"), "rules").unwrap();
    let state = json!({"version":3,"worktree":ws,"directory":true,"plot":"sample","grants":[],"commit":"deny","shipping":"deny","roots":ROOTS,
        "files":files(&ws,&ROOTS).unwrap(),"helper_sha256":hash(b"helper"),"snapshot_sha256":hash(manifest.as_bytes())});
    slop_core::api::state::save(&dir.join("state.json"), &state).unwrap();
    verify(&ws).unwrap();
    fs::write(snapshot.join("worker.py"), "changed").unwrap();
    assert!(verify(&ws).is_err());
    fs::write(snapshot.join("worker.py"), "payload").unwrap();
    fs::set_permissions(ws.join("AGENTS.md"), fs::Permissions::from_mode(0o400)).unwrap();
    assert!(verify(&ws).is_err());
}
mod actions;
mod notes;
pub mod payload;
mod permissions;
mod reload;
mod roles;
mod shipping;
pub(crate) use shipping::{allow_shipping, allowed, plot_shipping};
#[cfg(test)]
mod both_names;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) use reload::{reload, same_acceptance, upgrade};
mod remove;
pub(crate) use remove::{clear, forget, remains, remove, take_back, undo, unused};

mod retire;
pub(crate) use retire::{calling, retire};
