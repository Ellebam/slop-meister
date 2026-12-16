use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["codex-plugin", "sync"],
        flags: &[],
    },
    Command {
        path: &["codex-plugin", "check"],
        flags: &[],
    },
];

mod cache;
mod rpc;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::{env, fs};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const LIMIT: u64 = 16 * 1024 * 1024;

fn roots(home: &Path) -> Result<BTreeSet<PathBuf>> {
    let data = env::var_os("ORCA_USER_DATA_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                home.join("Library/Application Support/orca")
            } else {
                env::var_os("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(".config"))
                    .join("orca")
            }
        });
    let mut roots = BTreeSet::from([home.join(".codex"), data.join("codex-runtime-home/home")]);
    if let Some(path) = env::var_os("CODEX_HOME").filter(|p| !p.is_empty()) {
        roots.insert(PathBuf::from(path));
    }
    let accounts = data.join("codex-accounts");
    if accounts.is_symlink() {
        return Err("linked accounts".into());
    }
    if accounts.is_dir() {
        for account in fs::read_dir(accounts)? {
            let path = account?.path();
            if path.is_symlink() {
                return Err("linked account".into());
            }
            if path.is_dir() {
                roots.insert(path.join("home"));
            }
        }
    }
    Ok(roots)
}
fn config(root: &Path) -> Result<Option<Vec<u8>>> {
    use std::os::unix::fs::OpenOptionsExt;
    if root.is_symlink() || !root.is_absolute() {
        return Err("unsafe home".into());
    }
    let file = match fs::File::options()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(root.join("config.toml"))
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !file.metadata()?.is_file() {
        return Err("invalid config".into());
    }
    let mut bytes = vec![];
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err("oversized config".into());
    }
    Ok(Some(bytes))
}
fn normalized(event: &str) -> String {
    event
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}
#[derive(Default)]
struct Policy {
    known: BTreeSet<String>,
    disabled: BTreeSet<String>,
    blocked: BTreeSet<(String, String)>,
}
impl Policy {
    fn load(config: &[u8]) -> Result<Self> {
        let mut policy = Self::default();
        let data: Value = toml::from_str(std::str::from_utf8(config)?)?;
        if let Some(state) = data["hooks"]["state"].as_object() {
            for (key, entry) in state {
                let plugin = key.split(':').next().unwrap();
                if !plugin.contains('@') || plugin.starts_with('/') {
                    continue;
                }
                if entry["enabled"] == false {
                    policy.disabled.insert(key.clone());
                    let parts: Vec<_> = key.rsplitn(4, ':').collect();
                    let event = if parts.len() == 4
                        && parts[..2].iter().all(|s| s.parse::<usize>().is_ok())
                    {
                        normalized(parts[2])
                    } else {
                        String::new()
                    };
                    policy.blocked.insert((plugin.to_owned(), event));
                } else if data["plugins"][plugin]["enabled"] != false
                    && ["trusted_hash", "trusted_content_hash"]
                        .iter()
                        .any(|key| entry[*key].as_str().is_some_and(|s| !s.trim().is_empty()))
                {
                    policy.known.insert(plugin.to_owned());
                }
            }
        }
        Ok(policy)
    }
    fn edits(&self, h: &Value) -> Option<Vec<Value>> {
        let plugin = h["pluginId"].as_str()?;
        let key = h["key"].as_str()?;
        let event = normalized(h["eventName"].as_str().unwrap_or_default());
        let (decl, content) = h["currentHash"].as_str()?.split_once('/')?;
        if !self.known.contains(plugin)
            || self.disabled.contains(key)
            || !key.starts_with(&format!("{plugin}:"))
            || key
                .chars()
                .any(|c| c.is_control() || matches!(c, '"' | '\\'))
            || self
                .blocked
                .iter()
                .any(|(p, e)| p == plugin && (e.is_empty() || e == &event))
            || !decl.starts_with("sha256:")
            || !content.starts_with("sha256:")
        {
            return None;
        }
        let edit = |name: &str, value: Value| json!({"keyPath":format!("hooks.state.\"{key}\".{name}"),"value":value,"mergeStrategy":"replace"});
        let mut edits = vec![];
        if h["trustStatus"] == "untrusted" {
            edits.push(edit("enabled", json!(true)))
        }
        edits.push(edit("trusted_hash", json!(decl)));
        edits.push(edit("trusted_content_hash", json!(content)));
        Some(edits)
    }
}

fn inspect(
    home: &Path,
    root: &Path,
    sync: bool,
    cache: &mut BTreeMap<String, String>,
) -> Result<bool> {
    let Some(raw) = config(root)? else {
        return Ok(true);
    };
    let policy = Policy::load(&raw)?;
    if policy.known.is_empty() {
        return Ok(true);
    }
    let folder = root.join("plugins");
    let plugins = if folder.exists() || folder.is_symlink() {
        let path = folder.canonicalize()?;
        if !path.is_dir() || path.metadata()?.uid() != rustix::process::getuid().as_raw() {
            return Err("unsafe plugins".into());
        }
        Some(path)
    } else {
        None
    };
    let plugins = plugins.as_deref();
    let name = root.to_str().ok_or("invalid path")?;
    let before = cache::plugins(plugins, &policy.known)?;
    if sync && cache.get(name) == Some(&cache::key(&raw, &before)) {
        return Ok(true);
    }
    let replies = rpc::call(home, root, &raw, plugins, None, sync)?;
    let mut edits = vec![];
    let mut seen = BTreeSet::new();
    let mut clean = true;
    for block in replies[0]["data"].as_array().ok_or("missing data")? {
        for hook in block["hooks"].as_array().ok_or("missing hooks")? {
            if hook["source"] != "plugin"
                || hook["enabled"] != true
                || !matches!(hook["trustStatus"].as_str(), Some("modified" | "untrusted"))
            {
                continue;
            }
            if sync && let Some(batch) = policy.edits(hook) {
                if seen.insert(hook["key"].as_str()) {
                    edits.extend(batch)
                }
            } else if hook["trustStatus"] == "modified" {
                clean = false
            }
        }
    }
    if !sync {
        return Ok(clean);
    }
    if config(root)?.as_deref() != Some(&raw) || cache::plugins(plugins, &policy.known)? != before {
        return Ok(false);
    }
    if !edits.is_empty() {
        let version = replies[1]["layers"]
            .as_array()
            .and_then(|layers| layers.iter().find(|x| x["name"]["type"] == "user"))
            .and_then(|x| x["version"].as_str())
            .filter(|s| !s.is_empty())
            .ok_or("missing version")?;
        let params = json!({"expectedVersion":version,"edits":edits});
        if rpc::call(home, root, &raw, plugins, Some(params), sync)?[0]["status"] != "ok" {
            return Ok(false);
        }
        println!("Updated {} plugin hooks", seen.len());
    }
    if clean
        && cache::plugins(plugins, &policy.known)? == before
        && let Some(now) = config(root)?
    {
        cache.insert(name.to_owned(), cache::key(&now, &before));
        return Ok(true);
    }
    Ok(false)
}

use std::collections::BTreeMap;
pub fn run(sync: bool) -> std::result::Result<(), &'static str> {
    let home = PathBuf::from(env::var_os("HOME").ok_or("missing home")?);
    let path = home.join(".local/state/slopmeister/codex-plugin-hooks-seen.json");
    let mut cache: BTreeMap<String, String> =
        slop_core::api::state::load(&path).unwrap_or_default();
    let old = cache.clone();
    let mut clean = true;
    for root in roots(&home).map_err(|_| "unsafe plugin home")? {
        clean &= inspect(&home, &root, sync, &mut cache).unwrap_or(false);
    }
    if sync && old != cache && fs::create_dir_all(path.parent().unwrap()).is_ok() {
        let _ = slop_core::api::state::save(&path, &cache);
    }
    if !clean {
        return Err("modified or unverifiable Codex plugin hooks");
    }
    println!("no modified Codex plugin hooks");
    Ok(())
}
