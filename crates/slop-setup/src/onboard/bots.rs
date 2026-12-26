use super::*;
use crate::{config::bots, quality::read};
use serde::Serialize;

#[derive(Serialize)]
struct Entry<'a> {
    name: &'a str,
    host: String,
    role: String,
    plots: Vec<String>,
    skills: Vec<String>,
    tool: String,
    model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    effort: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    worktrees: Vec<String>,
    job: String,
}

fn list(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn prompt(interactive: bool, label: &str, default: &str) -> io::Result<String> {
    if interactive {
        let response = ask(&format!("{label} [{default}]"))?;
        if !response.is_empty() {
            return Ok(response);
        }
    }
    Ok(default.to_string())
}

pub(super) fn host(home: &Path, interactive: bool) -> io::Result<String> {
    match bots::local(home) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let alias = prompt(interactive, "Local host alias?", "local")?;
            if !bots::valid_host(&alias) {
                return Err(io::Error::other("invalid local host alias"));
            }
            install::atomic(
                &Paths::new(home)?.config().join("host"),
                alias.as_bytes(),
                None,
            )?;
            Ok(alias)
        }
        result => result,
    }
}

pub(super) fn job(
    home: &Path,
    dist: &Path,
    name: &str,
    plots: &str,
    interactive: bool,
) -> io::Result<()> {
    if !bots::valid_name(name) {
        return Err(io::Error::other(
            "invalid bot name, use Dispatcher for the main bot",
        ));
    }
    let root = dist
        .parent()
        .ok_or_else(|| io::Error::other("missing workspace"))?;
    let overlay = bots::overlay(home)?;
    let path = bots::path(&overlay)?;
    let plots = list(plots);
    let prior = if path.try_exists()? {
        Some(read(&path, false)?)
    } else {
        None
    };
    let header = "version = 1\nglobal = \"plots/home/global.md\"\nshared = \"plots/home/orca/bots/bot.md\"\n";
    let original = std::str::from_utf8(prior.as_deref().unwrap_or(header.as_bytes()))
        .map_err(io::Error::other)?;
    if prior.is_some() {
        let manifest = bots::parse(&overlay, root, original, None, true)?;
        if let Some(bot) = manifest.bots.iter().find(|b| b.name.get_ref() == name) {
            if bot.plots.iter().map(|s| s.get_ref()).eq(&plots) {
                return Ok(());
            }
            return Err(io::Error::other(
                "bot already declared, review its planets in bots.toml",
            ));
        }
    }
    let local = host(home, interactive)?;
    let host = prompt(interactive, "Bot host?", &local)?;
    let role = prompt(
        interactive,
        "Role (manager or plot)?",
        if name == "Dispatcher" {
            "manager"
        } else {
            "plot"
        },
    )?;
    let skills = install::skills::inventory(home, dist)?
        .into_keys()
        .collect::<Vec<_>>()
        .join(",");
    let entry = Entry {
        name,
        host,
        role,
        plots,
        skills: list(&prompt(
            interactive,
            "Skills, separated by commas?",
            &skills,
        )?),
        tool: prompt(interactive, "Agent tool?", "claude")?,
        model: prompt(interactive, "Model?", "default")?,
        effort: prompt(interactive, "Effort, blank to inherit?", "")?,
        worktrees: list(&prompt(
            interactive,
            "Worktree selectors, separated by commas?",
            "",
        )?),
        job: format!("bots/{name}/SOUL.md"),
    };
    let templates = crate::render::workspace::source(root, Path::new("plots/home/orca/bots"));
    install::parents(&templates, false)?;
    let (file, default) = if name == "Dispatcher" {
        (
            "dispatcher.md",
            include_str!("../../../../assets/home/orca/bots/dispatcher.md"),
        )
    } else {
        (
            "lead.md",
            include_str!("../../../../assets/home/orca/bots/lead.md"),
        )
    };
    let template = if templates.try_exists()? {
        String::from_utf8(read(&templates.join(file), false)?).map_err(io::Error::other)?
    } else {
        default.to_string()
    };
    let assigned = if entry.plots.is_empty() {
        "none".into()
    } else {
        entry.plots.join(", ")
    };
    let body = template
        .split_once("\n+++\n\n")
        .ok_or_else(|| io::Error::other("missing bot template header"))?
        .1
        .replace("--managed-by bot:Lead", "--managed-by 'bot:Lead'")
        .replace("Lead", name)
        .replace("example-app and example-client", &assigned);
    let extra = prompt(interactive, "Additional job text?", "")?;
    let text = format!("{body}\nManaged planets: {assigned}.\n{extra}\n");
    let job = overlay.join(&entry.job);
    install::parents(job.parent().unwrap(), false)?;
    let updated = format!(
        "{original}\n[[bots]]\n{}",
        toml::to_string(&entry).map_err(io::Error::other)?
    );
    bots::parse(&overlay, root, &updated, Some((&entry.job, &text)), true)?;
    if job.try_exists()? {
        if read(&job, false)? != text.as_bytes() {
            return Err(io::Error::other(
                "bot job already exists, review it before changing planets",
            ));
        }
    } else {
        install::atomic(&job, text.as_bytes(), None)?;
    }
    install::atomic(&path, updated.as_bytes(), prior.as_deref())
}

pub(super) fn instructions(home: &Path, root: &Path, interactive: bool) -> io::Result<Vec<String>> {
    let Some(manifest) = bots::load(home, root)? else {
        return Ok(vec![]);
    };
    if interactive {
        host(home, true)?;
    }
    let mut rows = vec![];
    let local = bots::local(home)?;
    for bot in manifest.bots {
        if bot.host != local {
            rows.push(format!(
                "On {} run ikarus install for {} and verify its chat there.",
                bot.host, bot.name
            ));
            continue;
        }
        let plots = bot
            .plots
            .iter()
            .map(|p| p.get_ref().as_str())
            .collect::<Vec<_>>()
            .join(", ");
        rows.push(format!(
            "{} on {}. To reset to roster defaults, run {} bot set --bot '{}' {}. In a new chat verify its job ({}) and planets [{}].",
            bot.name, bot.host, install::bots::ORCA, bot.name, install::bots::defaults(&bot, true), bot.role, plots
        ));
    }
    Ok(rows)
}
