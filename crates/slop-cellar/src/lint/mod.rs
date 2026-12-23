use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["cellar", "lint"],
    flags: &[("area", 1), ("shallow", 0)],
}];

use crate::repo::{Repo, Result, fail, usage};
use regex::Regex;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static LINKS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[([^\]]+)\]\]|\[[^\]]*\]\(([^)]+)\)").unwrap());
static NUMBERED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+) \([1-9][0-9]*\)(\.[^.]+)$").unwrap());
static ASIDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+)\.sync-conflict-[^.]+(.*)$").unwrap());

pub(crate) fn files(dir: &Path, all: &mut Vec<PathBuf>) -> Result<()> {
    for entry in dir.read_dir()? {
        let e = entry?;
        if e.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let kind = e.file_type()?;
        if kind.is_dir() {
            files(&e.path(), all)?
        } else if kind.is_file() {
            all.push(e.path())
        }
    }
    Ok(())
}

/// A sync that puts the older text of a note aside ends with success. Only the copy shows it.
pub(crate) fn tell_copies(root: &Path) {
    let mut dirs = vec![root.to_owned()];
    let mut all = Vec::new();
    // A folder that cannot be read must not hide the copies in the others, so `files` is no help.
    while let Some(dir) = dirs.pop() {
        for e in dir.read_dir().into_iter().flatten().flatten() {
            match e.file_type() {
                _ if e.file_name() == ".git" || e.file_name() == ".obsidian" => {}
                Ok(kind) if kind.is_dir() => dirs.push(e.path()),
                Ok(kind) if kind.is_file() => all.push(e.path()),
                _ => {}
            }
        }
    }
    for copy in all {
        let name = copy.file_name().unwrap_or_default().to_string_lossy();
        let Some(m) = ASIDE.captures(&name) else {
            continue;
        };
        let note = copy.with_file_name(format!("{}{}", &m[1], &m[2]));
        let short = |p: &Path| {
            let p = p.strip_prefix(root).unwrap_or(p).to_string_lossy();
            p.replace(char::is_control, "?")
        };
        let quote = |p: &Path| p.to_string_lossy().replace('\'', r"'\''");
        let command = match copy.to_str() {
            // An empty base keeps every line of both. A base with one side's edit would revert it.
            Some(path) if !path.contains(char::is_control) => format!(
                "git merge-file --union '{}' /dev/null '{}'",
                quote(&note),
                quote(&copy)
            ),
            _ => "none, the path has special characters, so merge by hand".into(),
        };
        let _ = writeln!(
            std::io::stderr(),
            "{} can lack lines, the sync put another version aside in {}. Merge with the command at the end, look at the result (a changed line stands twice, a deleted line is back), commit the note, then remove the copy. If the command fails, keep the copy. This message ends when the copy is gone. Command: {command}",
            short(&note),
            short(&copy)
        );
    }
}

fn strip(text: &str) -> Cow<'_, str> {
    if !text.contains('`') && !text.contains("~~~") {
        return Cow::Borrowed(text);
    }
    let mut fence = None;
    let mut clean = String::with_capacity(text.len());
    for line in text.lines() {
        let start = line.trim_start();
        if start.starts_with("```") || start.starts_with("~~~") {
            let token = &start[..3];
            if fence == Some(token) {
                fence = None
            } else if fence.is_none() {
                fence = Some(token)
            }
        } else if fence.is_none() {
            for piece in line.split('`').step_by(2) {
                clean.push_str(piece)
            }
            clean.push('\n');
        }
    }
    Cow::Owned(clean)
}

fn extract_headings(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    for line in strip(text).lines() {
        let line = line.trim_start();
        let s = line.trim_start_matches('#');
        if line.starts_with('#') && s.starts_with(' ') {
            let name = s.trim_matches([' ', '#']).to_lowercase();
            let slug = name
                .split_whitespace()
                .map(|w| {
                    w.chars()
                        .filter(|c| c.is_alphanumeric() || *c == '-')
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("-");
            out.insert(name);
            out.insert(slug);
        }
    }
    out
}

fn resolve_candidate(
    base: &Path,
    rel: &str,
    root: &Path,
    known: &HashSet<&Path>,
    canon_cache: &mut HashMap<OsString, Option<PathBuf>>,
) -> Option<PathBuf> {
    if rel.ends_with('/') {
        return None;
    }
    let candidate = base.join(rel);
    // `root` is canonical and `known` holds only real non-symlink files walked from `root`.
    // Only a path with no empty, `.` or `..` segments matches `known` iff canonicalize() would.
    if !rel.is_empty()
        && !rel.split('/').any(|s| matches!(s, "" | "." | ".."))
        && known.contains(candidate.as_path())
    {
        return Some(candidate);
    }
    let key = candidate.as_os_str().to_os_string();
    canon_cache
        .entry(key)
        .or_insert_with(|| {
            // macOS stat/realpath can accept a trailing slash on a file or symlink target.
            let mut cur = candidate.clone();
            for _ in 0..40 {
                let Ok(target) = std::fs::read_link(&cur) else {
                    break;
                };
                if target.as_os_str().as_encoded_bytes().ends_with(b"/") {
                    return None;
                }
                cur = if target.is_absolute() {
                    target
                } else {
                    cur.parent()?.join(target)
                };
            }
            if !candidate.metadata().is_ok_and(|m| m.is_file()) {
                return None;
            }
            candidate
                .canonicalize()
                .ok()
                .filter(|p| p.starts_with(root) && p.is_file())
        })
        .clone()
}

pub(crate) fn run(r: &Repo, args: &[&str]) -> Result<String> {
    let root = r.root.canonicalize()?;
    let (area, shallow) = match args {
        [] => (root.clone(), false),
        ["--area", name] | ["--area", name, "--shallow"] | ["--shallow", "--area", name] => {
            if Path::new(name).is_absolute()
                || name.split('/').any(|p| p == "..")
                || name.chars().any(char::is_control)
            {
                return Err(usage());
            }
            let dir = root.join(name).canonicalize().map_err(|_| usage())?;
            if !dir.is_dir() || !dir.starts_with(&root) || dir == root {
                return Err(usage());
            }
            (dir, args.len() == 3)
        }
        _ => return Err(usage()),
    };
    let mut all = Vec::new();
    files(&root, &mut all)?;
    all.sort();
    let known: HashSet<&Path> = all.iter().map(PathBuf::as_path).collect();
    let mut by_name: HashMap<String, (usize, &Path)> = HashMap::with_capacity(all.len());
    for (idx, p) in all.iter().enumerate() {
        if let Some(name) = p.file_name() {
            by_name
                .entry(name.to_string_lossy().to_ascii_lowercase())
                .or_insert((idx, p.as_path()));
        }
    }
    let mut canon_cache: HashMap<OsString, Option<PathBuf>> = HashMap::new();
    let mut headings: HashMap<PathBuf, Option<HashSet<String>>> = HashMap::new();
    let mut problems = Vec::new();
    for note in &all {
        if !note.starts_with(&area) || shallow && note.parent() != Some(&area) {
            continue;
        }
        let name = note.file_name().unwrap().to_string_lossy();
        let label = note.strip_prefix(&root).unwrap().display();
        if name.contains(".sync-conflict-")
            || NUMBERED
                .captures(&name)
                .is_some_and(|m| note.with_file_name(format!("{}{}", &m[1], &m[2])).is_file())
        {
            problems.push(format!("{label}: conflict or numbered copy"));
        }
        if !name.ends_with(".md") {
            continue;
        }
        let raw = crate::drive::read(note, 16 * 1024 * 1024)?;
        let text = strip(&raw);
        let note_dir = note.parent().unwrap();
        for cap in LINKS.captures_iter(&text) {
            let wiki = cap.get(1).is_some();
            let raw_dest = cap
                .get(1)
                .or_else(|| cap.get(2))
                .unwrap()
                .as_str()
                .split('|')
                .next()
                .unwrap()
                .trim_end_matches('\\')
                .trim();
            let dest: Cow<'_, str> = if raw_dest.contains("%20") {
                Cow::Owned(raw_dest.replace("%20", " "))
            } else {
                Cow::Borrowed(raw_dest)
            };
            if !wiki && dest.contains(':') {
                continue;
            }
            let (file, part) = dest.split_once('#').unwrap_or((&dest, ""));
            let mut found = if file.is_empty() {
                Some(note.clone())
            } else {
                None
            };
            if found.is_none() && !file.ends_with('/') {
                let with_md = format!("{file}.md");
                'search: for base in [note_dir, root.as_path()] {
                    for rel in [file, with_md.as_str()] {
                        if let Some(p) =
                            resolve_candidate(base, rel, &root, &known, &mut canon_cache)
                        {
                            found = Some(p);
                            break 'search;
                        }
                    }
                }
            }
            if found.is_none() && wiki && !file.contains('/') {
                let lower = file.to_ascii_lowercase();
                let exact = by_name.get(&lower);
                let md = by_name.get(&format!("{lower}.md"));
                found = match (exact, md) {
                    (Some(&(i, p)), Some(&(j, q))) => {
                        Some(if i <= j { p } else { q }.to_path_buf())
                    }
                    (Some(&(_, p)), None) | (None, Some(&(_, p))) => Some(p.to_path_buf()),
                    (None, None) => None,
                };
            }
            let unresolved = match found {
                None => true,
                Some(p) if !part.is_empty() && p.extension().is_some_and(|s| s == "md") => {
                    let wanted = part.to_lowercase();
                    let set = headings.entry(p.clone()).or_insert_with(|| {
                        crate::drive::read(&p, 16 * 1024 * 1024)
                            .ok()
                            .map(|s| extract_headings(&s))
                    });
                    !set.as_ref().is_some_and(|s| s.contains(&wanted))
                }
                Some(_) => false,
            };
            if unresolved {
                problems.push(format!("{label}: unresolved link {dest}"));
            }
        }
    }
    if !problems.is_empty() {
        return Err(fail(&problems.join("\n")));
    }
    Ok("no broken links or copies\n".into())
}
