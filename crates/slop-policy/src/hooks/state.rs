use rustix::fs::{Mode, OFlags, openat};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slop_core::state;
use std::collections::BTreeSet;
use std::env;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use time::OffsetDateTime;

const POLL: Duration = Duration::from_millis(200);
const LIMIT: u64 = 1024 * 1024;
type Calls = BTreeSet<(String, String)>;

fn timestamp() -> String {
    let t = OffsetDateTime::now_utc();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}Z",
        t.year(),
        t.month() as u8,
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.microsecond()
    )
}

fn update(path: &Path, id: &str, status: &str, expected: Option<&Value>) -> Option<Value> {
    let dir = path.parent()?;
    if expected.is_none() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .ok()?;
    }
    if dir.canonicalize().ok()? != dir {
        return None;
    }
    let lock = OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::DIRECTORY | OFlags::NOFOLLOW).bits() as i32)
        .open(dir)
        .ok()?;
    let info = lock.metadata().ok()?;
    if info.uid() != rustix::process::getuid().as_raw() || info.mode() & 0o777 != 0o700 {
        return None;
    }
    let start = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < POLL => {
                std::thread::sleep(Duration::from_millis(10))
            }
            _ => return None,
        }
    }
    match path.symlink_metadata() {
        Ok(info) => {
            if info.len() >= 1024 || info.mode() & 0o777 != 0o600 || info.nlink() != 1 {
                return None;
            }
            let current: Value = state::load(path).ok()?;
            if current.as_object()?.len() != 4
                || current["session_id"] != id
                || current["tool"] != "claude"
                || !current["since"].is_string()
                || !matches!(current["state"].as_str(), Some("clear" | "waiting"))
                || expected.is_some_and(|generation| generation != &current)
                || current["state"] == status
            {
                return None;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && expected.is_none() => {}
        _ => return None,
    }
    let signal = json!({"session_id":id,"tool":"claude","state":status,"since":timestamp()});
    state::save(path, &signal).ok()?;
    Some(signal)
}

fn transcript(home: &Path, id: &str, path: &Path) -> Option<File> {
    let configured = env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".claude"));
    open_transcript(&configured, id, path)
}

fn open_transcript(configured: &Path, id: &str, path: &Path) -> Option<File> {
    let root = configured.join("projects");
    let store = root.canonicalize().ok()?;
    let project = path.parent()?;
    let parent = project.parent()?;
    if !(parent == root
        || parent == store
        || parent == configured.canonicalize().ok()?.join("projects"))
        || path.file_name()?.to_str()? != format!("{id}.jsonl")
    {
        return None;
    }
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY;
    let dir = rustix::fs::open(
        store.join(project.file_name()?),
        flags | OFlags::DIRECTORY,
        Mode::empty(),
    )
    .ok()?;
    let file = File::from(openat(&dir, path.file_name()?, flags, Mode::empty()).ok()?);
    let meta = file.metadata().ok()?;
    (meta.is_file() && meta.uid() == rustix::process::getuid().as_raw() && meta.mode() & 0o022 == 0)
        .then_some(file)
}

#[derive(Serialize, Deserialize)]
struct Observer {
    id: String,
    turn: String,
    transcript: PathBuf,
    offset: u64,
    skip: bool,
    pending: Calls,
    owner: u32,
    stamp: String,
    signal: Value,
}

impl Observer {
    fn read(&mut self, stream: &mut File, initial: bool) -> Option<bool> {
        stream.seek(SeekFrom::Start(self.offset)).ok()?;
        let mut bytes = Vec::new();
        stream.take(LIMIT).read_to_end(&mut bytes).ok()?;
        let mut rejected = false;
        for line in bytes.split_inclusive(|&c| c == b'\n') {
            if !line.ends_with(b"\n") {
                if self.skip || line.len() == LIMIT as usize {
                    self.skip = true;
                    self.offset += line.len() as u64;
                }
                break;
            }
            self.offset += line.len() as u64;
            if std::mem::take(&mut self.skip) {
                continue;
            }
            let Ok(row) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            if row["sessionId"] != self.id || row["isSidechain"] != false {
                continue;
            }
            let parts = row["message"]["content"].as_array().into_iter().flatten();
            if initial && row["type"] == "assistant" {
                if let Some(source) = row["uuid"].as_str() {
                    for part in parts.filter(|p| p["type"] == "tool_use") {
                        if let Some(id) = part["id"].as_str() {
                            self.pending.insert((source.into(), id.into()));
                        }
                    }
                }
            } else if row["type"] == "user" && (initial || row["promptId"] == self.turn) {
                let mut result = false;
                for part in parts.filter(|p| p["type"] == "tool_result") {
                    result = true;
                    if let (Some(source), Some(id)) = (
                        row["sourceToolAssistantUUID"].as_str(),
                        part["tool_use_id"].as_str(),
                    ) && self.pending.remove(&(source.into(), id.into()))
                        && row["toolDenialKind"] == "user-rejected"
                    {
                        rejected = true;
                    }
                }
                if initial && !result {
                    self.pending.clear();
                }
            }
        }
        Some(rejected)
    }

    fn observe(mut self, home: &Path, path: &Path) -> Option<()> {
        let mut file = transcript(home, &self.id, &self.transcript)?;
        let mut rejected = false;
        let mut probe = Instant::now();
        while state::load::<Value>(path).ok()? == self.signal {
            rejected |= self.read(&mut file, false)?;
            if rejected && self.pending.is_empty() {
                break;
            }
            if Instant::now() >= probe {
                if stamp(self.owner).as_ref() != Some(&self.stamp) {
                    break;
                }
                probe = Instant::now() + Duration::from_secs(1);
            }
            std::thread::sleep(POLL);
        }
        update(path, &self.id, "clear", Some(&self.signal))?;
        Some(())
    }
}

fn stamp(pid: u32) -> Option<String> {
    let mut cmd = Command::new("/bin/ps");
    cmd.args(["-p", &pid.to_string(), "-o", "stat=,lstart="]);
    let output = slop_core::process::run(&mut cmd, Duration::from_secs(1), 1024).ok()?;
    let text = std::str::from_utf8(&output.stdout).ok()?.trim();
    let (state, start) = text.split_once(' ')?;
    (output.code == 0 && !state.starts_with('Z')).then(|| start.trim().to_owned())
}

fn launch(watch: &Observer) -> Option<()> {
    let mut input = tempfile::tempfile().ok()?;
    serde_json::to_writer(&mut input, watch).ok()?;
    if input.stream_position().ok()? > LIMIT {
        return None;
    }
    input.rewind().ok()?;
    // The observer owns its own process group and no client pipe. It exits when the waiting
    // process ends, the signal changes, or the last outstanding call is rejected.
    let _reader = Command::new(env::current_exe().ok()?)
        .arg0("slop")
        .args(["hook", "state", "observe"])
        .process_group(0)
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    Some(())
}

pub(super) fn handle(home: &Path, event: Value, args: &[String]) -> Option<()> {
    if !home.is_absolute() || event.get("agent_id").is_some() {
        return None;
    }
    let root = home
        .canonicalize()
        .ok()?
        .join(".local/state/slopmeister/prompt-signals");
    if args == ["observe"] {
        let watch: Observer = serde_json::from_value(event).ok()?;
        if !crate::prompt::session_id(&watch.id) || watch.signal["state"] != "waiting" {
            return None;
        }
        let path = root.join(format!("claude-{}.json", watch.id));
        return watch.observe(home, &path);
    }
    let id = event["session_id"].as_str()?;
    if !crate::prompt::session_id(id) || !args.is_empty() {
        return None;
    }
    let path = root.join(format!("claude-{id}.json"));
    match event["hook_event_name"].as_str()? {
        "SessionStart" | "SessionEnd" | "UserPromptSubmit" | "PostToolBatch" | "Stop"
        | "StopFailure" => {
            update(&path, id, "clear", None)?;
        }
        "Notification" if event["notification_type"] == "permission_prompt" => {
            let turn = event["prompt_id"].as_str().filter(|v| !v.is_empty())?;
            let source = Path::new(event["transcript_path"].as_str()?);
            let mut file = transcript(home, id, source)?;
            let offset = file.metadata().ok()?.len().saturating_sub(LIMIT);
            let owner = rustix::process::getppid()?.as_raw_nonzero().get() as u32;
            let mut watch = Observer {
                id: id.into(),
                turn: turn.into(),
                transcript: source.into(),
                owner,
                stamp: stamp(owner)?,
                offset,
                skip: offset != 0,
                pending: Calls::new(),
                signal: Value::Null,
            };
            watch.read(&mut file, true)?;
            if watch.pending.is_empty() {
                return None;
            }
            watch.signal = update(&path, id, "waiting", None)?;
            if launch(&watch).is_none() {
                update(&path, id, "clear", Some(&watch.signal))?;
            }
        }
        _ => {}
    }
    Some(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};
    const ID: &str = "6f1c2c0e-8a43-4d37-9a51-3c0e1d2b7a10";

    #[test]
    fn only_a_regular_main_transcript_is_opened() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path();
        let project = config.join("projects/demo");
        fs::create_dir_all(&project).unwrap();
        let path = project.join(format!("{ID}.jsonl"));
        fs::write(&path, "").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(open_transcript(config, ID, &path).is_some());
        let other = config.join(format!("{ID}.jsonl"));
        fs::rename(&path, &other).unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert!(open_transcript(config, ID, &path).is_none());
        assert!(open_transcript(config, ID, &other).is_none());
    }

    #[test]
    fn only_a_complete_rejection_for_this_turn_resolves_a_call() {
        use std::io::Write;
        let mut file = tempfile::tempfile().unwrap();
        let mut watch = Observer {
            id: ID.into(),
            turn: "current".into(),
            transcript: PathBuf::new(),
            offset: 0,
            skip: false,
            pending: Calls::new(),
            owner: 0,
            stamp: String::new(),
            signal: Value::Null,
        };
        writeln!(file,"{}",json!({"sessionId":ID,"isSidechain":false,"type":"assistant","uuid":"source","message":{"content":[{"type":"tool_use","id":"request"}]}})).unwrap();
        watch.read(&mut file, true).unwrap();
        assert_eq!(watch.pending.len(), 1);
        let rejection = |turn: &str| {
            json!({"sessionId":ID,"isSidechain":false,"type":"user",
            "sourceToolAssistantUUID":"source","promptId":turn,"toolDenialKind":"user-rejected",
            "message":{"content":[{"type":"tool_result","tool_use_id":"request"}]}})
        };
        writeln!(file, "{}", rejection("earlier")).unwrap();
        write!(file, "{}", rejection("current")).unwrap();
        assert!(!watch.read(&mut file, false).unwrap());
        assert_eq!(watch.pending.len(), 1);
        writeln!(file).unwrap();
        assert!(watch.read(&mut file, false).unwrap());
        assert!(watch.pending.is_empty());
    }

    #[test]
    fn stale_observer_cannot_clear_a_new_wait() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .canonicalize()
            .unwrap()
            .join("prompt-signals")
            .join(format!("claude-{ID}.json"));
        let first = update(&path, ID, "waiting", None).unwrap();
        update(&path, ID, "clear", Some(&first)).unwrap();
        let second = update(&path, ID, "waiting", None).unwrap();
        assert_ne!(first, second);
        assert!(update(&path, ID, "clear", Some(&first)).is_none());
        assert_eq!(slop_core::state::load::<Value>(&path).unwrap(), second);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(update(&path, ID, "clear", None).is_none());
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
            second
        );
    }
}
