use super::{Path, PathBuf, Result, Timing};
use slop_core::api::Unavailable;
use slop_transcripts::reader::{agy_bindings, timing};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::MetadataExt,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::Instant,
};

type Read = std::result::Result<Option<Timing>, Unavailable>;

pub(super) struct Task {
    pub tool: &'static str,
    pub session: String,
    pub times: Timing,
    /// The worker removed its workspace, which is the end of a harvest.
    pub removed: bool,
}

struct Candidate {
    modified: i64,
    size: u64,
    tool: &'static str,
    session: String,
    path: PathBuf,
    workspace: Option<PathBuf>,
}

struct Scan {
    since: i64,
    left: usize,
    deadline: Instant,
    files: Vec<Candidate>,
    complete: bool,
}

impl Scan {
    fn add(
        &mut self,
        tool: &'static str,
        path: PathBuf,
        session: &str,
        workspace: Option<PathBuf>,
    ) -> Result<()> {
        if !slop_core::api::validate::is_uuid_lower(session) {
            return Ok(());
        }
        let Ok(meta) = path.symlink_metadata() else {
            return Ok(());
        };
        if meta.is_file() && meta.mtime() >= self.since {
            if self.files.len() >= 10000 {
                return Err("history limit".into());
            }
            self.files.push(Candidate {
                modified: meta.mtime(),
                size: meta.len(),
                tool,
                session: session.into(),
                path,
                workspace,
            });
        }
        Ok(())
    }

    fn visit(&mut self, tool: &'static str, dir: &Path, depth: u8) -> Result<()> {
        if depth == 0 || !dir.try_exists()? {
            return Ok(());
        }
        if dir.canonicalize()? != dir {
            self.complete = false;
            return Ok(());
        }
        for entry in fs::read_dir(dir)? {
            self.left = self.left.checked_sub(1).ok_or("inventory limit")?;
            if Instant::now() >= self.deadline {
                return Err("history timeout".into());
            }
            let entry = entry?;
            let ty = entry.file_type()?;
            if ty.is_dir() && entry.file_name() != "subagents" {
                self.visit(tool, &entry.path(), depth - 1)?;
            } else if ty.is_file()
                && let Some(s) = entry
                    .file_name()
                    .to_str()
                    .and_then(|s| s.strip_suffix(".jsonl"))
                && let Some(id) = s.get(s.len().saturating_sub(36)..)
            {
                self.add(tool, entry.path(), id, None)?;
            }
        }
        Ok(())
    }
}

/// The time each workspace was removed by its own worker, from the report log of the removal.
/// The log is the same however the harvest started, and a stop that keeps the workspace says so.
fn removals(home: &Path, since: i64) -> Result<Vec<(PathBuf, i64)>> {
    let dir = home.join(".local/state/slop/retirement");
    let mut found = Vec::new();
    if !dir.try_exists()? {
        return Ok(found);
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || meta.mtime() < since || path.extension() != Some("log".as_ref()) {
            continue;
        }
        let text = super::native::small(&path, 256 * 1024, false)?;
        if let Some(ws) = String::from_utf8_lossy(&text)
            .lines()
            .last()
            .and_then(|line| line.strip_prefix("workspace removed, branches kept: "))
        {
            found.push((ws.into(), meta.mtime()));
        }
    }
    found.sort_unstable_by_key(|(_, at)| *at);
    Ok(found)
}

/// Reads the files side by side and keeps their order.
fn read(files: &[Candidate], deadline: Instant, head: bool) -> Vec<Read> {
    let next = AtomicUsize::new(0);
    let workers = thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let mut rows = thread::scope(|scope| {
        let jobs = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut rows = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(file) = files.get(i) else {
                            return rows;
                        };
                        let bound = file.workspace.as_deref();
                        rows.push((i, timing::read(&file.path, bound, deadline, head)));
                    }
                })
            })
            .collect::<Vec<_>>();
        jobs.into_iter()
            .flat_map(|job| job.join().unwrap())
            .collect::<Vec<_>>()
    });
    rows.sort_unstable_by_key(|(i, _)| *i);
    rows.into_iter().map(|(_, row)| row).collect()
}

/// The spine tasks since a time, newest files first up to `limit` bytes, and whether every file was read.
pub(super) fn tasks(
    home: &Path,
    since: i64,
    deadline: Instant,
    mut limit: u64,
) -> Result<(Vec<Task>, bool)> {
    let mut scan = Scan {
        since,
        left: 30000,
        deadline,
        files: Vec::new(),
        complete: true,
    };
    scan.visit("codex", &home.join(".codex/sessions"), 5)?;
    scan.visit("claude", &home.join(".claude/projects"), 2)?;
    let agy = home.join(".gemini/antigravity-cli");
    let db = agy.join("conversation_summaries.db");
    match agy_bindings(&db) {
        Ok(bindings) => {
            for binding in bindings {
                if !binding.child
                    && let Some(ws) = binding.workspaces.first()
                {
                    scan.add(
                        "agy",
                        agy.join("brain")
                            .join(&binding.id)
                            .join(".system_generated/logs/transcript.jsonl"),
                        &binding.id,
                        Some(ws.into()),
                    )?;
                }
            }
        }
        Err(_) => scan.complete &= !db.try_exists()?,
    }
    let removals = removals(home, since)?;
    scan.files
        .sort_unstable_by_key(|file| std::cmp::Reverse(file.modified));
    // Only workspaces with a worker launch are read in full. A later session there can lack the launch text.
    let heads = read(&scan.files, deadline, true);
    let mut complete = scan.complete && heads.iter().all(|head| head.is_ok());
    let launched = heads
        .iter()
        .filter_map(|head| head.as_ref().ok()?.as_ref())
        .filter(|head| head.spine)
        .map(|head| head.workspace.clone())
        .collect::<BTreeSet<_>>();
    let mut files = Vec::new();
    for (file, head) in scan.files.into_iter().zip(heads) {
        if !matches!(head, Ok(Some(head)) if launched.contains(&head.workspace)) {
            continue;
        }
        match limit.checked_sub(file.size) {
            Some(rest) => {
                limit = rest;
                files.push(file);
            }
            None => complete = false,
        }
    }
    let mut fragments = Vec::new();
    for (file, row) in files.iter().zip(read(&files, deadline, false)) {
        let Ok(row) = row else {
            complete = false;
            continue;
        };
        if let Some(times) = row
            && times.end >= since
            && times.workspace.starts_with(home)
            && !times
                .workspace
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            fragments.push(Task {
                tool: file.tool,
                session: file.session.clone(),
                times,
                removed: false,
            });
        }
    }
    fragments.sort_by_key(|task| task.times.start);
    let mut tasks: Vec<Task> = Vec::new();
    for task in fragments {
        let ws = &task.times.workspace;
        let Some(old) = tasks
            .iter_mut()
            .rev()
            .find(|t| t.tool == task.tool && t.times.workspace == *ws)
        else {
            tasks.push(task);
            continue;
        };
        let between = old.times.start..=task.times.start;
        if removals
            .iter()
            .any(|(path, at)| path == ws && between.contains(at))
        {
            // A removal between two sessions ends the first task. The second starts a new one.
            tasks.push(task);
        } else {
            old.session = task.session;
            old.times.append(task.times);
        }
    }
    tasks.retain(|task| task.times.spine);
    for (ws, at) in removals {
        // One removal finishes one task, also when two tools worked in the workspace.
        if let Some(task) = tasks
            .iter_mut()
            .filter(|t| t.times.workspace == ws && t.times.start <= at)
            .max_by_key(|t| t.times.end)
        {
            task.times.entered.insert("finalize", at);
            task.removed = true;
        }
    }
    Ok((tasks, complete))
}
