use super::{Path, PathBuf, Result, Timing};
use slop_transcripts::reader::{agy_bindings, timing};
use std::{collections::BTreeMap, fs, time::Instant};

pub(super) struct Task {
    pub tool: &'static str,
    pub session: String,
    pub times: Timing,
}

struct Candidate {
    modified: i64,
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
}

impl Scan {
    fn add(
        &mut self,
        tool: &'static str,
        path: PathBuf,
        session: &str,
        workspace: Option<PathBuf>,
    ) -> Result<()> {
        use std::os::unix::fs::MetadataExt;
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
                tool,
                session: session.into(),
                path,
                workspace,
            });
        }
        Ok(())
    }

    fn visit(&mut self, tool: &'static str, dir: &Path, depth: u8) -> Result<()> {
        if depth == 0 || !dir.try_exists()? || dir.canonicalize()? != dir {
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

pub(super) fn tasks(home: &Path, since: i64, deadline: Instant) -> Result<Vec<Task>> {
    let mut scan = Scan {
        since,
        left: 30000,
        deadline,
        files: Vec::new(),
    };
    scan.visit("codex", &home.join(".codex/sessions"), 5)?;
    scan.visit("claude", &home.join(".claude/projects"), 2)?;
    let agy = home.join(".gemini/antigravity-cli");
    if let Ok(bindings) = agy_bindings(&agy.join("conversation_summaries.db")) {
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
    scan.files
        .sort_unstable_by_key(|file| std::cmp::Reverse(file.modified));
    let mut budget = 128 * 1024 * 1024;
    let mut fragments = Vec::new();
    for file in scan.files {
        if let Some(times) =
            timing::read(&file.path, file.workspace.as_deref(), &mut budget, deadline)
            && times.end >= since
            && times.workspace.starts_with(home)
            && !times
                .workspace
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            fragments.push(Task {
                tool: file.tool,
                session: file.session,
                times,
            });
        }
        if Instant::now() >= deadline || budget == 0 {
            return Err("incomplete timing".into());
        }
    }
    fragments.sort_by_key(|task| task.times.start);
    let mut tasks = BTreeMap::new();
    for task in fragments {
        let key = (task.tool, task.times.workspace.clone());
        let current: &mut Task = tasks.entry(key).or_insert_with(|| Task {
            tool: task.tool,
            session: String::new(),
            times: Timing::default(),
        });
        if current.session.is_empty() || current.times.stage() == "finalize" {
            *current = task;
        } else {
            current.session = task.session;
            current.times.append(task.times);
        }
    }
    Ok(tasks
        .into_values()
        .filter(|task| task.times.spine)
        .collect())
}
