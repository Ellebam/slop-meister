use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["cellar", "questions"],
    flags: &[
        ("set", 1),
        ("out", 1),
        ("revision", 1),
        ("model", 1),
        ("vault", 1),
        ("only", 1),
    ],
}];

use crate::repo::{Repo, Result, fail, usage};
use serde_json::Value;
use std::{collections::BTreeSet, fs, io::Write, path::Path, time::Duration};

fn cells(line: &str) -> Vec<&str> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(str::trim)
        .collect()
}
fn terms(text: &str) -> impl Iterator<Item = &str> {
    text.split(';').map(str::trim).filter(|s| !s.is_empty())
}
fn field(path: &Path) -> Option<&str> {
    path.strip_prefix("fields").ok()?.iter().next()?.to_str()
}
fn read(path: &Path) -> Result<String> {
    crate::drive::read(path, 16 * 1024 * 1024)
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
}

pub(crate) fn run(r: &Repo, args: &[&str]) -> Result<String> {
    let [action @ ("check" | "run"), rest @ ..] = args else {
        return Err(usage());
    };
    if rest.len() % 2 != 0
        || rest.as_chunks::<2>().0.iter().any(|p| {
            !matches!(
                p[0],
                "--set" | "--revision" | "--vault" | "--out" | "--only" | "--model"
            )
        })
    {
        return Err(usage());
    }
    let opt = |name| {
        rest.as_chunks::<2>()
            .0
            .iter()
            .find(|p| p[0] == name)
            .map(|p| p[1])
    };
    let root = r.root.canonicalize()?;
    if let Some(path) = opt("--vault")
        && Path::new(path).canonicalize()? != root
    {
        return Err(usage());
    }
    let index = read(&root.join("fields/_INDEX.md"))?;
    let mut clients = Vec::new();
    let mut active = false;
    for line in index.lines() {
        if let Some(header) = line.strip_prefix("## ") {
            active = ["engagements", "paperwork", "archived"]
                .iter()
                .any(|h| header.trim().to_lowercase().starts_with(h))
        }
        if active
            && line.starts_with('|')
            && let [name, key, ..] = cells(line).as_slice()
            && valid_id(key)
        {
            clients.push((*name, *key))
        }
    }
    if clients.is_empty() {
        return Err(fail("missing client index"));
    }
    let set = root.join(opt("--set").ok_or_else(usage)?).canonicalize()?;
    let relative = set.strip_prefix(&root).map_err(|_| usage())?;
    if relative.components().count() < 3
        || relative.starts_with("fields") && relative.components().count() < 4
    {
        return Err(fail("use a dedicated question folder"));
    }
    let owner = field(relative).filter(|id| clients.iter().any(|(_, key)| key == id));
    clients.retain(|(_, key)| Some(*key) != owner);
    let excluded = |path: &Path| {
        path.starts_with("_archived")
            || field(path).is_some_and(|id| clients.iter().any(|(_, key)| *key == id))
    };
    let text = read(&set)?;
    let mut ids = BTreeSet::new();
    let mut rows = Vec::new();
    active = false;
    for line in text.lines() {
        if !line.starts_with('|') {
            active = false;
            continue;
        }
        let row = cells(line);
        if !active {
            active = row
                == [
                    "id", "field", "kind", "question", "expect", "reject", "sources",
                ];
            continue;
        }
        if line.chars().all(|c| "|-: ".contains(c)) {
            continue;
        }
        let [id, key, kind, question, expect, reject, sources] = row.as_slice() else {
            return Err(fail("malformed question"));
        };
        if !ids.insert(*id)
            || id.is_empty()
            || question.is_empty()
            || owner.is_some_and(|v| v != *key)
            || clients.iter().any(|(_, v)| v == key)
            || !matches!(*kind, "one" | "two" | "none" | "superseded")
            || *kind != "none" && (sources.is_empty() || expect.is_empty())
            || *kind == "none" && !sources.is_empty()
            || *kind == "superseded" && reject.is_empty()
        {
            return Err(fail("invalid question or field"));
        }
        let mut notes = BTreeSet::new();
        for source in terms(sources) {
            let (path, heading) = source.split_once('#').ok_or_else(usage)?;
            let path = root.join(path).canonicalize()?;
            let rel = path.strip_prefix(&root).map_err(|_| usage())?;
            if excluded(rel)
                || owner.is_some() && field(rel) != owner
                || !read(&path)?.lines().any(|line| {
                    line.starts_with('#') && line.trim_matches(['#', ' ']) == heading.trim()
                })
            {
                return Err(fail("invalid question source"));
            }
            notes.insert(path);
        }
        if *kind == "two" && notes.len() < 2 {
            return Err(fail("two different notes required"));
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return Err(fail("no question table"));
    }
    if *action == "check" {
        return Ok(format!("total {}\n", rows.len()));
    }
    let out = root.join(opt("--out").ok_or_else(usage)?);
    let revision = opt("--revision").ok_or_else(usage)?;
    let folder = set.parent().ok_or_else(usage)?;
    if out.parent() != Some(folder)
        || out.symlink_metadata().is_ok()
        || revision.chars().any(char::is_control)
    {
        return Err(fail("use a new run note beside the set"));
    }
    let cache = r.state.join("questions");
    if cache.ancestors().any(|p| p.join(".git").exists()) || cache.starts_with(&root) {
        return Err(fail("invalid question cache"));
    }
    fs::create_dir_all(&cache)?;
    let view = tempfile::tempdir_in(cache)?;
    let mut files = Vec::new();
    crate::lint::files(&root, &mut files)?;
    for path in files {
        let rel = path.strip_prefix(&root).map_err(|_| usage())?;
        if excluded(rel)
            || path.starts_with(folder)
            || !(rel.starts_with("knowledge")
                || rel.starts_with("_system")
                || rel == Path::new("README.md")
                || field(rel)
                    .is_some_and(|f| !f.starts_with('_') || matches!(f, "_INDEX.md" | "_template")))
        {
            continue;
        }
        let dest = view.path().join(rel);
        fs::create_dir_all(dest.parent().ok_or_else(usage)?)?;
        fs::copy(path, dest)?;
    }
    let mut report = format!("# Question results\n\nRevision {revision}\n\n");
    let mut counts = [0; 3];
    for row in rows {
        if opt("--only").is_some_and(|ids| !ids.split(',').any(|v| v == row[0])) {
            continue;
        }
        let mut c = std::process::Command::new("claude");
        c.current_dir(view.path()).env_remove("SLOPMEISTER_VAULT").env_remove("SLOP_CELLAR").arg("-p").arg(format!("Use only Read, Grep and Glob in this folder. Cite each section as Source: file#heading or answer exactly NOT IN VAULT if absent. Question: {}",row[3])).args(["--output-format","json","--tools","Read,Grep,Glob","--permission-mode","dontAsk","--strict-mcp-config","--setting-sources","project"]);
        if let Some(model) = opt("--model") {
            c.args(["--model", model]);
        }
        let output = slop_core::process::run(&mut c, Duration::from_secs(600), 4 * 1024 * 1024)?;
        let reply = serde_json::from_slice::<Value>(&output.stdout).unwrap_or_default();
        let answer = reply["result"].as_str().unwrap_or_default().to_lowercase();
        let verdict = if output.code != 0
            || reply["is_error"] != false
            || answer.is_empty()
            || clients.iter().any(|(name, key)| {
                answer.contains(&name.to_lowercase())
                    || answer
                        .split(|c: char| !c.is_alphanumeric() && c != '-')
                        .any(|v| v == *key)
            })
            || !inside(&reply, view.path())
        {
            2
        } else if correct(&row, &answer) {
            0
        } else {
            1
        };
        counts[verdict] += 1;
        report.push_str(&format!(
            "- {} {}\n",
            row[0],
            ["correct", "wrong", "withheld"][verdict]
        ));
    }
    fs::File::create_new(out)?.write_all(report.as_bytes())?;
    Ok(format!(
        "correct {} wrong {} withheld {}\n",
        counts[0], counts[1], counts[2]
    ))
}
fn correct(row: &[&str], answer: &str) -> bool {
    if row[2] == "none" {
        return answer.trim().trim_matches('`') == "not in vault";
    }
    let (sources, text): (Vec<_>, Vec<_>) = answer
        .lines()
        .partition(|s| s.trim().starts_with("source:"));
    let text = text.join("\n");
    terms(row[4]).all(|s| text.contains(&s.to_lowercase()))
        && !terms(row[5]).any(|s| text.contains(&s.to_lowercase()))
        && terms(row[6]).all(|s| {
            sources
                .iter()
                .any(|v| v.trim().trim_start_matches("source:").trim() == s.to_lowercase())
        })
}

fn inside(reply: &Value, view: &Path) -> bool {
    let Some(id) = reply["session_id"].as_str().filter(|s| valid_id(s)) else {
        return false;
    };
    let base = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".claude")
        });
    let Ok(entries) = base.join("projects").read_dir() else {
        return false;
    };
    let Some(data) = entries
        .flatten()
        .find_map(|dir| read(&dir.path().join(format!("{id}.jsonl"))).ok())
    else {
        return false;
    };
    !data.is_empty()
        && data.lines().all(|line| {
            let Ok(event) = serde_json::from_str::<Value>(line) else {
                return false;
            };
            event["message"]["content"].as_array().is_none_or(|parts| {
                parts.iter().all(|part| {
                    if part["type"] != "tool_use" {
                        return true;
                    }
                    let name = part["name"].as_str().unwrap_or_default();
                    matches!(name, "Read" | "Grep" | "Glob")
                        && ["file_path", "path", "pattern"].iter().all(|key| {
                            if *key == "pattern" && name != "Glob" {
                                return true;
                            }
                            part["input"][key].as_str().is_none_or(|path| {
                                !path.starts_with('~')
                                    && !path.split('/').any(|p| p == "..")
                                    && view.join(path).starts_with(view)
                            })
                        })
                })
            })
        })
}
