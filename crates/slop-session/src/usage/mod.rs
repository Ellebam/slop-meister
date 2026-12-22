use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["meter", "usage"],
    flags: &[("home", 1), ("client", 1), ("session", 1)],
}];

use clap::ArgMatches;
use serde_json::{Value, json};
use slop_transcripts::{
    api::Usage,
    reader::{self, Details},
};
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub(crate) fn home(m: &ArgMatches) -> Result<PathBuf, String> {
    m.get_one::<String>("home")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .filter(|p| p.is_absolute())
        .ok_or_else(|| "missing absolute home".into())
}

pub(crate) fn startup(path: &str) -> Result<Value, String> {
    let (report, d) = reader::measure(Path::new(path)).map_err(|_| "unavailable transcript")?;
    if report.batch.truncated || d.attachments_cut {
        return Err("incomplete transcript".into());
    }
    let counts = d.startup.ok_or("first assistant turn has no usage")?;
    let total = counts
        .iter()
        .try_fold(0u64, |n, v| n.checked_add(v.unwrap_or(0)))
        .ok_or("invalid token count")?;
    let mut servers = BTreeSet::new();
    let mut tools = 0;
    let mut attachments = Vec::new();
    for a in d.attachments {
        for name in &a.names {
            if let Some(tail) = name.strip_prefix("mcp__") {
                tools += 1;
                if let Some((server, _)) = tail.split_once("__") {
                    servers.insert(server.to_owned());
                }
            }
        }
        if a.turn == 0
            || matches!(
                a.kind.as_str(),
                "deferred_tools_delta" | "mcp_instructions_delta"
            )
        {
            attachments
                .push(json!({"after_turn":a.turn,"type":a.kind,"bytes":a.bytes,"names":a.names}))
        }
    }
    Ok(
        json!({"prompt_tokens":total,"input_tokens":counts[0],"cache_creation_input_tokens":counts[1],
        "cache_read_input_tokens":counts[2],"kickoff_bytes":d.kickoff.unwrap_or(0),
        "attachments":attachments,"mcp_servers":servers,"mcp_tool_names":tools}),
    )
}

pub(crate) const MAX_FILES: usize = 5000;
pub(crate) const ROOTS: [(&str, &str); 3] = [
    ("claude", ".claude/projects"),
    ("codex", ".codex/sessions"),
    ("codex", ".orca/runtime/.codex/sessions"),
];

pub(crate) fn paths(
    root: &Path,
    client: &str,
    include: impl Fn(&Path) -> bool,
) -> Result<Vec<PathBuf>, String> {
    let files = inventory(root, client, include)?;
    if files.len() > MAX_FILES {
        return Err("too many session files".into());
    }
    Ok(files)
}

/// The logs written since a time, and how many of them exceed the file limit.
/// Those written first stay, because a later log can lie wholly after the asked interval.
fn recent(root: &Path, client: &str, since: i128) -> Result<(Vec<PathBuf>, usize), String> {
    let mut files: Vec<_> = inventory(root, client, |_| true)?
        .into_iter()
        .filter_map(|p| {
            // A log without a readable time stays, so the reader reports it.
            let time = p.metadata().map_or(since, |m| {
                i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec())
            });
            (time >= since).then_some((time, p))
        })
        .collect();
    files.sort();
    let left_out = files.len().saturating_sub(MAX_FILES);
    files.truncate(MAX_FILES);
    let mut files: Vec<_> = files.into_iter().map(|(_, p)| p).collect();
    files.sort();
    Ok((files, left_out))
}

fn inventory(
    root: &Path,
    client: &str,
    include: impl Fn(&Path) -> bool,
) -> Result<Vec<PathBuf>, String> {
    let mut queue = vec![(root.to_owned(), 0)];
    let mut files = Vec::new();
    let mut seen = 0;
    while let Some((dir, depth)) = queue.pop() {
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("invalid log directory".into());
        }
        for entry in fs::read_dir(dir).map_err(|_| "cannot list logs")? {
            seen += 1;
            if seen > MAX_FILES * 4 {
                return Err("session inventory too large".into());
            }
            let entry = entry.map_err(|_| "cannot list log")?;
            let ty = entry.file_type().map_err(|_| "invalid session path")?;
            let p = entry.path();
            if ty.is_dir() && depth < 4 {
                queue.push((p, depth + 1))
            } else if ty.is_file()
                && p.extension().is_some_and(|s| s == "jsonl")
                && match client {
                    "claude" => {
                        depth == 1
                            || (depth == 3 && p.parent().is_some_and(|d| d.ends_with("subagents")))
                    }
                    "codex" => entry.file_name().to_string_lossy().starts_with("rollout-"),
                    _ => false,
                }
                && include(&p)
            {
                files.push(p)
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Read each log once, for a census only those written since its start.
/// `each` sees every row with the state of its log, `visit` the finished log.
pub(crate) fn scan<S: Default>(
    home: &Path,
    census: Option<i128>,
    each: impl Fn(&mut S, &str, &Value, &Details),
    mut visit: impl FnMut(&str, &Path, Usage, Details, S),
) -> Value {
    let measure = |client: &str, path: &Path| {
        let mut state = S::default();
        reader::measure_rows(path, &mut |row, d| each(&mut state, client, row, d))
            .map(|(report, d)| (report, d, state))
    };
    let mut unreadable = 0;
    let mut left_out = 0;
    let mut roots = json!({});
    for (client, folder) in ROOTS {
        let root = home.join(folder);
        let key = if folder.starts_with(".orca") {
            "orca"
        } else {
            client
        };
        if !root.exists() {
            roots[key] = "missing".into();
            continue;
        }
        let found = match census {
            Some(since) => recent(&root, client, since),
            None => paths(&root, client, |_| true).map(|logs| (logs, 0)),
        };
        let Ok((logs, over)) = found else {
            roots[key] = "unreadable".into();
            continue;
        };
        left_out += over;
        roots[key] = "present".into();
        for path in logs {
            match measure(client, &path) {
                Ok((report, d, state)) if !report.batch.truncated => {
                    visit(client, &path, report.batch.usage, d, state)
                }
                _ => unreadable += 1,
            }
        }
    }
    let root = home.join(".gemini/antigravity-cli");
    let db = root.join("conversation_summaries.db");
    roots["agy"] = match reader::agy_bindings(&db) {
        Ok(bindings) => {
            for binding in bindings {
                if census.is_some() && !binding.child {
                    continue;
                }
                let name = if census.is_some() {
                    "transcript_full.jsonl"
                } else {
                    "transcript.jsonl"
                };
                let path = root
                    .join("brain")
                    .join(&binding.id)
                    .join(".system_generated/logs")
                    .join(name);
                match measure("agy", &path) {
                    Ok((report, mut d, state)) if !report.batch.truncated => {
                        d.session = Some(binding.id);
                        d.cwd = binding.workspaces.first().map(PathBuf::from);
                        if binding.child {
                            d.role = Some("subagent")
                        }
                        visit("agy", &path, report.batch.usage, d, state)
                    }
                    _ => unreadable += 1,
                }
            }
            "present"
        }
        Err(_) if !db.exists() => "missing",
        _ => "unreadable",
    }
    .into();
    let mut coverage = json!({"source_roots":roots,"unreadable_files":unreadable});
    if census.is_some() {
        coverage["left_out_files"] = left_out.into();
    }
    coverage
}

pub(crate) fn run(m: &ArgMatches) -> Result<Value, String> {
    let home = home(m)?;
    let filter = m.get_one::<String>("client");
    let session = m.get_one::<String>("session");
    let (u, count, coverage) = totals(
        &home,
        filter.map(String::as_str),
        session.map(String::as_str),
    )?;
    Ok(
        json!({"sessions":count,"input":u.input,"output":u.output,"cache_read":u.cache_read,"cache_write":u.cache_write,"coverage":coverage}),
    )
}

pub(crate) fn totals(
    home: &Path,
    filter: Option<&str>,
    session: Option<&str>,
) -> Result<(Usage, usize, Value), String> {
    if filter.is_some_and(|s| !matches!(s, "codex" | "claude" | "agy" | "opencode")) {
        return Err("unknown client".into());
    }
    let mut totals = [None::<u64>; 4];
    let mut count = 0;
    let mut invalid = false;
    let mut add = |u: Usage| {
        count += 1;
        for (sum, n) in totals
            .iter_mut()
            .zip([u.input, u.output, u.cache_read, u.cache_write])
        {
            if let Some(n) = n {
                *sum = sum.unwrap_or(0).checked_add(n);
                invalid |= sum.is_none();
            }
        }
    };
    let coverage = scan(
        home,
        None,
        |(), _, _, _| (),
        |client, path, u, d, ()| {
            if filter.is_some_and(|f| f != client) {
                return;
            }
            if session.is_some_and(|id| {
                d.session.as_deref() != Some(id) && path.file_stem() != Some(id.as_ref())
            }) {
                return;
            }
            add(u)
        },
    );
    if filter.is_some_and(|s| s == "opencode") {
        let db = home.join(".local/share/opencode/opencode.db");
        let id = session.ok_or("OpenCode needs --session")?;
        let mut cursor = vec![];
        for _ in 0..64 {
            let batch = reader::opencode_session(&db, id, &cursor, usize::MAX)
                .map_err(|_| "unavailable OpenCode session")?;
            if !batch.truncated {
                add(batch.usage);
                break;
            }
            if batch.cursor == cursor {
                return Err("incomplete session".into());
            }
            cursor = batch.cursor;
        }
    }
    if invalid || (session.is_some() && count != 1) {
        return Err("unknown or ambiguous usage".into());
    }
    let [input, output, cache_read, cache_write] = totals;
    Ok((
        Usage {
            input,
            output,
            cache_read,
            cache_write,
        },
        count,
        coverage,
    ))
}
