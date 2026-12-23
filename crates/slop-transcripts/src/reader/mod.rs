use crate::api::{Batch, Usage};
use records::Summary;
use rustix::fs::{CWD, Mode, OFlags, openat};
use serde::{Deserialize, Serialize};
use slop_core::api::Unavailable;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};

pub(crate) mod activity;
mod bindings;
pub use bindings::{Binding, agy_bindings};
mod measure;
pub use measure::{Attachment, Details, Event, Kind, measure, measure_rows};
mod records;
mod sqlite;
pub mod timing;
pub use sqlite::{agy_tree, codex_thread, opencode_session};
#[cfg(test)]
mod tests;

const RECORD: usize = 1024 * 1024;
/// `measure` answers unknown when it skips a row, so it accepts larger rows than other readers.
const LARGE: usize = 16 * RECORD;
const PASS: usize = 8 * RECORD;
const TAIL: usize = RECORD / 2;

fn regular(path: &Path) -> io::Result<File> {
    let flags =
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    let mut dir = openat(
        CWD,
        if path.is_absolute() { "/" } else { "." },
        flags | OFlags::DIRECTORY,
        Mode::empty(),
    )?;
    for part in path
        .parent()
        .ok_or(io::ErrorKind::InvalidInput)?
        .components()
    {
        match part {
            Component::Normal(name) => {
                dir = openat(&dir, name, flags | OFlags::DIRECTORY, Mode::empty())?
            }
            Component::RootDir | Component::CurDir => (),
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        }
    }
    let file = File::from(openat(
        &dir,
        path.file_name().ok_or(io::ErrorKind::InvalidInput)?,
        flags,
        Mode::empty(),
    )?);
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != rustix::process::getuid().as_raw() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

/// The session folder of a Claude helper log in `subagents/` or `subagents/workflows/<run>/`.
pub fn helper_of(store: &Path) -> Option<&Path> {
    let folder = store.parent()?;
    let folder = folder
        .parent()
        .filter(|p| p.ends_with("subagents/workflows"))
        .map_or(Some(folder), Path::parent)?;
    folder.parent().filter(|_| folder.ends_with("subagents"))
}

#[derive(Default, Serialize, Deserialize)]
struct Cursor {
    device: u64,
    inode: u64,
    offset: u64,
    skipping: bool,
    summary: Summary,
}

impl Cursor {
    fn load(file: &File, bytes: &[u8]) -> Result<Self, Unavailable> {
        let meta = file.metadata().map_err(|_| Unavailable)?;
        if bytes.len() > PASS {
            return Err(Unavailable);
        }
        if !bytes.is_empty() {
            let old: Self = serde_json::from_slice(bytes).map_err(|_| Unavailable)?;
            if old.device == meta.dev() && old.inode == meta.ino() && old.offset <= meta.len() {
                return Ok(old);
            }
        }
        Ok(Self {
            device: meta.dev(),
            inode: meta.ino(),
            ..Self::default()
        })
    }

    fn batch(&self, truncated: bool) -> Result<Batch, Unavailable> {
        let cursor = serde_json::to_vec(self).map_err(|_| Unavailable)?;
        if cursor.len() > PASS {
            return Err(Unavailable);
        }
        Ok(Batch {
            cursor,
            usage: self.summary.usage()?,
            truncated,
        })
    }
}

/// Session measurements for consumers that need more than the four usage counters.
pub struct Report {
    pub batch: Batch,
    pub requests: u64,
    pub startup: Option<u64>,
    pub current: Option<u64>,
    pub peak: Option<u64>,
    pub window: Option<u64>,
    pub compactions: u64,
}

pub(crate) fn read(store: &Path, cursor: &[u8], budget: usize) -> Result<Batch, Unavailable> {
    if store
        .extension()
        .is_some_and(|ext| ext == "db" || ext == "sqlite")
    {
        return sqlite::opencode(store, None, cursor, budget).ok_or(Unavailable);
    }
    Ok(report(store, cursor, budget)?.batch)
}

/// Read an append-only session. Save the returned cursor only after accepting the
/// cumulative snapshot. A partial line stays at its start, so retry with enough
/// bytes for one whole record. No prompt fragments leave the reader.
pub fn report(store: &Path, cursor: &[u8], budget: usize) -> Result<Report, Unavailable> {
    let mut budget = budget.min(PASS);
    let file = regular(store).map_err(|_| Unavailable)?;
    let subagent = helper_of(store).is_some();
    let (state, truncated) = scan(file, subagent, cursor, &mut budget, None, None)?;
    state.report(truncated)
}

impl Cursor {
    fn report(self, truncated: bool) -> Result<Report, Unavailable> {
        let batch = self.batch(truncated)?;
        let s = self.summary;
        Ok(Report {
            batch,
            requests: s.requests,
            startup: s.startup,
            current: s.current,
            peak: s.peak,
            window: s.window,
            compactions: s.compactions,
        })
    }
}
fn scan(
    mut file: File,
    subagent: bool,
    cursor: &[u8],
    budget: &mut usize,
    mut activity: Option<&mut activity::Facts>,
    mut details: Option<(&mut Details, measure::Each)>,
) -> Result<(Cursor, bool), Unavailable> {
    let record = if details.is_some() { LARGE } else { RECORD };
    let mut state = Cursor::load(&file, cursor)?;
    let len = file.metadata().map_err(|_| Unavailable)?.len();
    file.seek(SeekFrom::Start(state.offset))
        .map_err(|_| Unavailable)?;
    let limit = len.saturating_sub(state.offset).min(*budget as u64);
    // Keep the pass cap below the buffer so read-ahead cannot spend extra bytes.
    let mut reader = BufReader::new(file.take(limit));
    let mut line = Vec::new();
    let mut truncated = false;
    loop {
        line.clear();
        let size = reader
            .by_ref()
            .take((record + 1) as u64)
            .read_until(b'\n', &mut line)
            .map_err(|_| Unavailable)?;
        if size == 0 {
            break;
        }
        *budget -= size;
        let complete = line.ends_with(b"\n");
        let body = line.strip_suffix(b"\n").unwrap_or(&line);
        if state.skipping || body.len() > record {
            state.skipping = !complete;
            if let Some((d, _)) = details.as_mut() {
                d.incomplete = true;
            }
            truncated = true;
        } else if !complete {
            break;
        } else if !body.trim_ascii().is_empty() {
            match serde_json::from_slice(body) {
                Ok(row) => {
                    let before = (state.summary.requests, state.summary.compactions);
                    state.summary.observe(&row, subagent)?;
                    if let Some(facts) = &mut activity {
                        facts.observe(&row, state.offset);
                    }
                    if let Some((d, each)) = details.as_mut() {
                        d.observe(
                            &row,
                            state.summary.requests != before.0,
                            state.summary.compactions != before.1,
                            subagent,
                        )?;
                        each(&row, d);
                    }
                }
                Err(_) => {
                    truncated = true;
                    if let Some((d, _)) = details.as_mut() {
                        d.incomplete = true;
                    }
                }
            }
        }
        state.offset += line.len() as u64;
    }
    truncated |= state.offset != len;
    Ok((state, truncated))
}

/// A quick Codex snapshot can use the newest complete cumulative event alone.
/// Never treat a partial first or last line as a record.
pub fn codex_tail(store: &Path, budget: usize) -> Result<Usage, Unavailable> {
    let mut file = regular(store).map_err(|_| Unavailable)?;
    let len = file.metadata().map_err(|_| Unavailable)?.len();
    let size = len.min(budget.min(TAIL) as u64);
    let start = len - size;
    file.seek(SeekFrom::Start(start)).map_err(|_| Unavailable)?;
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(size)
        .read_to_end(&mut bytes)
        .map_err(|_| Unavailable)?;
    let mut lines = bytes.split_inclusive(|&b| b == b'\n');
    if start != 0 {
        lines.next();
    }
    for line in lines.rev() {
        if line.ends_with(b"\n")
            && let Ok(row) = serde_json::from_slice(line)
            && let Some(counts) = records::codex(&row)?
        {
            return Ok(records::usage(counts));
        }
    }
    Err(Unavailable)
}

/// Read the first Codex session header only. A child rollout may contain a
/// second copy of the parent's header. Its workspace must not win.
pub fn codex_workspace(store: &Path, budget: usize) -> Result<std::path::PathBuf, Unavailable> {
    #[derive(Deserialize)]
    struct Header {
        r#type: String,
        payload: Payload,
    }
    #[derive(Deserialize)]
    struct Payload {
        cwd: std::path::PathBuf,
    }
    let file = regular(store).map_err(|_| Unavailable)?;
    let mut line = Vec::new();
    BufReader::new(file.take(budget.min(RECORD + 1) as u64))
        .read_until(b'\n', &mut line)
        .map_err(|_| Unavailable)?;
    if !line.ends_with(b"\n") {
        return Err(Unavailable);
    }
    let header: Header = serde_json::from_slice(&line).map_err(|_| Unavailable)?;
    if header.r#type != "session_meta" || !header.payload.cwd.is_absolute() {
        return Err(Unavailable);
    }
    Ok(header.payload.cwd)
}
