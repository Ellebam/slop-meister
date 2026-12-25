//! One repeated problem with its change, its task and a made-up project.
use super::numbers::Number;
use serde::{Deserialize, Serialize};
use slop_core::api::hex;
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};

const TEXT: u64 = 64 * 1024;
const PROJECT_FILES: usize = 200;
const PROJECT_BYTES: u64 = 1024 * 1024;
/// A shorter quote can stand in any text.
const QUOTE_CHARS: usize = 20;
/// Notes stay below this size, because agents read them on demand.
const NOTE_BYTES: usize = 8192;
/// An agent reads this file of the made-up project at its start.
pub(super) const START: &str = "AGENTS.md";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Quote {
    pub source: String,
    pub text: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Expect {
    pub file: String,
    pub has: Vec<String>,
    #[serde(default)]
    pub lacks: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Case {
    pub problem: String,
    pub quotes: Vec<Quote>,
    /// The real file that a yes changes.
    pub target: PathBuf,
    /// The file of the made-up project that plays the target.
    pub file: String,
    pub old: String,
    pub new: String,
    pub task: String,
    pub expect: Vec<Expect>,
    pub number: Number,
}

/// A path that stays inside the folder it is joined to.
fn inside(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Reads a plain file as it is. It follows no link and changes no access right.
pub(super) fn text(path: &Path) -> Result<String, String> {
    use rustix::fs::OFlags;
    let bad = |e: String| format!("cannot read {}: {e}", path.display());
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
        .open(path)
        .map_err(|e| bad(e.to_string()))?;
    let meta = file.metadata().map_err(|e| bad(e.to_string()))?;
    if !meta.is_file() || meta.len() > TEXT {
        return Err(bad("no plain file up to 64 KiB".into()));
    }
    let mut found = String::new();
    file.take(TEXT)
        .read_to_string(&mut found)
        .map_err(|e| bad(e.to_string()))?;
    Ok(found)
}

/// Replaces the one place that holds the old text.
pub(super) fn replace(text: &str, old: &str, new: &str) -> Result<String, String> {
    match text.matches(old).count() {
        1 => Ok(text.replacen(old, new, 1)),
        n => Err(format!(
            "the old text stands {n} times in the file, not once"
        )),
    }
}

/// Text that every agent loads at its start. A file that is no known note counts as such text.
fn start_text(target: &Path, before: &str, old: &str) -> bool {
    let vault = std::env::var_os("SLOPMEISTER_VAULT")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".slopmeister/vault")));
    let note = vault.and_then(|v| v.canonicalize().ok()).is_some_and(|v| {
        ["fields", "knowledge"]
            .iter()
            .any(|dir| target.starts_with(v.join(dir)))
    });
    let skill = target
        .parent()
        .and_then(Path::parent)
        .is_some_and(|dir| dir.ends_with("skills"));
    // The header of a skill is in the list that each agent gets.
    let header = target.ends_with("SKILL.md")
        && before
            .match_indices("\n---\n")
            .next()
            .is_none_or(|(end, _)| before.find(old).is_none_or(|at| at < end + 5));
    !(note || skill) || header
}

/// The text of the real file. Only an instruction or note of the user can be a target.
pub(super) fn target(path: &Path) -> Result<String, String> {
    let own = rustix::process::getuid().as_raw();
    if path.extension().is_none_or(|e| e != "md")
        || path.canonicalize().ok().as_deref() != Some(path)
        || path
            .metadata()
            .map_or(true, |m| m.uid() != own || m.nlink() != 1)
    {
        return Err(format!(
            "the target must be an own .md file, named by its full path without a link: {}",
            path.display()
        ));
    }
    text(path)
}

/// The real file after the change, when the change is allowed.
fn changed(path: &Path, old: &str, new: &str) -> Result<(String, String), String> {
    let before = target(path)?;
    let after = replace(&before, old, new).map_err(|e| format!("target: {e}"))?;
    if after.len() > before.len() {
        if start_text(path, &before, old) {
            return Err(format!(
                "the change adds {} bytes to text that every agent loads at its start",
                after.len() - before.len()
            ));
        }
        if after.len() > NOTE_BYTES {
            return Err(format!("the note would pass {NOTE_BYTES} bytes"));
        }
    }
    Ok((before, after))
}

/// A character that a question shows as nothing, as a space or as another line break.
fn hidden(c: char) -> bool {
    // The escaped form is longer for every character that a page does not print. The last ones are blank letters.
    !matches!(c, '\n' | '\t' | '"' | '\'' | '\\') && c.escape_debug().len() > 1
        || matches!(
            c,
            '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}'
        )
}

fn files(dir: &Path, found: &mut Vec<PathBuf>, bytes: &mut u64) -> Result<(), String> {
    let bad = |e: std::io::Error| format!("cannot read the made-up project: {e}");
    if fs::symlink_metadata(dir).map_err(bad)?.is_symlink() {
        return Err("the made-up project is a link".into());
    }
    for entry in fs::read_dir(dir).map_err(bad)? {
        let entry = entry.map_err(bad)?;
        let kind = entry.file_type().map_err(bad)?;
        let git = entry.file_name() == ".git";
        if kind.is_dir() && !git {
            files(&entry.path(), found, bytes)?;
        } else if kind.is_file() && !git {
            *bytes += entry.metadata().map_err(bad)?.len();
            found.push(entry.path());
        } else {
            return Err("the made-up project holds a link, a Git folder or a special file".into());
        }
        if found.len() > PROJECT_FILES || *bytes > PROJECT_BYTES {
            return Err("the made-up project is over 200 files or 1 MiB".into());
        }
    }
    Ok(())
}

/// Copies a small folder of plain files with their access rights.
pub(super) fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let mut found = Vec::new();
    files(from, &mut found, &mut 0)?;
    let bad = |e: std::io::Error| format!("cannot copy the made-up project: {e}");
    for file in found {
        let path = to.join(file.strip_prefix(from).map_err(|e| e.to_string())?);
        fs::create_dir_all(path.parent().ok_or("no folder")?).map_err(bad)?;
        fs::copy(file, path).map_err(bad)?;
    }
    Ok(())
}

pub(super) fn usable(expect: &[Expect]) -> Result<(), String> {
    if !expect.iter().all(|e| inside(&e.file)) {
        return Err("a file must stay inside the made-up project".into());
    }
    if expect
        .iter()
        .all(|e| e.has.iter().all(|s| s.trim().is_empty()))
    {
        return Err("expect names no text that a solved task has".into());
    }
    Ok(())
}

pub(super) fn solved(expect: &[Expect], dir: &Path) -> bool {
    expect.iter().all(|e| {
        text(&dir.join(&e.file)).is_ok_and(|found| {
            e.has.iter().all(|s| found.contains(s)) && !e.lacks.iter().any(|s| found.contains(s))
        })
    })
}

impl Case {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let case: Self = serde_json::from_str(&text(&dir.join("case.json"))?)
            .map_err(|e| format!("invalid case.json: {e}"))?;
        for (name, value) in [
            ("problem", &case.problem),
            ("old", &case.old),
            ("new", &case.new),
            ("task", &case.task),
        ] {
            if value.trim().is_empty() {
                return Err(format!("case.json: {name} is empty"));
            }
        }
        if [&case.old, &case.new].iter().any(|t| t.trim_end() != **t) {
            return Err("case.json: old and new must end with a visible character, because the question cannot show another end".into());
        }
        let target = case.target.to_string_lossy();
        for (name, value) in [("target", &*target), ("old", &case.old), ("new", &case.new)] {
            // The question shows the target in one line.
            let hides = |c: &char| hidden(*c) || name == "target" && matches!(c, '\n' | '\t');
            if let Some(c) = value.chars().find(hides) {
                return Err(format!(
                    "case.json: {name} holds {}, which the question cannot show",
                    c.escape_unicode()
                ));
            }
        }
        if case.old == case.new {
            return Err("case.json: old and new are the same".into());
        }
        if !inside(&case.file) {
            return Err("case.json: a file must stay inside the made-up project".into());
        }
        usable(&case.expect).map_err(|e| format!("case.json: {e}"))?;
        case.lines(dir)?;
        case.change()?;
        let project = dir.join("project");
        files(&project, &mut Vec::new(), &mut 0)?;
        replace(&text(&project.join(&case.file))?, &case.old, &case.new)
            .map_err(|e| format!("project: {e}"))?;
        Ok(case)
    }

    /// The evidence, as one digest for each source line that a quote touches. Another wording of the
    /// problem or another cut of the quote stays the same evidence.
    pub fn lines(&self, dir: &Path) -> Result<BTreeSet<String>, String> {
        let mut different = BTreeSet::new();
        let mut lines = BTreeSet::new();
        for quote in &self.quotes {
            let part = quote.text.trim();
            if !inside(&quote.source) || part.chars().count() < QUOTE_CHARS {
                return Err(format!("unusable quote from {}", quote.source));
            }
            let source = text(&dir.join("sources").join(&quote.source))?;
            let at = source
                .find(part)
                .ok_or_else(|| format!("the quote does not stand in {}", quote.source))?;
            let end = at + part.len();
            let begin = source[..at].rfind('\n').map_or(0, |n| n + 1);
            let end = source[end..].find('\n').map_or(source.len(), |n| end + n);
            let touched = source[begin..end].lines().map(str::trim);
            lines.extend(touched.filter(|l| !l.is_empty()).map(hex::sha256));
            different.insert(source);
        }
        if different.len() < 2 {
            return Err("the problem needs quotes from two different sources".into());
        }
        Ok(lines)
    }

    /// The real file before and after the change.
    pub fn change(&self) -> Result<(String, String), String> {
        changed(&self.target, &self.old, &self.new)
    }

    /// Copies the made-up project, with the new text or as it is.
    pub fn copy(&self, dir: &Path, to: &Path, new: bool) -> Result<(), String> {
        copy(&dir.join("project"), to)?;
        if new {
            let bad = |e: std::io::Error| format!("cannot copy the made-up project: {e}");
            let path = to.join(&self.file);
            let after = replace(&text(&path)?, &self.old, &self.new)?;
            fs::write(path, after).map_err(bad)?;
        }
        Ok(())
    }
}

#[test]
fn only_characters_that_a_question_shows_pass() {
    for c in "aÄß→…–\"'\\`\n\t 😀".chars() {
        assert!(!hidden(c), "{c:?}");
    }
    for c in "\0\r\u{7f}\u{85}\u{a0}\u{ad}\u{308}\u{200b}\u{200d}\u{202e}\u{2028}\u{2066}\u{3000}\u{3164}\u{fe0f}\u{feff}\u{e0041}".chars() {
        assert!(hidden(c), "{c:?}");
    }
}
