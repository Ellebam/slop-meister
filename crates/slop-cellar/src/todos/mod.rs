use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["cellar", "todos"],
    flags: &[
        ("fields", 1),
        ("today", 1),
        ("add", 1),
        ("apply", 0),
        ("root", 1),
    ],
}];

use crate::repo::{Repo, Result, date, fail, usage};
use regex::Regex;
use slop_core::api::validate;
use std::{collections::BTreeMap, io::Write, sync::LazyLock};

static DUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"📅\s*([0-9]{4}-[0-9]{2}-[0-9]{2})").unwrap());
static STAMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:✅|📅)\s*([0-9-]+)").unwrap());

fn roll(text: &str, today: &str, add: &[&str]) -> Result<(String, String)> {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines = text.lines().map(String::from).collect::<Vec<_>>();
    let section = |header| {
        lines
            .iter()
            .position(|l| l.trim() == header)
            .ok_or_else(|| fail("missing task section"))
    };
    let start = section("## Active")? + 1;
    let done = section("## Done")?;
    if done < start {
        return Err(fail("invalid task sections"));
    }
    let end = (start..done)
        .find(|i| lines[*i].starts_with("## "))
        .unwrap_or(done);
    let due = &*DUE;
    let mut moved = Vec::<Vec<String>>::new();
    let mut active = Vec::new();
    let mut count = 0;
    let mut moving = false;
    for line in &lines[start..end] {
        if line.starts_with("- [x]") {
            moved.push(vec![line.clone()]);
            moving = true;
            continue;
        }
        if moving && line.starts_with([' ', '\t']) {
            moved.last_mut().unwrap().push(line.clone());
            continue;
        }
        moving = false;
        if line.starts_with("- [ ]")
            && !line.contains('🔁')
            && due.captures(line).is_some_and(|c| &c[1] < today)
        {
            count += 1;
            active.push(due.replace(line, format!("📅 {today}")).into_owned())
        } else {
            active.push(line.clone())
        }
    }
    let summary = format!(
        "rolled={count}, moved_done={}, added={}",
        moved.len(),
        add.len()
    );
    let stamp = &*STAMP;
    moved.sort_by_cached_key(|block| {
        std::cmp::Reverse(
            stamp
                .captures_iter(&block[0])
                .last()
                .map(|c| c[1].to_owned()),
        )
    });
    let insert = (done + 1..lines.len())
        .find(|i| !lines[*i].is_empty())
        .unwrap_or(lines.len());
    lines.splice(insert..insert, moved.into_iter().flatten());
    if !add.is_empty() {
        let mut new = add
            .iter()
            .map(|s| format!("- [ ] {s} 📅 {today}"))
            .collect::<Vec<_>>();
        if active.iter().any(|s| !s.is_empty()) {
            new.push(String::new())
        }
        new.extend(active.into_iter().skip_while(String::is_empty));
        active = new;
    }
    lines.splice(start..end, active);
    let mut result = lines.join(nl);
    if text.ends_with('\n') {
        result.push_str(nl)
    }
    Ok((result, summary))
}
pub(crate) fn run(r: &Repo, mut args: &[&str]) -> Result<String> {
    let mut today = date("+%F")?;
    let mut fields = Vec::new();
    let mut additions = BTreeMap::new();
    let mut apply = false;
    while !args.is_empty() {
        match args {
            ["--apply", rest @ ..] => {
                apply = true;
                args = rest
            }
            ["--today", s, rest @ ..] => {
                today = s.to_string();
                args = rest
            }
            ["--root", s, rest @ ..]
                if std::path::Path::new(s)
                    .canonicalize()?
                    .starts_with(r.root.canonicalize()?) =>
            {
                args = rest
            }
            ["--fields", rest @ ..] => {
                let n = rest.iter().take_while(|s| !s.starts_with("--")).count();
                if n == 0 {
                    return Err(usage());
                }
                fields.extend(rest[..n].iter().map(|s| s.to_lowercase()));
                args = &rest[n..];
            }
            ["--add", s, rest @ ..] => {
                for group in s.split(';').filter(|s| !s.trim().is_empty()) {
                    let (key, tasks) = group.split_once(':').ok_or_else(usage)?;
                    additions
                        .entry(key.trim().to_lowercase())
                        .or_insert_with(Vec::new)
                        .extend(tasks.split(',').map(str::trim).filter(|s| !s.is_empty()));
                }
                args = rest
            }
            _ => return Err(usage()),
        }
    }
    if !validate::is_iso_date(&today) {
        return Err(usage());
    }
    let dir = r.root.join("To-Do");
    if dir.is_symlink() {
        return Err(usage());
    }
    let mut files = BTreeMap::new();
    for entry in dir.read_dir()? {
        let entry = entry?;
        let file = entry.path();
        if entry.file_type()?.is_file()
            && file.extension().is_some_and(|s| s == "md")
            && entry.file_name() != "README.md"
        {
            files.insert(
                file.file_stem().unwrap().to_string_lossy().to_lowercase(),
                file,
            );
        }
    }
    if fields.is_empty() {
        fields = if additions.is_empty() {
            files.keys().cloned().collect()
        } else {
            additions.keys().cloned().collect()
        }
    }
    if additions.keys().any(|s| !fields.contains(s)) {
        return Err(usage());
    }
    let mut report = format!("{} {today}\n", if apply { "APPLY" } else { "DRY-RUN" });
    let mut changes = Vec::new();
    for key in fields {
        let path = files.get(&key).ok_or_else(usage)?;
        let old = crate::drive::read(path, 16 * 1024 * 1024)?;
        let (new, summary) = roll(&old, &today, additions.get(&key).map_or(&[], Vec::as_slice))?;
        report.push_str(&format!("{key}: {summary}\n"));
        if apply && old != new {
            changes.push((path, old, new))
        }
    }
    for (path, old, new) in changes {
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        file.write_all(new.as_bytes())?;
        if crate::drive::read(path, 16 * 1024 * 1024)? != old {
            return Err(fail("task changed during edit"));
        }
        file.persist(path).map_err(|e| e.error)?;
    }
    Ok(report)
}
