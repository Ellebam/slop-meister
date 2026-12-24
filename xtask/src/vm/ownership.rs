use crate::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

pub(super) fn system(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    command
}

pub(super) fn request(home: &Path, name: &str) -> Command {
    let mut command = system("/opt/homebrew/bin/tart");
    command.env("HOME", home).current_dir(home).args([
        "exec",
        name,
        "/bin/zsh",
        "-lc",
        "exec gh auth login --hostname github.com --git-protocol https --web",
    ]);
    command
}

pub(super) fn owner(rows: &str, caller: u32, runner: u32, uid: u32) -> Result<(u32, &str)> {
    let mut processes = BTreeMap::new();
    for row in rows.lines() {
        let mut fields = row.split_whitespace();
        let Some(pid) = fields.next() else { continue };
        let parent = fields.next().ok_or("missing parent")?.parse::<u32>()?;
        let user = fields.next().ok_or("missing user")?.parse::<u32>()?;
        let Some(exe) = fields.next() else { continue };
        if user == uid {
            processes.insert(
                pid.parse::<u32>()?,
                (parent, exe.rsplit('/').next().unwrap()),
            );
        }
    }
    let agent = |mut pid| {
        for _ in 0..processes.len() {
            let &(parent, tool) = processes.get(&pid)?;
            if matches!(tool, "codex" | "claude" | "agy" | "opencode") {
                return Some((pid, tool));
            }
            pid = parent;
        }
        None
    };
    let worker = agent(caller).ok_or("no calling worker")?;
    if processes.get(&runner).map(|p| p.1) != Some("tart") || agent(runner) != Some(worker) {
        return Err("this worker did not start the machine".into());
    }
    Ok(worker)
}

pub(super) fn owned(path: &Path) -> Result<fs::Metadata> {
    let m = path.symlink_metadata()?;
    if path.canonicalize()? != path
        || m.uid() != rustix::process::getuid().as_raw()
        || m.mode() & 0o022 != 0
    {
        return Err("unsafe machine or session path".into());
    }
    Ok(m)
}

pub(super) fn record(path: &Path) -> Result<File> {
    let m = owned(path)?;
    if !m.is_file() || m.nlink() != 1 || m.len() > 1024 * 1024 {
        return Err("invalid machine or session record".into());
    }
    let file = File::open(path)?;
    let opened = file.metadata()?;
    if m.dev() != opened.dev() || m.ino() != opened.ino() {
        return Err("record changed".into());
    }
    Ok(file)
}

pub(super) fn launched(home: &Path, ws: &Path, tool: &str) -> Result<()> {
    let state = home.join(".local/state/slop");
    let key: String = Sha256::digest(ws.as_os_str().as_encoded_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let m = ws.symlink_metadata()?;
    if !m.is_dir() || ws.canonicalize()? != ws || m.uid() != rustix::process::getuid().as_raw() {
        return Err("foreign workspace".into());
    }
    let id: Value = serde_json::from_reader(record(&state.join(format!("launch/{key}.json")))?)?;
    let pin: Value = serde_json::from_reader(record(&state.join(format!(
        "launch-refs/{key}.{}.{}.json",
        m.dev(),
        m.ino()
    )))?)?;
    if id["version"] != 1
        || id["state"] != "confirmed"
        || id["tool"] != tool
        || id["session_id"].as_str().is_none_or(str::is_empty)
        || id["task"]
            != ws
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("invalid task")?
        || id["workspace"] != json!(ws)
        || pin["workspace"] != json!(ws)
        || pin["version"] != 1
        || pin["dev"] != m.dev()
        || pin["ino"] != m.ino()
        // Only a reference of an older program has a copy of the release.
        || pin.get("release").is_some_and(|v| {
            !v.as_str().is_some_and(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
        })
    {
        return Err("unconfirmed launch or mismatched workspace pin".into());
    }
    Ok(())
}

#[test]
fn same_worker_and_confirmed_live_workspace_are_required() {
    let rows = "10 1 4 codex\n11 10 4 sh\n12 11 4 xtask\n13 10 4 /opt/homebrew/bin/tart\n14 1 4 codex\n15 14 4 tart\n16 10 7 tart";
    assert_eq!(owner(rows, 12, 13, 4).unwrap(), (10, "codex"));
    for pid in [11, 15, 16, 17] {
        assert!(owner(rows, 12, pid, 4).is_err())
    }
    let root = tempfile::tempdir().unwrap();
    let home = root.path().canonicalize().unwrap();
    let ws = home.join("sample-worker");
    let state = home.join(".local/state/slop");
    for dir in [&ws, &state.join("launch"), &state.join("launch-refs")] {
        fs::create_dir_all(dir).unwrap()
    }
    let key: String = Sha256::digest(ws.as_os_str().as_encoded_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let id = state.join(format!("launch/{key}.json"));
    fs::write(&id,json!({"version":1,"workspace":ws,"task":"sample-worker","tool":"codex","session_id":"fixture","state":"confirmed"}).to_string()).unwrap();
    assert!(launched(&home, &ws, "codex").is_err());
    let m = ws.metadata().unwrap();
    let pin = state.join(format!("launch-refs/{key}.{}.{}.json", m.dev(), m.ino()));
    let mut row = json!({"version":1,"workspace":ws,"dev":m.dev(),"ino":m.ino()});
    fs::write(&pin, row.to_string()).unwrap();
    use std::os::unix::fs::PermissionsExt;
    for dir in ["launch", "launch-refs"] {
        for entry in fs::read_dir(state.join(dir)).unwrap() {
            fs::set_permissions(entry.unwrap().path(), fs::Permissions::from_mode(0o600)).unwrap()
        }
    }
    launched(&home, &ws, "codex").unwrap();
    assert!(launched(&home, &ws, "claude").is_err());
    row["release"] = json!("a");
    fs::write(&pin, row.to_string()).unwrap();
    assert!(launched(&home, &ws, "codex").is_err());
    row["release"] = json!("a".repeat(64));
    fs::write(&pin, row.to_string()).unwrap();
    launched(&home, &ws, "codex").unwrap();
    fs::rename(&ws, home.join("previous")).unwrap();
    fs::create_dir(&ws).unwrap();
    assert!(launched(&home, &ws, "codex").is_err());
    let cmd = request(&home, "sample");
    assert_eq!(cmd.get_program(), "/opt/homebrew/bin/tart");
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        [
            "exec",
            "sample",
            "/bin/zsh",
            "-lc",
            "exec gh auth login --hostname github.com --git-protocol https --web"
        ]
    );
    assert_eq!(cmd.get_envs().count(), 2);
}
