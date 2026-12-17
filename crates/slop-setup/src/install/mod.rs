use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["install"],
        flags: &[("all", 0), ("diff", 0), ("reset", 1), ("rollback", 1)],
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
use crate::{config, quality::read};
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
}
struct Install {
    file: PathBuf,
    home: PathBuf,
    state: State,
    preview: bool,
    ask_souls: bool,
    changes: Vec<String>,
}

pub(crate) mod clean;
mod files;
mod hooks;
use files::existing;
pub(crate) use files::{atomic, parents};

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
    fn apply(&mut self, path: &Path, bytes: &[u8], reset: bool) -> io::Result<()> {
        parents(path.parent().unwrap(), false)?;
        let before = existing(path)?;
        if let Some((pending, hash)) = &self.state.writing
            && pending == path
        {
            if before
                .as_ref()
                .is_some_and(|b| &Sha256::digest(b)[..] == hash)
            {
                self.state.files.insert(path.into(), hash.clone());
            }
            self.state.writing = None;
            if !self.preview {
                self.save()?;
            }
        }
        if before.as_deref() == Some(bytes) {
            return Ok(());
        }
        if let Some(old) = before.as_ref() {
            let owned = self
                .state
                .files
                .get(path)
                .is_some_and(|hash| hash.as_slice() == &Sha256::digest(old)[..]);
            let soul = path.ends_with("SOUL.md");
            let placeholder = soul && bots::is_starter(path, old)?;
            if !owned && !placeholder {
                let approved = if soul {
                    !self.preview
                        && (reset || self.ask_souls)
                        && crate::onboard::ask(&format!(
                            "Back up and replace your edited {}? Type yes to replace it.",
                            path.display().to_string().escape_default()
                        ))? == "yes"
                } else {
                    reset
                };
                if !approved {
                    self.report("preserve edited file, confirm selected reset for", path);
                    return Ok(());
                }
            }
        }
        self.report("install", path);
        if self.preview {
            return Ok(());
        }
        if let Some(old) = before.as_ref() {
            let base = self.file.parent().unwrap().join("backups");
            parents(&base, true)?;
            let info = base.metadata()?;
            if info.mode() & 0o077 != 0 || info.uid() != rustix::process::getuid().as_raw() {
                return Err(io::Error::other("unsafe backup directory"));
            }
            let mut backup = tempfile::NamedTempFile::new_in(&base)?;
            backup.write_all(old)?;
            backup.as_file().sync_all()?;
            if read(backup.path(), true)? != *old {
                return Err(io::Error::other("backup verification failed"));
            }
            let (_, saved) = backup.keep()?;
            self.state
                .backups
                .insert(path.into(), (saved, Sha256::digest(old).to_vec()));
            fs::File::open(base)?.sync_all()?;
        }
        let hash = Sha256::digest(bytes).to_vec();
        self.state.writing = Some((path.into(), hash.clone()));
        self.save()?;
        atomic(path, bytes, before.as_deref())?;
        self.state.writing = None;
        self.state.files.insert(path.into(), hash);
        self.save()
    }
}

fn expand_home(home: &Path, text: &str) -> io::Result<Vec<u8>> {
    let value = serde_json::to_string(home)?;
    let text = text.replace("$HOME", &value[1..value.len() - 1]);
    serde_json::from_str::<serde_json::Value>(&text)
        .map_err(|_| io::Error::other("invalid bot settings"))?;
    Ok(text.into_bytes())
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
    if !names.is_empty() && (reset.is_some() || rollback.is_some()) {
        return Err(io::Error::other("select names or one reset or rollback"));
    }
    if reset.is_some() && rollback.is_some() {
        return Err(io::Error::other("select reset or rollback"));
    }
    let selected = reset.or(rollback);
    let root = dist
        .parent()
        .ok_or_else(|| io::Error::other("missing workspace"))?;
    let manifest = config::bots::load(home, root)?;
    let base = Paths::new(home)?.state();
    parents(&base, !preview)?;
    let _lock = if preview {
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
        ask_souls,
        changes: vec![],
    };
    parents(dist, false)?;
    let roster = bots::Roster::new(home, manifest.as_ref(), false)?;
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
    let mut files = vec![];
    for (source, target) in [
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
    ] {
        let src = dist.join(source);
        if src.try_exists()? {
            files.push((src, home.join(target)))
        }
    }
    let mut generated = roster.plan(home, dist, manifest.as_ref(), &mut files)?;
    if names.iter().any(|name| {
        name.is_absolute()
            || !files.iter().any(|(_, p)| home.join(name) == *p)
                && !link_bots
                    .iter()
                    .any(|bot| home.join(name) == bot.join("skills"))
    }) {
        return Err(io::Error::other("unknown managed install path"));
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
    let config = dist.join("codex/config.toml");
    if selected.is_none() && names.is_empty() && config.is_file() {
        parents(config.parent().unwrap(), false)?;
        let plan = hooks::plan(home, &config)?;
        files.retain(|(source, _)| source != &config);
        for (path, bytes) in plan {
            session.apply(&path, &bytes, true)?;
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
        let bytes = if rollback.is_some() {
            let (backup, hash) = session
                .state
                .backups
                .get(&path)
                .filter(|(p, _)| p.parent() == Some(base.join("backups").as_path()))
                .ok_or_else(|| io::Error::other("no recorded backup"))?;
            parents(backup.parent().unwrap(), false)?;
            let data = read(backup, true)?;
            if &Sha256::digest(&data)[..] != hash {
                return Err(io::Error::other("backup integrity mismatch"));
            }
            data
        } else if let Some(data) = generated.remove(&path) {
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
        session.apply(&path, &bytes, selected.is_some())?;
        if rollback.is_some() && !preview {
            session.state.files.remove(&path);
            session.save()?;
        }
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
    let option = |name: &str| {
        args.try_get_one::<String>(name)
            .ok()
            .flatten()
            .map(String::as_str)
    };
    let names = args
        .get_many::<std::ffi::OsString>("operands")
        .into_iter()
        .flatten()
        .map(Path::new)
        .collect::<Vec<_>>();
    if !drift
        && args.get_flag("all")
        && (!names.is_empty() || option("reset").is_some() || option("rollback").is_some())
    {
        return Err(io::Error::other("choose --all or a selection"));
    }
    let result = apply_selection(
        &config::home()?,
        &std::env::current_dir()?.join("dist"),
        preview,
        option("reset"),
        option("rollback"),
        &names,
        false,
    )?;
    if drift && result != "no changes" {
        return Err(io::Error::other(result));
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
