use super::{native::Found, orca, scan};
use crate::workspace;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};

pub(crate) fn uuid() -> String {
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .expect("OS randomness");
    bytes[6] = bytes[6] & 15 | 64;
    bytes[8] = bytes[8] & 63 | 128;
    let id = format!("{:032x}", u128::from_be_bytes(bytes));
    format!(
        "{}-{}-{}-{}-{}",
        &id[..8],
        &id[8..12],
        &id[12..16],
        &id[16..20],
        &id[20..]
    )
}

pub(super) fn root(home: &Path, tool: &str, policy: &super::Policy) -> Result<PathBuf, String> {
    if !matches!(tool, "codex" | "claude") {
        return Ok(home.to_owned());
    }
    let root = if tool == "codex" {
        std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"))
            .join("sessions")
    } else if let super::Policy::Claude(dir) = policy {
        dir.join("projects")
    } else {
        home.join(".claude/projects")
    };
    let path = store_root(home, root)?;
    transcripts(&path, u64::MAX)?;
    Ok(path)
}

// Only the store itself may be a link. Never accept a linked ancestor or a chain.
pub(super) fn store_root(home: &Path, root: PathBuf) -> Result<PathBuf, String> {
    use std::os::unix::fs::MetadataExt;
    let error = "unsafe transcript directory";
    let parent = root.parent().ok_or(error)?;
    if !root.is_absolute() || parent.ancestors().any(Path::is_symlink) {
        return Err(error.into());
    }
    let path = match root.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(root),
        Ok(m) if m.is_symlink() && m.uid() == rustix::process::getuid().as_raw() => {
            let target = parent.join(root.read_link().map_err(|_| error)?);
            if target.ancestors().any(Path::is_symlink) {
                return Err(error.into());
            }
            target.canonicalize().map_err(|_| error)?
        }
        Ok(m) if m.is_dir() => root.clone(),
        _ => return Err(error.into()),
    };
    let meta = path.symlink_metadata().map_err(|_| error)?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.mode() & 0o002 != 0
        || meta.mode() & 0o020 != 0
            && ((path != root && path != home.join(".claude/projects"))
                || !slop_core::api::paths::private_group(meta.gid()))
    {
        return Err(error.into());
    }
    Ok(path)
}

fn transcripts(root: &Path, after: u64) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut count = 0;
    while let Some(dir) = stack.pop() {
        if dir.is_symlink() {
            return Err("unsafe transcript directory".into());
        }
        let entries = match dir.read_dir() {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("unreadable transcript directory".into()),
        };
        for entry in entries {
            count += 1;
            if count > 100_000 {
                return Err("transcript scan budget exceeded".into());
            }
            let entry = entry.map_err(|_| "invalid session entry")?;
            let ty = entry.file_type().map_err(|_| "invalid session type")?;
            if ty.is_symlink() {
                return Err("unsafe transcript entry".into());
            }
            if ty.is_dir() {
                stack.push(entry.path());
            } else if ty.is_file()
                && entry.path().extension().is_some_and(|s| s == "jsonl")
                && entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| {
                    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()
                        >= u128::from(after)
                })
            {
                found.push(entry.path());
                if found.len() > 64 {
                    return Err("ambiguous transcript candidates".into());
                }
            }
        }
    }
    Ok(found)
}

fn model_ok(path: &Path, tool: &str, wanted: &str) -> bool {
    let Ok(file) = super::evidence(path) else {
        return false;
    };
    for line in BufReader::new(file.take(16 * 1024 * 1024))
        .lines()
        .map_while(Result::ok)
    {
        let Ok(row) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if tool == "codex" && row["type"] == "turn_context" {
            return row["payload"]["model"] == wanted;
        }
        if tool == "claude" && row["type"] == "assistant" {
            return row["message"]["model"] == wanted;
        }
    }
    false
}

fn orca_session(ws: &Path) -> Result<String, String> {
    let listed = orca(&[
        "worktree",
        "ps",
        "--environment",
        "local",
        "--limit",
        "10000",
        "--agent-wait",
    ])?;
    let rows = listed["worktrees"]
        .as_array()
        .ok_or("missing worktree list")?;
    let mut ids = Vec::new();
    for row in rows.iter().filter(|r| r["path"] == json!(ws)) {
        for agent in row["agents"].as_array().ok_or("missing agents")? {
            if agent["hasLivePty"] == true {
                ids.push(
                    agent["orcaSessionId"]
                        .as_str()
                        .ok_or("missing Orca session")?,
                );
            }
        }
    }
    match ids.as_slice() {
        [one] => Ok(one.to_string()),
        _ => Err("ambiguous or missing Orca worker".into()),
    }
}

/// The server of a short OpenCode command can count as a worker in the moment it ends.
/// So another process stops the check only when it is still there after this time.
const SETTLE: Duration = Duration::from_secs(2);

pub(super) fn wait(
    root: &Path,
    ws: &Path,
    start: &Value,
    text: &str,
    model: &str,
    seconds: u64,
    mut unsent: Option<super::unsent::Unsent>,
) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let tool = start["tool"].as_str().ok_or("missing tool")?;
    let codex = tool == "codex";
    static JSONL_UUID: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"([0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12})\.jsonl$").unwrap()
    });
    let re = &*JSONL_UUID;
    let mut several = None;
    loop {
        let live = workspace::occupants(ws)?;
        let worker = match live.as_slice() {
            [row] if row["command"] == tool && row["cwd"] == json!(ws) => Some(row),
            _ => None,
        };
        if worker.is_none()
            && let Some(unsent) = &mut unsent
        {
            unsent.unclear();
        }
        if live.len() > 1 {
            if several.get_or_insert_with(Instant::now).elapsed() >= SETTLE {
                return Err("multiple client processes".into());
            }
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        several = None;
        if let Some(row) = worker {
            let mut empty = false;
            let proof = if matches!(tool, "opencode" | "agy") {
                match super::native::find(root, ws, start, text, model, deadline)? {
                    Found::Proof(proof) => Some(proof),
                    Found::Empty => {
                        empty = true;
                        None
                    }
                    Found::Nothing => None,
                }
            } else {
                let mut proof = None;
                for file in transcripts(root, start["time"].as_u64().ok_or("missing launch time")?)?
                {
                    let Some(id) = file
                        .file_name()
                        .and_then(|s| s.to_str())
                        .and_then(|v| re.captures(v))
                        .map(|m| m[1].to_owned())
                    else {
                        continue;
                    };
                    if !codex && start["session"] != id {
                        continue;
                    }
                    if scan(&file, tool, &id, ws.to_str().ok_or("invalid path")?, text).is_ok()
                        && model_ok(&file, tool, model)
                    {
                        if proof.is_some() {
                            return Err("multiple matching transcripts".into());
                        }
                        proof = Some(json!({"session":id,"evidence":file}));
                    }
                }
                proof
            };
            if proof.is_none()
                && let Some(unsent) = &mut unsent
            {
                unsent.look(row, empty);
            }
            if let Some(mut proof) = proof
                && let Ok(session) = orca_session(ws)
            {
                let changed = Instant::now();
                while workspace::occupants(ws)? != live {
                    if changed.elapsed() >= SETTLE {
                        return Err("client changed during confirmation".into());
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
                proof["tool"] = json!(tool);
                proof["pid"] = row["pid"].clone();
                proof["pid_start"] = row["signature"].clone();
                proof["orca_session"] = json!(session);
                return Ok(proof);
            }
        }
        if Instant::now() >= deadline {
            let hint = if tool == "opencode" {
                ". When the kickoff still stands in the input field of OpenCode, press Enter there once. When nothing stands there, check the name of the model"
            } else {
                ""
            };
            return Err(format!(
                "delivery unconfirmed, check the terminal then use --confirm{hint}"
            ));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[test]
fn store_link_cannot_chain_or_target_a_publicly_writable_directory() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let root = dir.join("projects");
    let store = dir.join("store");
    fs::create_dir(&store).unwrap();
    symlink("store", &root).unwrap();
    symlink("projects", dir.join("extra")).unwrap();
    assert!(store_root(&dir, dir.join("extra")).is_err());
    fs::set_permissions(store, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(store_root(&dir, root).is_err());
}
