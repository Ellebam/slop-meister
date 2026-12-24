use super::*;
use crate::config::bots::{self, Bot, Manifest};
use crate::render::workspace;
use serde_json::Value;

pub(crate) struct Roster<'a> {
    pub homes: Vec<PathBuf>,
    pub refused: skills::Refused,
    pub managed: BTreeMap<PathBuf, &'a Bot>,
    pub pending: Vec<&'a Bot>,
}

fn active(name: &str, records: &[(PathBuf, Value)]) -> io::Result<PathBuf> {
    let bad = || io::Error::other("ambiguous bot homes, check local Orca bot list");
    let bytes = crate::doctor::probe(
        crate::doctor::bots::CLI,
        &["bot", "list", "--environment", "local", "--json"],
    )
    .ok_or_else(bad)?;
    let data: Value = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    if data["ok"] != true || data["result"]["truncated"] == true {
        return Err(bad());
    }
    let mut list = data["result"]["bots"]
        .as_array()
        .ok_or_else(bad)?
        .iter()
        .filter(|b| b.get("server").is_none() && b["name"] == name);
    let id = list
        .next()
        .and_then(|b| b["id"].as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(bad)?;
    let mut matches = records.iter().filter(|(_, r)| r["id"] == id);
    let path = &matches.next().ok_or_else(bad)?.0;
    if matches.next().is_some() || list.next().is_some() {
        return Err(bad());
    }
    Ok(path.clone())
}

impl<'a> Roster<'a> {
    pub fn new(home: &Path, manifest: Option<&'a Manifest>, diagnose: bool) -> io::Result<Self> {
        let (mut homes, refused) = skills::bots(home)?;
        let mut managed = BTreeMap::new();
        let mut pending = vec![];
        if let Some(manifest) = manifest {
            let alias = bots::local(home)
                .map_err(|_| io::Error::other("set the local alias in ~/.config/slop/host"))?;
            let mut records: BTreeMap<String, Vec<_>> = BTreeMap::new();
            for path in homes.drain(..) {
                let record: Value = serde_json::from_slice(&read(&path.join("bot.json"), false)?)?;
                let name = match record.get("name") {
                    None => path.file_name().unwrap().to_str(),
                    Some(v) => v.as_str(),
                }
                .filter(|s| !s.is_empty())
                .ok_or_else(|| io::Error::other("invalid bot name"))?;
                records.entry(name.into()).or_default().push((path, record));
            }
            for bot in &manifest.bots {
                if bot.host != alias {
                    continue;
                }
                let name = bot.name.get_ref();
                let found = records.remove(name).unwrap_or_default();
                let path = match found.as_slice() {
                    [] => {
                        pending.push(bot);
                        continue;
                    }
                    [(path, _)] => path.clone(),
                    many => active(name, many)?,
                };
                managed.insert(path.clone(), bot);
                homes.push(path);
            }
            if diagnose {
                homes.extend(records.into_values().flatten().map(|(path, _)| path));
            }
        }
        Ok(Self {
            homes,
            refused,
            managed,
            pending,
        })
    }

    pub(super) fn plan(
        &self,
        home: &Path,
        source: &Distribution,
        files: &mut Vec<(PathBuf, PathBuf)>,
    ) -> io::Result<BTreeMap<PathBuf, Vec<u8>>> {
        let dist = &source.dist;
        let manifest = source.manifest.as_ref();
        let mut generated = BTreeMap::new();
        if let Some(m) = manifest {
            for (src, path) in files.iter() {
                for (file, label) in [
                    ("claude/CLAUDE.md", "Claude Code"),
                    ("codex/AGENTS.md", "Codex"),
                    ("agy/AGENTS.md", "agy"),
                    ("opencode/AGENTS.md", "OpenCode"),
                ] {
                    if src == &dist.join(file) {
                        generated.insert(
                            path.clone(),
                            m.rules.replace("{{TOOL}}", label).into_bytes(),
                        );
                    }
                }
            }
        }
        if dist.join("claude/settings.json").is_file() {
            // The global settings call the notes hook, the other one belongs to managed bots.
            let bots = manifest.is_some() && !self.homes.is_empty();
            for (hook, wanted) in [
                ("bot-housekeeping-hook.sh", bots),
                ("notes-after-compaction.sh", true),
            ] {
                let file = Path::new("plots/home/claude").join(hook);
                let src = if let Some(root) = &source.checkout {
                    workspace::source(root, &file)
                } else {
                    dist.join(file)
                };
                if wanted && (bots || src.try_exists()?) {
                    files.push((src, home.join(".claude").join(hook)));
                }
            }
        }
        let release = if self.managed.is_empty() {
            None
        } else {
            Some(slop_core::api::release::Digest::of(
                &std::env::current_exe()?,
            )?)
        };
        for bot in &self.homes {
            let name = bot.file_name().unwrap();
            if let (Some(m), Some(spec)) = (manifest, self.managed.get(bot)) {
                let record: Value = serde_json::from_slice(&read(&bot.join("bot.json"), false)?)?;
                let mut actions = BTreeMap::new();
                for (action, plots) in &spec.actions {
                    let mut profiles = BTreeMap::new();
                    for plot in plots {
                        // Keep missing accounts in the selection so a shared action stays ambiguous.
                        let data = slop_core::api::validate::service_profile(home, plot, action)
                            .map_err(io::Error::other)?;
                        profiles.insert(plot, data);
                    }
                    actions.insert(action, profiles);
                }
                let profile = serde_json::json!({
                    "actions": actions, "manifest":m.digest,
                    "id": record["id"], "name":spec.name.get_ref(), "host": spec.host,
                    "tool":spec.tool, "release":release,
                });
                let path = bot.join(".slop/bot.json");
                generated.insert(path.clone(), serde_json::to_vec(&profile)?);
                files.push((m.path.clone(), path));
                let path = bot.join("SOUL.md");
                generated.insert(path.clone(), spec.soul.as_bytes().to_vec());
                files.push((m.path.clone(), path));
                let src = dist.join("claude/bots/bot-settings.json.tmpl");
                if dist.join("claude/settings.json").try_exists()? {
                    parents(src.parent().unwrap(), false)?;
                    let settings = crate::render::bots::for_install(
                        &read(&src, false)?,
                        name.to_str()
                            .ok_or_else(|| io::Error::other("invalid folder name"))?,
                    )?;
                    let path = bot.join(".claude/settings.json");
                    generated.insert(path.clone(), expand_home(home, &settings)?);
                    files.push((src, path));
                }
                continue;
            }
            let job = config::bots::overlay(home)?
                .join("bots")
                .join(name)
                .join("SOUL.md");
            parents(job.parent().unwrap(), false)?;
            let soul = if job.try_exists()? {
                job
            } else {
                dist.join("orca/bots").join(name).join("SOUL.md")
            };
            if soul.try_exists()? {
                files.push((soul, bot.join("SOUL.md")))
            }
            let own = dist
                .join("claude/bots")
                .join(name)
                .join("settings.json.tmpl");
            let template = if own.try_exists()? {
                own
            } else {
                dist.join("claude/bots/bot-settings.json.tmpl")
            };
            if template.try_exists()? {
                files.push((template, bot.join(".claude/settings.json")));
            }
        }
        Ok(generated)
    }

    pub fn skills(
        &self,
        home: &Path,
        path: &Path,
        inventory: &BTreeMap<String, PathBuf>,
    ) -> io::Result<BTreeMap<String, PathBuf>> {
        let Some(bot) = self.managed.get(path) else {
            return Ok(inventory.clone());
        };
        let overlay = bots::overlay(home)?.join("skills");
        // A start of a worker refuses two folders of one skill, whether a bot selects it or not.
        for (old, new) in workspace::former() {
            if overlay.join(old).try_exists()? && overlay.join(new).try_exists()? {
                return Err(workspace::twice(new, old));
            }
        }
        let mut selected = BTreeMap::new();
        for field in &bot.skills {
            let id = field.get_ref();
            // Both names of a renamed skill lead to one link. A private version and an older
            // release that a rollback restores can still have the older folder.
            let folder = workspace::folder(id);
            let names: Vec<_> = [Some(folder), workspace::old_name(folder)]
                .into_iter()
                .flatten()
                .collect();
            let mut private = None;
            for name in &names {
                let dir = overlay.join(name);
                parents(&dir, false)?;
                if dir.try_exists()? {
                    read(&dir.join("SKILL.md"), false)?;
                    private = Some(dir);
                }
            }
            let rendered = || names.iter().find_map(|name| inventory.get(*name).cloned());
            let target = private
                .or_else(rendered)
                .ok_or_else(|| io::Error::other("missing rendered skill, run ikarus render"))?;
            selected.insert(folder.to_owned(), target);
        }
        Ok(selected)
    }
}

pub(super) fn is_starter(path: &Path, data: &[u8]) -> io::Result<bool> {
    let folder = path.parent().unwrap();
    let record: Value = serde_json::from_slice(&read(&folder.join("bot.json"), false)?)?;
    let name = record["name"]
        .as_str()
        .unwrap_or_else(|| folder.file_name().unwrap().to_str().unwrap_or(""));
    Ok(starter(data, name))
}

pub(crate) fn starter(data: &[u8], name: &str) -> bool {
    let Ok(s) = std::str::from_utf8(data) else {
        return false;
    };
    let text = s.trim();
    text == format!("Describe {name} here")
        || text
            == format!(
                "# {name}\n\nDescribe {name} here: what it is for, how it talks, and what it must never do."
            )
}

pub(crate) fn defaults(bot: &Bot, reset: bool) -> String {
    let agent = match bot.tool.as_str() {
        "agy" => "antigravity",
        id => id,
    };
    let mut args = format!("--agent '{agent}'");
    for (flag, value) in [
        ("model", bot.model.as_str()),
        ("effort", bot.effort.as_deref().unwrap_or("default")),
    ] {
        if reset || value != "default" {
            args.push_str(&format!(" --{flag} '{}'", value.replace('\'', "'\\''")));
        }
    }
    args
}

// Linux has another program called `orca`.
pub(crate) const ORCA: &str = if cfg!(target_os = "macos") {
    "orca"
} else {
    "orca-ide"
};

pub(super) fn offer(bot: &Bot) -> String {
    let name = &bot.name;
    let mut offer = format!(
        "{ORCA} bot create --offer --name '{name}' --purpose 'Describe {name} here' {}",
        defaults(bot, false)
    );
    for selector in &bot.worktrees {
        offer.push_str(&format!(
            " --worktree '{}'",
            selector.replace('\'', "'\\''")
        ));
    }
    format!("On {} in a local bot chat, use {offer}", bot.host)
}
