use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["install"],
        flags: &[
            ("all", 0),
            ("diff", 0),
            ("reset", 1),
            ("rollback", 1),
            ("adopt", 1),
        ],
    },
    Command {
        path: &["install", "drift"],
        flags: &[],
    },
    Command {
        path: &["install", "clean"],
        flags: &[("apply", 0)],
    },
];

pub(crate) mod bots;
pub(crate) mod skills;
use crate::{
    config,
    quality::read,
    render::{stored, workspace},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use slop_core::{lock::Lock, paths::Paths};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

const OP: &str = ".local/bin/op";
const IKARUS: &str = ".local/bin/ikarus";
/// Links to the selected release beside `~/.local/bin/slop`.
const LINKS: [&str; 2] = [OP, IKARUS];
const TARGETS: &[(&str, &str)] = &[
    ("claude/CLAUDE.md", ".claude/CLAUDE.md"),
    ("codex/AGENTS.md", ".codex/AGENTS.md"),
    ("agy/AGENTS.md", ".gemini/AGENTS.md"),
    ("opencode/AGENTS.md", ".config/opencode/AGENTS.md"),
    ("codex/config.toml", ".codex/config.toml"),
    ("claude/settings.json", ".claude/settings.json"),
    (
        "codex/rules/permissions.rules",
        ".codex/rules/permissions.rules",
    ),
    ("agy/settings.json", ".gemini/antigravity-cli/settings.json"),
    (
        "opencode/permission.json",
        ".config/opencode/permission.json",
    ),
];

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    links: BTreeMap<PathBuf, PathBuf>,
    #[serde(default)]
    pending: Option<(PathBuf, PathBuf, u64, u64)>,
    #[serde(default)]
    writing: Option<(PathBuf, Vec<u8>)>,
    files: BTreeMap<PathBuf, Vec<u8>>,
    backups: BTreeMap<PathBuf, (PathBuf, Vec<u8>)>,
    #[serde(default)]
    undo: BTreeMap<PathBuf, rollback::Undo>,
    #[serde(default)]
    intent: Option<rollback::Intent>,
}
struct Install {
    file: PathBuf,
    home: PathBuf,
    state: State,
    preview: bool,
    detail: Option<usize>,
    ask_souls: bool,
    changes: Vec<String>,
    actions: Vec<Change>,
}

pub(crate) mod clean;
mod diff;
mod files;
mod hooks;
mod rollback;
mod settings;
use files::existing;
pub(crate) use files::{atomic, parents};
use rollback::{Change, Entry, Snapshot};

impl Install {
    fn report(&mut self, verb: &str, path: &Path) {
        self.changes.push(format!(
            "{verb} {}",
            path.strip_prefix(&self.home)
                .unwrap_or(path)
                .to_string_lossy()
                .escape_default()
        ))
    }
    fn save(&self) -> io::Result<()> {
        atomic(
            &self.file,
            &serde_json::to_vec(&self.state)?,
            existing(&self.file)?.as_deref(),
        )
    }
}

fn expand_home(home: &Path, text: &str) -> io::Result<Vec<u8>> {
    let value = serde_json::to_string(home)?;
    let text = text.replace("$HOME", &value[1..value.len() - 1]);
    serde_json::from_str::<serde_json::Value>(&text)
        .map_err(|_| io::Error::other("invalid bot settings"))?;
    Ok(text.into_bytes())
}

pub(crate) struct Distribution {
    pub dist: PathBuf,
    pub manifest: Option<config::bots::Manifest>,
    checkout: Option<PathBuf>,
}

impl Distribution {
    fn staged(home: &Path, dist: &Path, rollback: Option<&str>) -> io::Result<Self> {
        let root = dist
            .parent()
            .ok_or_else(|| io::Error::other("missing workspace"))?;
        let manifest = if rollback.is_some() {
            None
        } else {
            config::bots::load(home, root)?
        };
        Ok(Self {
            dist: dist.into(),
            manifest,
            checkout: Some(root.into()),
        })
    }

    pub(crate) fn resolve(home: &Path, root: &Path, rollback: Option<&str>) -> io::Result<Self> {
        let in_release_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().and_then(|dir| dir.canonicalize().ok()))
            .is_some_and(|dir| root.canonicalize().ok().as_deref() == Some(dir.as_path()));
        if rollback.is_some()
            || workspace::public(root)
            || root.join("plots/home").is_dir()
            || (!in_release_dir
                && !config::bots::path(&config::bots::overlay(home)?)?.try_exists()?)
        {
            return Self::staged(home, &root.join("dist"), rollback);
        }
        // Only the producer has both the bundled sources and the overlay, even on a cache hit.
        let release = slop_core::api::release::Digest::of(&std::env::current_exe()?)?;
        let (dist, manifest) = workspace::produce_with_manifest(&Paths::new(home)?, &release)?;
        Ok(Self {
            dist,
            manifest,
            checkout: None,
        })
    }

    pub(crate) fn preview(&self, home: &Path) -> io::Result<String> {
        select(home, self, true, None, None, &[], Approval::None)
    }
}

pub(crate) fn install(
    home: &Path,
    dist: &Path,
    preview: bool,
    reset: Option<&str>,
    rollback: Option<&str>,
) -> io::Result<String> {
    apply_selection(home, dist, preview, reset, rollback, &[], false)
}
pub(crate) fn apply_selection(
    home: &Path,
    dist: &Path,
    preview: bool,
    reset: Option<&str>,
    rollback: Option<&str>,
    names: &[&Path],
    ask_souls: bool,
) -> io::Result<String> {
    select(
        home,
        &Distribution::staged(home, dist, rollback)?,
        preview,
        reset,
        rollback,
        names,
        if ask_souls {
            Approval::Ask
        } else {
            Approval::None
        },
    )
}

enum Approval<'a> {
    None,
    Diff,
    Ask,
    Reviewed(&'a str),
}

fn begin(
    home: &Path,
    preview: bool,
    approval: &Approval<'_>,
) -> io::Result<(Install, Option<Lock>)> {
    let base = Paths::new(home)?.state();
    parents(&base, !preview)?;
    let lock = if preview {
        None
    } else {
        Some(Lock::acquire(&base.join("install.lock"))?)
    };
    let file = base.join("install.json");
    let state = match read(&file, true) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|_| io::Error::other("invalid install state"))?
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => State::default(),
        Err(e) => return Err(e),
    };
    let mut session = Install {
        home: home.into(),
        file,
        state,
        preview,
        detail: matches!(approval, Approval::Diff).then_some(0),
        ask_souls: matches!(approval, Approval::Ask),
        changes: vec![],
        actions: vec![],
    };
    session.reconcile(false)?;
    session.recover_file()?;
    Ok((session, lock))
}

/// The second name follows the selected release, also without a home install. Reports all but the ordinary new link.
pub(crate) fn link_name(home: &Path) -> io::Result<Vec<String>> {
    // The release is already selected, so this cannot simply refuse beside another install.
    let (mut session, _lock) = Lock::within(std::time::Duration::from_secs(30), || {
        begin(home, false, &Approval::None)
    })?;
    session.plan_link(IKARUS, false)?;
    session.finish(&[], Approval::None)?;
    session.changes.retain(|line| !line.starts_with("link "));
    Ok(session.changes)
}

pub(crate) struct BotRefresh {
    pub sync: Vec<PathBuf>,
    pub stale_roster: Vec<PathBuf>,
    pub refused: skills::Refused,
}

// An update can renew a receipt, but must never regenerate grants from a changed roster.
pub(crate) fn refresh_bot_releases(home: &Path) -> io::Result<BotRefresh> {
    let mut out = BotRefresh {
        sync: vec![],
        stale_roster: vec![],
        refused: vec![],
    };
    let paths = Paths::new(home)?;
    if !paths.state().join("install.json").try_exists()? {
        return Ok(out);
    }
    let (mut session, _lock) = begin(home, false, &Approval::None)?;
    let active = crate::update::release(&paths.data(), "current")?
        .ok_or_else(|| io::Error::other("missing active release"))?;
    let digest = active.file_name().unwrap().to_string_lossy();
    let manifest = config::bots::path(&config::bots::overlay(home)?)?;
    let manifest_digest = if manifest.try_exists()? {
        Some(slop_core::api::hex::sha256(read(&manifest, false)?))
    } else {
        None
    };
    let local_host = config::bots::local(home).ok();
    let (bots, refused) = skills::bots(home)?;
    for (bot, why) in refused {
        let skills = bot.join("skills");
        let skills = skills.strip_prefix(home).map_err(io::Error::other)?;
        out.refused.push((skills.into(), why));
    }
    for bot in bots {
        let skills_dir = bot.join("skills");
        let rel_skills = skills_dir
            .strip_prefix(home)
            .map(Path::to_path_buf)
            .map_err(io::Error::other)?;
        let has_links = session
            .state
            .links
            .keys()
            .any(|link| link.parent() == Some(skills_dir.as_path()));
        let path = bot.join(".slop/bot.json");
        let Some(expected) = session.state.files.get(&path) else {
            if has_links {
                if manifest_digest.is_some() {
                    out.stale_roster.push(rel_skills);
                } else {
                    out.sync.push(rel_skills);
                }
            }
            continue;
        };
        let before = Snapshot::inspect(&path)?;
        let bytes = read(&path, true)?;
        if !session.state.owns(&path, &before) || Sha256::digest(&bytes).as_slice() != expected {
            return Err(io::Error::other("edited bot profile"));
        }
        let mut profile: serde_json::Value = serde_json::from_slice(&bytes)?;
        let record: serde_json::Value =
            serde_json::from_slice(&read(&bot.join("bot.json"), false)?)?;
        let live_name = record
            .get("name")
            .and_then(|v| v.as_str())
            .or_else(|| bot.file_name().and_then(|s| s.to_str()));
        let manifest_matches = match (manifest_digest.as_deref(), profile["manifest"].as_str()) {
            (Some(current), Some(saved)) => saved == current,
            (None, None) => true,
            _ => false,
        };
        let identity_matches = record["id"] == profile["id"]
            && live_name.is_some_and(|n| profile["name"].as_str() == Some(n))
            && local_host
                .as_deref()
                .is_some_and(|h| profile["host"].as_str() == Some(h));
        let roster_matches = manifest_matches && identity_matches;
        if profile["release"] != digest.as_ref() {
            profile["release"] = serde_json::json!(digest);
            session.plan_file(path, before, serde_json::to_vec(&profile)?, false)?;
        }
        if roster_matches {
            out.sync.push(rel_skills);
        } else {
            out.stale_roster.push(rel_skills);
        }
    }
    session.finish(&[], Approval::None)?;
    Ok(out)
}

fn select(
    home: &Path,
    source: &Distribution,
    preview: bool,
    reset: Option<&str>,
    rollback: Option<&str>,
    names: &[&Path],
    approval: Approval<'_>,
) -> io::Result<String> {
    if !names.is_empty() && (reset.is_some() || rollback.is_some()) {
        return Err(io::Error::other("select names or one reset or rollback"));
    }
    if reset.is_some() && rollback.is_some() {
        return Err(io::Error::other("select reset or rollback"));
    }
    let selected = reset;

    let (mut session, _lock) = begin(home, preview, &approval)?;
    if let Some(name) = rollback {
        if Path::new(name).is_absolute() {
            return Err(io::Error::other("invalid rollback path"));
        }
        session.restore(home.join(name))?;
        return Ok(session.changes.join("\n"));
    }
    let dist = &source.dist;
    parents(dist, false)?;
    let roster = bots::Roster::new(home, source.manifest.as_ref(), false)?;
    let bots = &roster.homes;
    let link_bots: Vec<_> = bots
        .iter()
        .filter(|bot| {
            names.is_empty()
                || names
                    .iter()
                    .any(|name| home.join(name) == bot.join("skills"))
        })
        .collect();
    let skills_only = !names.is_empty()
        && names.iter().all(|name| {
            !name.is_absolute()
                && link_bots
                    .iter()
                    .any(|bot| home.join(name) == bot.join("skills"))
        });
    if !skills_only {
        skills::complete(&roster.refused)?;
    }
    if skills_only && source.checkout.is_none() {
        for bot in &link_bots {
            let profile_path = bot.join(".slop/bot.json");
            let Some(expected) = session.state.files.get(&profile_path) else {
                continue;
            };
            let before = Snapshot::inspect(&profile_path)?;
            let bytes = read(&profile_path, true)?;
            if !session.state.owns(&profile_path, &before)
                || Sha256::digest(&bytes).as_slice() != expected
            {
                return Err(io::Error::other("edited bot profile"));
            }
            let profile: serde_json::Value = serde_json::from_slice(&bytes)?;
            let Some(manifest) = source.manifest.as_ref() else {
                return Err(io::Error::other("roster changed"));
            };
            let Some(spec) = roster.managed.get(*bot) else {
                return Err(io::Error::other("roster changed"));
            };
            let record: serde_json::Value =
                serde_json::from_slice(&read(&bot.join("bot.json"), false)?)?;
            if profile["manifest"].as_str() != Some(manifest.digest.as_str())
                || record["id"] != profile["id"]
                || profile["name"].as_str() != Some(spec.name.get_ref().as_str())
                || profile["host"].as_str() != Some(spec.host.as_str())
            {
                return Err(io::Error::other("roster or bot identity changed"));
            }
        }
    }
    let mut files = vec![];
    let mut generated = BTreeMap::new();
    if !skills_only {
        for &(source, target) in TARGETS {
            let src = dist.join(source);
            if src.try_exists()? {
                files.push((src, home.join(target)))
            }
        }
        generated = roster.plan(home, source, &mut files)?;
        if names.iter().any(|name| {
            name.is_absolute()
                || !LINKS.iter().any(|link| *name == Path::new(link))
                    && !files.iter().any(|(_, p)| home.join(name) == *p)
                    && !link_bots
                        .iter()
                        .any(|bot| home.join(name) == bot.join("skills"))
        }) {
            return Err(io::Error::other("unknown managed install path"));
        }
    }
    let skills = if !link_bots.is_empty() && selected.is_none() {
        let inventory = skills::inventory(home, dist)?;
        Some(
            link_bots
                .iter()
                .map(|bot| roster.skills(home, bot, &inventory))
                .collect::<io::Result<Vec<_>>>()?,
        )
    } else {
        None
    };
    let mut found = false;
    for link in LINKS {
        if selected.is_none() && (names.is_empty() || names.contains(&Path::new(link))) {
            found |= session.plan_link(link, !names.is_empty())?;
        }
    }
    let config = dist.join("codex/config.toml");
    if selected.is_none() && names.is_empty() && config.is_file() {
        parents(config.parent().unwrap(), false)?;
        let plan = hooks::plan(home, &config)?;
        files.retain(|(source, _)| source != &config);
        for (path, original, bytes) in plan {
            session.plan_file(path, original, bytes, true)?;
        }
        found = true;
    }
    for (src, path) in files {
        if selected.is_some_and(|s| Path::new(s).is_absolute() || home.join(s) != path)
            || !names.is_empty() && !names.iter().any(|n| home.join(n) == path)
        {
            continue;
        }
        found = true;
        parents(src.parent().unwrap(), false)?;
        let before = Snapshot::inspect(&path)?;
        let bytes = if let Some(data) = generated.remove(&path) {
            data
        } else if src == config {
            hooks::settings(&path, &src, vec![])?
        } else if src == dist.join("claude/settings.json") {
            hooks::claude(&src)?
        } else if src.ends_with("settings.json.tmpl") || src.ends_with("bot-settings.json.tmpl") {
            let text = String::from_utf8(read(&src, false)?)
                .map_err(|_| io::Error::other("invalid settings template"))?;
            expand_home(home, &text)?
        } else {
            read(&src, false)?
        };
        session.plan_file(path, before, bytes, selected.is_some())?;
    }
    if !found && skills.is_none() {
        return Err(io::Error::other("no matching rendered files"));
    }
    if let Some(skills) = skills {
        skills::recover(&mut session, bots)?;
        for (bot, skills) in link_bots.into_iter().zip(skills) {
            skills::sync(&mut session, bot, &skills)?
        }
    }
    session.finish(names, approval)?;
    if !preview && selected.is_none() && names.is_empty() {
        session
            .changes
            .extend(roster.pending.into_iter().map(bots::offer));
    }
    Ok(if session.changes.is_empty() {
        "no changes".into()
    } else {
        session.changes.join("\n")
    })
}

pub(crate) fn run(args: &clap::ArgMatches, drift: bool) -> io::Result<String> {
    let preview = drift || args.get_flag("diff");
    let option = |name: &str| -> io::Result<Option<&str>> {
        let Some(mut values) = args.try_get_many::<String>(name).ok().flatten() else {
            return Ok(None);
        };
        let value = values.next().map(String::as_str);
        if values.next().is_some() {
            return Err(io::Error::other("repeated install option"));
        }
        Ok(value)
    };
    let reset = option("reset")?;
    let rollback = option("rollback")?;
    let adopt = option("adopt")?;
    if adopt.is_some() && (preview || reset.is_some() || rollback.is_some()) {
        return Err(io::Error::other(
            "choose adoption or diff, reset or rollback",
        ));
    }
    let names = args
        .get_many::<std::ffi::OsString>("operands")
        .into_iter()
        .flatten()
        .map(Path::new)
        .collect::<Vec<_>>();
    if !drift
        && args.get_flag("all")
        && (!names.is_empty() || reset.is_some() || rollback.is_some())
    {
        return Err(io::Error::other("choose --all or a selection"));
    }
    let home = config::home()?;
    // A restart reads the live overlay, also when it is a linked checkout that moved. So an install takes nothing
    // away and only tells which workers lost their restart.
    let notes = if preview || rollback.is_some() {
        vec![]
    } else {
        let overlay = config::bots::overlay(&home)?;
        stored::check(&Paths::new(&home)?, &overlay, Some(&overlay))
            .unwrap_or_else(|e| vec![format!("the stored versions were not checked, {e}")])
    };
    let mut result = select(
        &home,
        &Distribution::resolve(&home, &std::env::current_dir()?, rollback)?,
        preview,
        reset,
        rollback,
        &names,
        if preview && !drift {
            Approval::Diff
        } else {
            adopt.map_or(Approval::None, Approval::Reviewed)
        },
    )?;
    if drift && result != "no changes" {
        return Err(io::Error::other(result));
    }
    for note in notes {
        result = format!("{result}\n{note}");
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
