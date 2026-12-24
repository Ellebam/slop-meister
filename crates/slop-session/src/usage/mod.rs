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
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[cfg(test)]
type Hook = Option<Box<dyn FnMut()>>;
#[cfg(test)]
thread_local! {
    /// What another program does between two tries. A test sets it.
    pub(crate) static BETWEEN_TRIES: std::cell::RefCell<Hook> = const { std::cell::RefCell::new(None) };
}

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
/// A census must read a year of logs, a lookup only needs to find one session.
const MAX_CENSUS_ENTRIES: usize = 200_000;
pub(crate) const ROOTS: [(&str, &str); 3] = [
    ("claude", ".claude/projects"),
    ("codex", ".codex/sessions"),
    ("codex", ".orca/runtime/.codex/sessions"),
];

/// The logs of one client without those of workflow helpers.
pub(crate) fn paths(
    root: &Path,
    client: &str,
    include: impl Fn(&Path) -> bool,
) -> Result<Vec<PathBuf>, String> {
    let files = inventory(root, client, false, MAX_FILES * 4, include)?;
    if files.len() > MAX_FILES {
        return Err("too many session files".into());
    }
    Ok(files)
}

/// The logs written since a time, and how many of them exceed the file limit.
/// Helper logs go first, so that they never push out a main log. Then those written first stay,
/// because a later log can lie wholly after the asked interval.
fn recent(root: &Path, client: &str, since: i128) -> Result<(Vec<PathBuf>, usize), String> {
    let mut files: Vec<_> = inventory(root, client, true, MAX_CENSUS_ENTRIES, |_| true)?
        .into_iter()
        .filter_map(|p| {
            // A log without a readable time stays, so the reader reports it.
            let time = p.metadata().map_or(since, |m| {
                i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec())
            });
            (time >= since).then(|| (reader::helper_of(&p).is_some(), time, p))
        })
        .collect();
    files.sort();
    let left_out = files.len().saturating_sub(MAX_FILES);
    files.truncate(MAX_FILES);
    let mut files: Vec<_> = files.into_iter().map(|(_, _, p)| p).collect();
    files.sort();
    Ok((files, left_out))
}

/// The main logs of one Claude session in all project folders.
/// Only a project folder holds them, so no folder below is searched. A link is no log.
pub(crate) fn session_logs(root: &Path, session: &str) -> Result<Vec<PathBuf>, String> {
    if !slop_core::api::validate::is_uuid_lower(session) {
        return Err("invalid session number".into());
    }
    if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("invalid log directory".into());
    }
    let mut files = Vec::new();
    for (seen, entry) in fs::read_dir(root)
        .map_err(|_| "cannot list logs")?
        .enumerate()
    {
        if seen >= MAX_FILES * 4 {
            return Err("session inventory too large".into());
        }
        let entry = entry.map_err(|_| "cannot list log")?;
        if !entry
            .file_type()
            .map_err(|_| "invalid session path")?
            .is_dir()
        {
            continue;
        }
        let project = entry.path();
        let log = project.join(format!("{session}.jsonl"));
        match log.symlink_metadata() {
            Ok(m) if m.is_file() => files.push(log),
            Ok(_) => (),
            // A folder that was moved meanwhile can hold the log at its new place.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && project.is_dir() => (),
            Err(_) => return Err("cannot search a project".into()),
        }
    }
    Ok(files)
}

/// A folder went away while it was listed. The next listing finds what was moved.
const MOVED: &str = "a log folder moved";

/// Read a source up to three times while it is busy. Nothing else gets better in a moment.
fn settled<T, E: PartialEq>(busy: E, mut read: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    for _ in 0..2 {
        match read() {
            Err(e) if e == busy => std::thread::sleep(std::time::Duration::from_millis(25)),
            result => return result,
        }
        #[cfg(test)]
        if let Some(act) = BETWEEN_TRIES.take().as_mut() {
            act()
        }
    }
    read()
}

/// Only an absent path is missing. A broken link and a closed folder are not.
fn missing(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

fn inventory(
    root: &Path,
    client: &str,
    workflows: bool,
    limit: usize,
    include: impl Fn(&Path) -> bool,
) -> Result<Vec<PathBuf>, String> {
    let mut queue = vec![(root.to_owned(), 0)];
    let mut files = Vec::new();
    let mut seen = 0;
    let failed = |e: io::Error, error| match e.kind() {
        ErrorKind::NotFound => MOVED,
        _ => error,
    };
    while let Some((dir, depth)) = queue.pop() {
        let meta = dir.symlink_metadata();
        if !meta
            .map_err(|e| failed(e, "invalid log directory"))?
            .is_dir()
        {
            return Err("invalid log directory".into());
        }
        for entry in fs::read_dir(dir).map_err(|e| failed(e, "cannot list logs"))? {
            seen += 1;
            if seen > limit {
                return Err("session inventory too large".into());
            }
            let entry = entry.map_err(|e| failed(e, "cannot list log"))?;
            let ty = entry.file_type().map_err(|_| "invalid session path")?;
            let p = entry.path();
            let name = entry.file_name();
            // Claude keeps <project>/<session>.jsonl, and helper logs in <project>/<session>/subagents/
            // and its workflows/<run>/. Tool output lies beside them and can be much more.
            let enter = match (client, depth) {
                ("claude", 2) => name == "subagents",
                ("claude", 3) => workflows && name == "workflows",
                ("claude", _) => depth < 5,
                _ => depth < 4,
            };
            if ty.is_dir() && enter {
                queue.push((p, depth + 1))
            } else if ty.is_file()
                && p.extension().is_some_and(|s| s == "jsonl")
                && match (client, depth) {
                    ("claude", 1) => true,
                    ("claude", 3 | 5) => name.to_string_lossy().starts_with("agent-"),
                    ("codex", _) => name.to_string_lossy().starts_with("rollout-"),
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
        if missing(&root) {
            roots[key] = "missing".into();
            continue;
        }
        let found = settled(MOVED.into(), || match census {
            Some(since) => recent(&root, client, since),
            // A helper log carries the session number of its parent. The usage of one session
            // stays unknown with direct helpers, those of a workflow stay out.
            None => paths(&root, client, |_| true).map(|logs| (logs, 0)),
        });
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
    roots["agy"] = match settled(ErrorKind::ResourceBusy, || reader::agy_bindings(&db)) {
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
        Err(_) if missing(&db) => "missing",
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

#[test]
fn a_claude_lookup_takes_only_a_plain_session_number_and_a_real_log() {
    const SESSION: &str = "00000000-0000-4000-8000-000000000001";
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("demo");
    fs::create_dir(&project).unwrap();
    let log = project.join(format!("{SESSION}.jsonl"));
    fs::write(&log, "").unwrap();
    assert_eq!(
        session_logs(root.path(), SESSION).unwrap(),
        std::slice::from_ref(&log)
    );
    for session in [
        "",
        "agent-1",
        &format!("../demo/{SESSION}"),
        &format!("{SESSION}.jsonl"),
    ] {
        assert!(session_logs(root.path(), session).is_err());
    }
    // Neither a linked project nor a linked log is one.
    std::os::unix::fs::symlink(&project, root.path().join("linked")).unwrap();
    let real = root.path().join("real.jsonl");
    fs::rename(&log, &real).unwrap();
    assert!(session_logs(root.path(), SESSION).unwrap().is_empty());
    std::os::unix::fs::symlink(&real, &log).unwrap();
    assert!(session_logs(root.path(), SESSION).unwrap().is_empty());
}

#[test]
fn the_usage_view_never_enters_the_folders_of_workflows() {
    // The home itself can lie below folders of the same names.
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("subagents/workflows/home");
    let session = root.join("demo/main");
    let run = session.join("subagents/workflows/wf_1");
    fs::create_dir_all(&run).unwrap();
    let logs = [
        session.join("subagents/agent-1.jsonl"),
        session.with_extension("jsonl"),
    ];
    for log in &logs {
        fs::write(log, "").unwrap();
    }
    for n in 0..=MAX_FILES * 4 {
        fs::write(run.join(format!("agent-{n}.jsonl")), "").unwrap();
    }
    assert_eq!(paths(&root, "claude", |_| true), Ok(logs.to_vec()));
    // The folders demo, main and subagents and both logs. One entry over the limit refuses.
    let walk = |limit| inventory(&root, "claude", false, limit, |_| true);
    assert!(walk(6).is_ok());
    assert!(walk(5).is_err());
}

#[test]
fn a_folder_that_moves_while_it_is_listed_is_listed_again() {
    let home = tempfile::tempdir().unwrap();
    let [first, second, moved] = ["a", "b", "c"].map(|name| home.path().join(name));
    for project in [&first, &second] {
        fs::create_dir(project).unwrap();
        fs::write(project.join("main.jsonl"), "").unwrap();
    }
    // Both folders are known before either is read, so the other one always goes too early.
    let read = || {
        paths(home.path(), "claude", |log| {
            if !moved.exists() {
                let other = [&first, &second].map(|p| (!log.starts_with(p)).then_some(p));
                fs::rename(other.into_iter().flatten().next().unwrap(), &moved).unwrap();
            }
            true
        })
    };
    let mut tries = 0;
    let logs = settled(MOVED.into(), || {
        tries += 1;
        read()
    });
    assert_eq!((logs.unwrap().len(), tries), (2, 2));
    // What stays busy is given up after three tries, any other error at once.
    for (error, expected) in [("busy", 3), ("too large", 1)] {
        tries = 0;
        let last = settled("busy", || {
            tries += 1;
            Err::<(), _>(error)
        });
        assert_eq!((last, tries), (Err(error), expected));
    }
}
