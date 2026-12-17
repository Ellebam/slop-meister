use crate::{install::skills, quality::read};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

pub(crate) const CLI: &str = if cfg!(target_os = "macos") {
    "/Applications/Orca.app/Contents/Resources/bin/orca"
} else {
    "/usr/bin/orca-ide"
};
fn repositories() -> Option<BTreeMap<String, PathBuf>> {
    let data = super::probe(CLI, &["repo", "list", "--json"])?;
    let result: Value = serde_json::from_slice(&data).ok()?;
    if result["ok"] != true || result["result"]["truncated"] == true {
        return None;
    }
    let mut repos = BTreeMap::new();
    for row in result["result"]["repos"].as_array()? {
        let path = PathBuf::from(row["path"].as_str()?);
        if !path.is_absolute() || repos.insert(row["id"].as_str()?.to_owned(), path).is_some() {
            return None;
        }
    }
    Some(repos)
}

fn status(
    bot: &Path,
    skills: &BTreeMap<String, PathBuf>,
    projects: Option<&[Value]>,
    repos: Option<&BTreeMap<String, PathBuf>>,
) -> io::Result<(String, bool)> {
    let mut linked = 0;
    let mut missing = 0;
    let mut duplicated = 0;
    let mut collisions = 0;
    let mut unknown = projects.is_none();
    for (name, source) in skills {
        let local = bot.join("skills").join(name);
        let present =
            local.canonicalize().ok().as_ref() == Some(source) && local.join("SKILL.md").is_file();
        if present {
            linked += 1
        } else if local.is_symlink() && !local.exists() || !local.try_exists()? {
            missing += 1
        } else {
            collisions += 1
        }
        let mut duplicate = false;
        for id in projects.unwrap_or_default() {
            let Some(root) = id.as_str().and_then(|id| repos?.get(id)) else {
                unknown = true;
                continue;
            };
            if !root.is_dir() {
                unknown = true;
                continue;
            }
            for base in [".claude/skills", ".agents/skills"] {
                let path = root.join(base).join(name);
                if path.canonicalize().ok().as_ref() == Some(source) {
                    duplicate = true
                } else if path.join("SKILL.md").is_file() {
                    collisions += 1
                }
            }
        }
        if present && duplicate {
            duplicated += 1
        }
    }
    let id = bot
        .file_name()
        .unwrap()
        .to_string_lossy()
        .escape_default()
        .to_string();
    let mut row = format!(
        "bot {id}: linked {linked}, missing {missing}, duplicated {duplicated}, collisions {collisions}"
    );
    if missing > 0 {
        row.push_str(", run slop install")
    }
    if duplicated > 0 || collisions > 0 {
        row.push_str(", review Bot settings and local skills")
    }
    if unknown {
        row.push_str(", project association unknown")
    }
    Ok((row, missing > 0 || duplicated > 0 || collisions > 0))
}

pub(super) fn rows(home: &Path, dist: &Path) -> io::Result<Vec<String>> {
    let root = dist
        .parent()
        .ok_or_else(|| io::Error::other("missing workspace"))?;
    let manifest = crate::config::bots::load(home, root)?;
    let roster = crate::install::bots::Roster::new(home, manifest.as_ref(), true)?;
    if roster.homes.is_empty() && roster.pending.is_empty() {
        return Ok(vec!["bots: ok, no bots configured".into()]);
    }
    let inventory = skills::inventory(home, dist);
    let mut repos = std::cell::OnceCell::new();
    let mut rows = vec![];
    let mut problem = !roster.pending.is_empty();
    for spec in roster.pending.iter() {
        rows.push(format!(
            "bot {}: missing registration, run slop onboard --step bots",
            spec.name
        ));
    }
    for bot in &roster.homes {
        let record: Value = serde_json::from_slice(&read(&bot.join("bot.json"), false)?)
            .map_err(|_| io::Error::other("invalid bot record"))?;
        let name = record["name"]
            .as_str()
            .unwrap_or_else(|| bot.file_name().unwrap().to_str().unwrap_or(""));
        let soul = bot.join("SOUL.md");
        let missing = !soul.try_exists()? || {
            let bytes = read(&soul, false)?;
            bytes.iter().all(u8::is_ascii_whitespace) || crate::install::bots::starter(&bytes, name)
        };
        if let Some(manifest) = &manifest
            && !roster.managed.contains_key(bot)
        {
            problem = true;
            let mut row = format!("bot {}: ", name.escape_default());
            if let Some(spec) = manifest.bots.iter().find(|b| b.name.get_ref() == name) {
                row.push_str(&format!(
                    "wrong host, assigned to {}, check the local alias and bots.toml",
                    spec.host
                ));
            } else {
                row.push_str("undeclared");
            }
            if missing {
                row.push_str(&format!(
                    ", missing or placeholder job for {}",
                    name.escape_default()
                ));
            }
            row.push_str(", run slop onboard --step bots");
            rows.push(row);
            continue;
        }
        let ids = record["skillProjects"].as_array().map(Vec::as_slice);
        if ids.is_some_and(|p| !p.is_empty()) {
            repos.get_or_init(repositories);
        }
        let (mut row, skill_problem) = match inventory
            .as_ref()
            .ok()
            .and_then(|i| roster.skills(home, bot, i).ok())
        {
            Some(selected) => status(
                bot,
                &selected,
                ids,
                repos.get_mut().and_then(|s| s.as_ref()),
            )?,
            None => (
                format!(
                    "bot {}: skill inventory unknown, run slop render",
                    name.escape_default()
                ),
                true,
            ),
        };
        problem |= skill_problem;
        if missing {
            problem = true;
            row.push_str(&format!(
                ", missing or placeholder job for {}, run slop onboard --step bots",
                name.escape_default()
            ));
        }
        rows.push(row);
    }
    rows.push(
        if problem {
            "bots: problem, see individual bot repairs above"
        } else {
            "bots: ok"
        }
        .into(),
    );
    Ok(rows)
}

#[test]
fn distinguishes_duplicates_and_unknown_projects() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let bot = temp.path();
    let skill = bot.join("skills/demo");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "ok").unwrap();
    fs::create_dir_all(bot.join(".agents")).unwrap();
    std::os::unix::fs::symlink(bot.join("skills"), bot.join(".agents/skills")).unwrap();
    let skills = BTreeMap::from([("demo".into(), skill.canonicalize().unwrap())]);
    let repos = BTreeMap::from([("project".into(), bot.to_owned())]);
    let (row, problem) =
        status(bot, &skills, Some(&[Value::from("project")]), Some(&repos)).unwrap();
    assert!(problem);
    assert!(row.contains("linked 1, missing 0, duplicated 1"));
    let (row, problem) = status(bot, &skills, None, None).unwrap();
    assert!(row.contains("unknown") && !problem);
    let (row, problem) = status(bot, &skills, Some(&[]), None).unwrap();
    assert!(!row.contains("unknown") && !problem);
}
