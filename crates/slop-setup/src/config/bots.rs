use crate::{
    install::parents,
    quality::read,
    render::{safe_name, workspace},
};
use serde::Deserialize;
use slop_core::{hosts, paths::Paths};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Component, Path, PathBuf},
};
use toml::Spanned;

type Field = Spanned<String>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    version: u8,
    global: Field,
    shared: Field,
    pub bots: Vec<Bot>,
    #[serde(skip)]
    pub rules: String,
    #[serde(skip)]
    pub path: PathBuf,
    #[serde(skip)]
    pub digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Bot {
    pub name: Field,
    pub host: String,
    pub role: String,
    pub plots: Vec<Field>,
    pub skills: Vec<Field>,
    pub tool: String,
    pub model: String,
    pub effort: Option<String>,
    #[serde(default)]
    pub worktrees: Vec<String>,
    job: Field,
    #[serde(skip)]
    pub soul: String,
    #[serde(skip)]
    pub actions: BTreeMap<String, BTreeSet<String>>,
}

pub(crate) fn valid_name(name: &str) -> bool {
    argument(name)
        && name.len() <= 96
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b' ' | b'|' | b'-' | b'_'))
        && (!name.eq_ignore_ascii_case("dispatcher") || name == "Dispatcher")
}

fn argument(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.trim() == s
        && !s.starts_with('-')
        && !s.contains(char::is_control)
}

pub(crate) fn valid_host(s: &str) -> bool {
    argument(s)
        && s.len() <= 32
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

pub(crate) fn local(home: &Path) -> io::Result<String> {
    let path = Paths::new(home)?.config().join("host");
    match hosts::own(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            hosts::own(&home.join(".config/slopmeister/host"))
        }
        result => result,
    }
}

pub(crate) fn overlay(home: &Path) -> io::Result<PathBuf> {
    let paths = Paths::new(home)?;
    parents(&paths.config(), false)?;
    paths.overlay_root()
}

fn source(path: &Path) -> io::Result<String> {
    parents(path.parent().unwrap(), false)?;
    let data = read(path, false)?;
    String::from_utf8(data).map_err(|_| io::Error::other("invalid UTF-8"))
}

fn resolve(overlay: &Path, root: &Path, file: &Path) -> io::Result<String> {
    if !file.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(io::Error::other("unsafe source path"));
    }
    match source(&overlay.join(file)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => source(&workspace::source(root, file)),
        result => result,
    }
}

pub(crate) fn path(overlay: &Path) -> io::Result<PathBuf> {
    let flat = overlay.join("bots.toml");
    let nested = overlay.join("slop/bots.toml");
    parents(nested.parent().unwrap(), false)?;
    if nested.try_exists()? {
        return Ok(nested);
    }
    Ok(flat)
}

pub(crate) fn load(home: &Path, root: &Path) -> io::Result<Option<Manifest>> {
    load_at(&overlay(home)?, root, true)
}

/// Only a bot needs its skills. The start of a worker reads the same list without `skills`, so a name that a newer
/// version brought does not stop it.
pub(crate) fn load_at(overlay: &Path, root: &Path, skills: bool) -> io::Result<Option<Manifest>> {
    let text = match source(&path(overlay)?) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    parse(overlay, root, &text, None, skills).map(Some)
}

pub(crate) fn parse(
    overlay: &Path,
    root: &Path,
    text: &str,
    proposed: Option<(&str, &str)>,
    skills: bool,
) -> io::Result<Manifest> {
    let manifest_path = path(overlay)?;
    let error = |offset: usize, why: &str| {
        let line = 1 + text.as_bytes()[..offset]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        io::Error::other(format!("{}:{line}: {why}", manifest_path.display()))
    };
    let mut manifest: Manifest = toml::from_str(text)
        .map_err(|e| error(e.span().map_or(0, |s| s.start), "invalid bot manifest"))?;
    if manifest.version != 1 {
        return Err(error(0, "unsupported bot manifest version"));
    }
    let markdown = |field: &Field, why| {
        let path = Path::new(field.get_ref());
        if path.extension().is_none_or(|v| v != "md") {
            return Err(error(field.span().start, why));
        }
        if path == Path::new("plots/home/orca/bots/bot.md")
            && !workspace::source(root, Path::new("plots/home/orca/bots")).try_exists()?
            && !overlay.join(path).try_exists()?
        {
            return Ok(include_str!("../../../../assets/home/orca/bots/bot.md").to_string());
        }
        resolve(overlay, root, path)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| error(field.span().start, why))
    };
    // A start of a worker refuses two folders of one skill, whether a bot selects it or not.
    for (old, new) in workspace::former() {
        let skills = overlay.join("skills");
        if skills.join(old).try_exists()? && skills.join(new).try_exists()? {
            return Err(workspace::twice(new, old));
        }
    }
    let rules = markdown(&manifest.global, "missing or unsafe global rules")?;
    manifest.rules = workspace::relink(&rules, false);
    let shared = markdown(&manifest.shared, "missing or unsafe shared rules")?;
    let mut names = BTreeSet::new();
    let mut owners = BTreeSet::new();
    for bot in &mut manifest.bots {
        let name = bot.name.get_ref();
        let bad = |why| error(bot.name.span().start, why);
        if !valid_name(name) || !names.insert(name.to_ascii_lowercase()) {
            return Err(bad("invalid bot name or duplicate bot"));
        }
        if !matches!(bot.role.as_str(), "manager" | "plot")
            || name == "Dispatcher" && bot.role != "manager"
            || Path::new(bot.job.get_ref()) == Path::new("plots/home/orca/bots/dispatcher.md")
                && name != "Dispatcher"
            || bot.role == "plot" && bot.plots.is_empty()
            || !valid_host(&bot.host)
            || !matches!(bot.tool.as_str(), "claude" | "codex" | "opencode" | "agy")
            || !argument(&bot.model)
            || bot.effort.as_deref().is_some_and(|s| !argument(s))
            || bot
                .worktrees
                .iter()
                .any(|s| !argument(s) || !matches!(s.split_once(':'), Some(("id" | "name", v)) if !v.trim().is_empty()))
        {
            return Err(bad(
                "invalid bot role, host, tool, model, effort or worktree",
            ));
        }
        for plot in &bot.plots {
            let id = plot.get_ref();
            let missing = || error(plot.span().start, "unknown planet");
            if !safe_name(id) {
                return Err(missing());
            }
            let file = Path::new("plots").join(id).join("plot.toml");
            let spec: toml::Table =
                toml::from_str(&resolve(overlay, root, &file).map_err(|_| missing())?)
                    .map_err(|_| missing())?;
            if spec
                .get("plot")
                .and_then(|v| v.get("open-points"))
                .is_some()
            {
                return Err(error(
                    plot.span().start,
                    "template planet, choose a launchable planet",
                ));
            }
            if !owners.insert(id.clone()) {
                return Err(error(plot.span().start, "duplicate planet owner"));
            }
            if let Some(actions) = spec
                .get("target")
                .and_then(|v| v.get("service_actions"))
                .and_then(|v| v.as_array())
            {
                for action in actions {
                    let id = action
                        .as_str()
                        .filter(|s| safe_name(s))
                        .ok_or_else(missing)?;
                    if !id.ends_with("-write") {
                        bot.actions
                            .entry(id.into())
                            .or_default()
                            .insert(plot.get_ref().clone());
                    }
                }
            }
        }
        for skill in &bot.skills {
            let id = skill.get_ref();
            let folder = workspace::folder(id);
            let known = |id: &str| {
                resolve(
                    &overlay.join("skills"),
                    &workspace::source(root, Path::new("src/skills")),
                    &Path::new(id).join("SKILL.md"),
                )
                .is_ok()
            };
            // Both names of a renamed skill are good, also when only a private version is here.
            if !safe_name(id)
                || skills
                    && !(known(id)
                        || known(folder)
                        || workspace::old_name(folder).is_some_and(known))
            {
                return Err(error(skill.span().start, "unknown skill"));
            }
        }
        let job = match proposed {
            Some((path, body)) if bot.job.get_ref() == path => body.to_string(),
            _ => markdown(&bot.job, "missing or unsafe job")?,
        };
        let body = if let Some(header) = job.strip_prefix("+++\n") {
            header
                .split_once("\n+++\n\n")
                .ok_or_else(|| bad("invalid job header"))?
                .1
        } else {
            &job
        };
        bot.soul = workspace::relink(&format!("{body}\n{shared}"), false);
    }
    manifest.path = manifest_path;
    manifest.digest = slop_core::api::hex::sha256(text);
    Ok(manifest)
}
