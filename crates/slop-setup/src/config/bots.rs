use crate::{install::parents, quality::read, render::safe_name};
use serde::Deserialize;
use slop_core::{hosts, paths::Paths};
use std::{
    collections::BTreeSet,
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
    pub actions: Vec<String>,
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
    let path = Paths::new(home)?.overlay();
    parents(path.parent().unwrap(), false)?;
    // The overlay root itself can point to the private checkout. Never follow links inside it.
    if path.is_symlink() {
        let target = path.canonicalize()?;
        use std::os::unix::fs::MetadataExt;
        let meta = target.metadata()?;
        if !meta.is_dir()
            || meta.uid() != rustix::process::getuid().as_raw()
            || meta.mode() & 0o022 != 0
        {
            return Err(io::Error::other("unsafe overlay root"));
        }
        Ok(target)
    } else {
        parents(&path, false)?;
        Ok(path)
    }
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
        Err(e) if e.kind() == io::ErrorKind::NotFound => source(&root.join(file)),
        result => result,
    }
}

pub(crate) fn path(overlay: &Path) -> io::Result<PathBuf> {
    let flat = overlay.join("bots.toml");
    let nested = overlay.join("slop/bots.toml");
    parents(nested.parent().unwrap(), false)?;
    if nested.try_exists()? {
        if flat.try_exists()? {
            return Err(io::Error::other("two bot manifests in overlay"));
        }
        return Ok(nested);
    }
    Ok(flat)
}

pub(crate) fn load(home: &Path, root: &Path) -> io::Result<Option<Manifest>> {
    let overlay = overlay(home)?;
    let text = match source(&path(&overlay)?) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    parse(&overlay, root, &text, None).map(Some)
}

pub(crate) fn parse(
    overlay: &Path,
    root: &Path,
    text: &str,
    proposed: Option<(&str, &str)>,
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
            && !root.join("plots/home/orca/bots").try_exists()?
            && !overlay.join(path).try_exists()?
        {
            return Ok(include_str!("../../../../plots/home/orca/bots/bot.md").to_string());
        }
        resolve(overlay, root, path)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| error(field.span().start, why))
    };
    manifest.rules = markdown(&manifest.global, "missing or unsafe global rules")?;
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
            let missing = || error(plot.span().start, "unknown plot");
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
                    "template plot, choose a launchable plot",
                ));
            }
            if !owners.insert(id.clone()) {
                return Err(error(plot.span().start, "duplicate plot owner"));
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
                        if bot.actions.iter().any(|a| a == id) {
                            return Err(error(plot.span().start, "duplicate read action"));
                        }
                        bot.actions.push(id.into());
                    }
                }
            }
        }
        for skill in &bot.skills {
            let id = skill.get_ref();
            if !safe_name(id)
                || ![overlay.join("skills"), root.join("src/skills")]
                    .iter()
                    .any(|base| source(&base.join(id).join("SKILL.md")).is_ok())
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
        bot.soul = format!("{body}\n{shared}");
    }
    manifest.path = manifest_path;
    Ok(manifest)
}
