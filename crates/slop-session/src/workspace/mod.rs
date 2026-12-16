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
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn signature(pid: u32) -> Result<String, String> {
    output(Process::new("ps").args(["-ww", "-p", &pid.to_string(), "-o", "lstart=,comm="]))
        .map(|s| s.trim().into())
}

pub(crate) fn occupants(ws: &Path) -> Result<Vec<Value>, String> {
    let ws = ws.canonicalize().map_err(|_| "missing workspace")?;
    if !ws.is_dir() {
        return Err("not a workspace".into());
    }
    let rows = output(Process::new("lsof").args([
        "-nP",
        "-d",
        "cwd",
        "-a",
        "-u",
        &rustix::process::getuid().as_raw().to_string(),
        "-Fpcn",
    ]))?;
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
            && Path::new(cwd).starts_with(&ws)
            && pid != std::process::id()
            && matches!(name, "codex" | "claude" | "agy" | "opencode")
        {
            found.push(json!({"pid":pid,"command":name,"cwd":cwd,"signature":signature(pid)?,"inside":true}));
        }
    }
    Ok(found)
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
pub mod payload;
mod permissions;
mod reload;
mod roles;
#[cfg(test)]
mod tests;
pub(crate) use reload::reload;
mod remove;
pub(crate) use remove::{forget, remove};

mod retire;
pub(crate) use retire::retire;
