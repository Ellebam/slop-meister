use super::{Launch, hash};
use rustix::fs::OFlags;
use serde_json::Value;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const RECEIPT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(20);
const MAX_RECORDS: usize = 20;
const LIMIT: u64 = 1024 * 1024;
const WORDS: [&str; 3] = ["allow", "deny", "pass"];

fn valid_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn directory(path: &Path) -> Option<File> {
    if path.canonicalize().ok()? != path {
        return None;
    }
    let dir = File::from(
        rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )
        .ok()?,
    );
    let info = dir.metadata().ok()?;
    if info.uid() != rustix::process::getuid().as_raw() || info.mode() & 0o777 != 0o700 {
        return None;
    }
    let start = Instant::now();
    loop {
        match dir.try_lock() {
            Ok(()) => return Some(dir),
            Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_millis(200) => {
                std::thread::sleep(POLL)
            }
            _ => return None,
        }
    }
}

fn open(path: &Path) -> Option<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
        .open(path)
        .ok()?;
    let info = file.metadata().ok()?;
    (info.is_file()
        && info.nlink() == 1
        && info.len() <= LIMIT
        && info.mode() & 0o777 == 0o600
        && info.uid() == rustix::process::getuid().as_raw())
    .then_some(file)
}

// A live hook owns the record lock. Directory locking serializes creation, cleanup and
// the two short writes at the end of the file, never the wait for the bot.
pub(super) struct Pending {
    path: PathBuf,
    file: File,
    size: u64,
    pub digest: String,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let (Ok(saved), Ok(current)) = (self.file.metadata(), self.path.symlink_metadata())
            && (saved.dev(), saved.ino()) == (current.dev(), current.ino())
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Pending {
    pub fn create(dir: &Path, record: &Value) -> Option<Self> {
        if dir.parent()?.parent()?.canonicalize().ok()? != dir.parent()?.parent()? {
            return None;
        }
        for folder in [dir.parent()?, dir] {
            match DirBuilder::new().mode(0o700).create(folder) {
                Ok(()) => {}
                Err(e)
                    if e.kind() == std::io::ErrorKind::AlreadyExists
                        && folder.canonicalize().ok()? == folder => {}
                _ => return None,
            }
        }
        let _guard = directory(dir)?;
        let mut live = 0;
        for entry in fs::read_dir(dir).ok()? {
            let path = entry.ok()?.path();
            if path.extension().is_none_or(|ext| ext != "json")
                || !path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| valid_hex(stem, 16))
            {
                continue;
            }
            let file = open(&path)?;
            match file.try_lock() {
                Ok(()) => fs::remove_file(path).ok()?,
                Err(TryLockError::WouldBlock) => live += 1,
                _ => return None,
            }
        }
        if live >= MAX_RECORDS {
            return None;
        }
        let data = serde_json::to_vec(record).ok()?;
        if data.len() as u64 + 66 > LIMIT {
            return None;
        }
        let digest = hash(&data)[..16].to_owned();
        let path = dir.join(format!("{digest}.json"));
        let file = OpenOptions::new()
            .create_new(true)
            .mode(0o600)
            .read(true)
            .write(true)
            .open(&path)
            .ok()?;
        let mut pending = Self {
            path,
            file,
            digest,
            size: data.len() as u64,
        };
        pending.file.try_lock().ok()?;
        pending.file.write_all(&data).ok()?;
        Some(pending)
    }

    pub fn wait(self, launch: &Launch, key: &str, deadline: Instant) -> Option<&'static str> {
        while Instant::now() < deadline {
            if self.file.metadata().ok()?.len() != self.size {
                let _guard = directory(self.path.parent()?)?;
                let mut file = open(&self.path)?;
                let saved = self.file.metadata().ok()?;
                let current = file.metadata().ok()?;
                if (saved.dev(), saved.ino()) != (current.dev(), current.ino()) {
                    return None;
                }
                let mut bytes = Vec::new();
                (&mut file).take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
                let (data, reply) = bytes.split_at_checked(self.size as usize)?;
                if hash(data)[..16] != self.digest || !launch.current() {
                    return None;
                }
                let word = WORDS
                    .into_iter()
                    .find(|word| proof(key, word).as_bytes() == reply)?;
                if Instant::now() >= deadline {
                    return None;
                }
                file.write_all(b"!").ok()?;
                return Some(word);
            }
            std::thread::sleep(POLL);
        }
        None
    }
}

// Neither the record nor the receipt contains the one-time key.
fn proof(key: &str, word: &str) -> String {
    hash(format!("{key}:{word}").as_bytes())
}

pub(super) fn access(launch: &Launch, digest: &str, answer: Option<(&str, &str)>) -> Option<Value> {
    if !valid_hex(digest, 16) {
        return None;
    }
    let dir = launch.directory();
    let guard = directory(&dir)?;
    let mut file = open(&dir.join(format!("{digest}.json")))?;
    if !matches!(file.try_lock(), Err(TryLockError::WouldBlock)) {
        return None;
    }
    let mut data = Vec::new();
    (&mut file).take(LIMIT + 1).read_to_end(&mut data).ok()?;
    if hash(&data)[..16] != *digest || !launch.current() {
        return None;
    }
    let record: Value = serde_json::from_slice(&data).ok()?;
    if record["session_id"] != launch.identity.session_id
        || record["manager"] != launch.identity.manager_run
        || record["terminal"] != launch.identity.terminal
    {
        return None;
    }
    let Some((key, word)) = answer else {
        return Some(
            [
                "workspace",
                "tool",
                "tool_name",
                "cwd",
                "tool_input",
                "created",
                "vault",
            ]
            .into_iter()
            .map(|field| (field.to_owned(), record[field].clone()))
            .collect(),
        );
    };
    if !valid_hex(key, 32) || !WORDS.contains(&word) || record["key_hash"] != hash(key.as_bytes()) {
        return None;
    }
    let deadline = Instant::now() + RECEIPT;
    let response = proof(key, word);
    file.write_all(response.as_bytes()).ok()?;
    drop(guard);
    let offset = (data.len() + response.len()) as u64;
    let mut ack = [0];
    loop {
        if file.read_at(&mut ack, offset).ok()? == 1 {
            return (ack == *b"!").then_some(Value::Null);
        }
        if Instant::now() >= deadline {
            let _guard = directory(&dir)?;
            if file.read_at(&mut ack, offset).ok()? == 1 {
                return (ack == *b"!").then_some(Value::Null);
            }
            file.set_len(data.len() as u64).ok()?;
            return None;
        }
        std::thread::sleep(POLL);
    }
}
