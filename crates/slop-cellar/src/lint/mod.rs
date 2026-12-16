use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["cellar", "lint"],
    flags: &[("area", 1), ("shallow", 0)],
}];

use crate::repo::{Repo, Result, fail, usage};
use regex::Regex;
use std::path::{Path, PathBuf};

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

fn strip(text: &str) -> String {
    let mut fence = None;
    let mut clean = String::new();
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
    clean
}
fn heading(text: &str, wanted: &str) -> bool {
    strip(text)
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let s = line.trim_start_matches('#');
            (line.starts_with('#') && s.starts_with(' '))
                .then(|| s.trim_matches([' ', '#']).to_lowercase())
        })
        .any(|name| {
            name == wanted.to_lowercase()
                || name
                    .split_whitespace()
                    .map(|s| {
                        s.chars()
                            .filter(|c| c.is_alphanumeric() || *c == '-')
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>()
                    .join("-")
                    == wanted.to_lowercase()
        })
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
    let links = Regex::new(r"\[\[([^\]]+)\]\]|\[[^\]]*\]\(([^)]+)\)").unwrap();
    let numbered = Regex::new(r"^(.+) \([1-9][0-9]*\)(\.[^.]+)$").unwrap();
    let mut problems = Vec::new();
    for note in &all {
        if !note.starts_with(&area) || shallow && note.parent() != Some(&area) {
            continue;
        }
        let name = note.file_name().unwrap().to_string_lossy();
        let label = note.strip_prefix(&root).unwrap().display();
        if name.contains(".sync-conflict-")
            || numbered
                .captures(&name)
                .is_some_and(|m| note.with_file_name(format!("{}{}", &m[1], &m[2])).is_file())
        {
            problems.push(format!("{label}: conflict or numbered copy"));
        }
        if !name.ends_with(".md") {
            continue;
        }
        let text = strip(&crate::drive::read(note, 16 * 1024 * 1024)?);
        for cap in links.captures_iter(&text) {
            let wiki = cap.get(1).is_some();
            let dest = cap
                .get(1)
                .or_else(|| cap.get(2))
                .unwrap()
                .as_str()
                .split('|')
                .next()
                .unwrap()
                .trim_end_matches('\\')
                .trim()
                .replace("%20", " ");
            if !wiki && dest.contains(':') {
                continue;
            }
            let (file, part) = dest.split_once('#').unwrap_or((&dest, ""));
            let mut found = if file.is_empty() {
                Some(note.clone())
            } else {
                None
            };
            for base in [note.parent().unwrap(), &root] {
                for candidate in [base.join(file), base.join(format!("{file}.md"))] {
                    if found.is_none()
                        && let Ok(p) = candidate.canonicalize()
                        && p.starts_with(&root)
                        && p.is_file()
                    {
                        found = Some(p)
                    }
                }
            }
            if found.is_none() && wiki && !file.contains('/') {
                found = all
                    .iter()
                    .find(|p| {
                        p.file_name().is_some_and(|s| {
                            s.eq_ignore_ascii_case(file)
                                || s.to_string_lossy()
                                    .eq_ignore_ascii_case(&format!("{file}.md"))
                        })
                    })
                    .cloned();
            }
            if found.is_none_or(|p| {
                !part.is_empty()
                    && p.extension().is_some_and(|s| s == "md")
                    && !crate::drive::read(&p, 16 * 1024 * 1024).is_ok_and(|s| heading(&s, part))
            }) {
                problems.push(format!("{label}: unresolved link {dest}"));
            }
        }
    }
    if !problems.is_empty() {
        return Err(fail(&problems.join("\n")));
    }
    Ok("no broken links or copies\n".into())
}
