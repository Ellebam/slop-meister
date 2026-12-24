use super::{location, remove::saved};
use crate::{claims::github::Repo, clients::sanitize_text};
use regex::Regex;
use serde_json::Value;
use slop_core::api::{state, validate::is_git_sha};
use slop_spine::ship::git;
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
};

/// Holds the commit whose notes were checked, so that only the first removal is refused.
const MARK: &str = "notes-checked";

/// What a note can say about the finished task.
#[derive(Default)]
struct Trace {
    repository: String,
    numbers: BTreeSet<u64>,
    /// Ticket keys and removed files.
    names: BTreeSet<String>,
}

fn regex(text: &str) -> Result<Regex, String> {
    Regex::new(text).map_err(|_| "invalid note search".into())
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl Trace {
    fn of(ws: &Path, config: &Path, branch: &str) -> Result<Self, String> {
        let mut trace = Self::default();
        // Notes about a repository outside GitHub are not searched.
        let Ok(repo) = Repo::open(ws) else {
            return Ok(trace);
        };
        let (owner, name) = repo.name.split_once('/').ok_or("invalid repository")?;
        trace.repository = name.into();
        // The removal itself refuses an unreadable claim.
        let claim: Value = state::load(&config.join("issue.json")).unwrap_or_default();
        trace.numbers.extend(claim["issue"].as_u64());
        let head = format!("head={owner}:{branch}");
        let pulls = repo.call("GET", "pulls", &[&head, "state=all"])?;
        let mention = regex(&format!(
            r"(?i)(?:(?:^|[^\w/.-])#|\b{}(?:#|/issues/|/pull/))(\d+)\b",
            regex::escape(name)
        ))?;
        let ticket = regex(r"\b[A-Z][A-Z]+-\d+\b")?;
        for pull in pulls.as_array().ok_or("invalid GitHub list")? {
            if !pull["merged_at"].is_string() {
                continue;
            }
            let id = pull["number"].as_u64().ok_or("invalid pull request")?;
            trace.numbers.insert(id);
            let title = pull["title"].as_str().unwrap_or_default();
            for text in [title, pull["body"].as_str().unwrap_or_default()] {
                let found = mention.captures_iter(text);
                trace
                    .numbers
                    .extend(found.filter_map(|m| m[1].parse::<u64>().ok()));
            }
            let found = ticket.find_iter(title);
            trace.names.extend(found.map(|m| m.as_str().to_owned()));
            let commit = |side: &str| {
                let id = pull[side]["sha"].as_str().filter(|id| is_git_sha(id));
                id.ok_or("invalid pull request")
            };
            let (base, head) = (commit("base")?, commit("head")?);
            let range = format!("{base}...{head}");
            let list = [
                "--no-renames",
                "--diff-filter=D",
                "--name-only",
                "-z",
                &range,
            ];
            let gone = git(ws, &[&["diff"][..], &list].concat())?;
            let tree = git(ws, &["ls-tree", "-r", "--name-only", "-z", head])?;
            let left: BTreeSet<_> = tree.split('\0').map(base_name).collect();
            // A note often gives only the file name. That must not mean another file or a plain word.
            trace.names.extend(gone.split_terminator('\0').map(|path| {
                let name = base_name(path);
                if left.contains(name) || !name.contains('.') {
                    path
                } else {
                    name
                }
                .to_owned()
            }));
        }
        Ok(trace)
    }

    /// `own` is the field of the session, where a bare `#12` means this repository. Each part has
    /// one group, the word that is shown.
    fn pattern(&self, own: bool) -> Result<Option<Regex>, String> {
        let mut parts = Vec::new();
        if !self.numbers.is_empty() {
            let ids: Vec<_> = self.numbers.iter().map(u64::to_string).collect();
            let ids = ids.join("|");
            // People shorten a repository name or drop its hyphens, four letters are enough.
            let names: Vec<_> = (self.repository.len().min(4)..=self.repository.len())
                .rev()
                .map(|end| regex::escape(&self.repository[..end]).replace(r"\-", "-?"))
                .collect();
            parts.push(format!(
                r"((?i:\b(?:{})(?:/issues/|/pull/| ?#| (?:PR |issue )?#?)(?:{ids})\b))",
                names.join("|")
            ));
            if own {
                parts.push(format!(r"(?:^|[^\w/.-])(#(?:{ids}))\b|^\| *({ids}) *\|"));
            }
        }
        if !self.names.is_empty() {
            // One group for all names, because the size of a pattern is limited.
            let names: Vec<_> = self.names.iter().map(|name| regex::escape(name)).collect();
            parts.push(format!(r"(?:^|[^\w-])({})(?:$|[^\w-])", names.join("|")));
        }
        if parts.is_empty() {
            return Ok(None);
        }
        regex(&parts.join("|")).map(Some)
    }
}

fn forgotten(ws: &Path, config: &Path, report: &str) -> Result<Vec<String>, String> {
    let saved = saved(ws)?;
    let text = |key: &str| saved[key].as_str().ok_or("invalid session state");
    let pushed = saved["ship_target"]["push"].as_str();
    let trace = Trace::of(ws, config, pushed.map_or_else(|| text("task"), Ok)?)?;
    let vault = match env::var_os("SLOPMEISTER_VAULT").filter(|p| !p.is_empty()) {
        Some(path) => path.into(),
        None => {
            PathBuf::from(env::var_os("HOME").ok_or("missing home")?).join(".slopmeister/vault")
        }
    };
    let field = format!("fields/{}", text("plot")?);
    let mut rows = Vec::new();
    for area in [field.as_str(), "knowledge", "_system"] {
        let Some(pattern) = trace.pattern(area == field)? else {
            break;
        };
        for note in slop_cellar::api::notes(&vault.join(area))? {
            let path = note.strip_prefix(&vault).unwrap();
            let name = path.to_string_lossy();
            let skip = ["_archived", "retros", "research"];
            if report.contains(name.as_ref()) || path.iter().any(|p| skip.iter().any(|s| p == *s)) {
                continue;
            }
            let bytes = fs::read(&note).map_err(|e| format!("{name}: {e}"))?;
            for (i, line) in String::from_utf8_lossy(&bytes).lines().enumerate() {
                if let Some(found) = pattern.captures(line) {
                    let row = format!("{name}:{}: {}", i + 1, line.trim());
                    let row = sanitize_text(&row, 240);
                    // The word can stand behind the cut.
                    let word = found.iter().skip(1).flatten().next();
                    let word = sanitize_text(word.map_or("", |m| m.as_str()), 120);
                    rows.push(format!("{row} (names {word})"));
                }
            }
        }
    }
    Ok(rows)
}

/// Refuses the first removal when notes about the task are missing in the report.
pub(super) fn check(ws: &Path, report: &str) -> Result<(), String> {
    if !ws.join(".git").exists() {
        return Ok(());
    }
    let config = location(ws)?;
    let mark = config.join(MARK);
    let head = git(ws, &["rev-parse", "HEAD"])?;
    // The mark comes first, so that neither a full disk nor a killed search refuses for good.
    if fs::read_to_string(&mark).is_ok_and(|seen| seen == head) || fs::write(&mark, &head).is_err()
    {
        return Ok(());
    }
    let reason = match forgotten(ws, &config, report) {
        Ok(rows) if rows.is_empty() => return Ok(()),
        Ok(rows) => format!(
            "these notes are about the task and the report does not name them:\n{}\nLet a fresh helper check each note, then name its path in the report.",
            rows.join("\n")
        ),
        Err(e) => format!("cannot search the notes for this task: {e}."),
    };
    Err(format!("{reason} The next call goes through."))
}
