use super::*;
use slop_core::{
    config::{Config, board_mode},
    hosts::{self, Part},
    paths,
};

fn directory(home: &Path, variable: &str, default: &str) -> io::Result<PathBuf> {
    let path = std::env::var_os(variable)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(default));
    if !path.is_absolute() || !path.is_dir() {
        return Err(io::Error::other(format!(
            "missing or invalid existing {default}"
        )));
    }
    path.canonicalize()
}

pub(super) fn run(home: &Path, args: &clap::ArgMatches) -> io::Result<String> {
    if ["step", "bot", "operands"]
        .iter()
        .any(|key| args.contains_id(key))
    {
        return Err(io::Error::other(
            "adoption accepts no --step, --bot or operands",
        ));
    }
    let headless = args.get_flag("headless");
    if !headless && (!io::stdin().is_terminal() || args.get_flag("json")) {
        return Err(io::Error::other(
            "review at a terminal or confirm with --headless",
        ));
    }
    let paths = Paths::new(home)?;
    let dir = paths.config();
    install::parents(&dir, false)?;
    let old = home.join(".config/slopmeister");
    let alias = hosts::own(&old.join("host"))
        .map_err(|_| io::Error::other("missing or invalid existing host alias"))?;
    let host = dir.join("host");
    let file = dir.join("config.toml");
    let settings = dir.join("board.json");
    if host.is_symlink() || file.is_symlink() || settings.is_symlink() {
        return Err(io::Error::other("unsafe existing host settings"));
    }
    let write_host = !host.try_exists()?;
    if !write_host && hosts::own(&host)? != alias {
        return Err(io::Error::other("conflicting host alias"));
    }
    let inventory = dir.join("hosts.json");
    let import = !inventory.is_symlink() && !inventory.try_exists()?;
    let source = if import {
        old.join("hosts.json")
    } else {
        inventory.clone()
    };
    let agents = hosts::read(&source, Part::AgentHosts)?;
    if source.try_exists()? && !agents.contains(&alias) {
        return Err(io::Error::other("unknown existing host in agent_hosts"));
    }
    let board = hosts::read(&source, Part::Board)?;
    let inventory_bytes = if import {
        paths::optional(&source, 65536)?
    } else {
        None
    };
    let existing = paths::optional(&settings, 4096)?;
    let legacy = paths::optional(&old.join("board.json"), 4096)?;
    let mode = |bytes: Option<&[u8]>| bytes.map(board_mode).transpose().map(Option::flatten);
    let previous = mode(legacy.as_deref())?;
    let selected = mode(existing.as_deref().or(legacy.as_deref()))?;
    let old_board = hosts::read(&old.join("hosts.json"), Part::Board)?;
    if (previous.is_some() && previous != selected)
        || (!old_board.is_empty() && old_board != board)
        || (selected.as_deref() == Some("remote") && board.is_empty())
    {
        return Err(io::Error::other("conflicting or incomplete board settings"));
    }
    let route = match selected.as_deref() {
        Some("local") => "local",
        _ => board.first().map_or("local", String::as_str),
    };
    let cellar = directory(home, "SLOPMEISTER_VAULT", ".slopmeister/vault")?;
    let sessions = directory(home, "PLOT_SESSION_ROOT", ".slopmeister/sessions")?;
    let history = home.join(".vault-git/obsidian.git");
    if !history.join("HEAD").is_file()
        || !history.join("objects").is_dir()
        || !history.join("refs").is_dir()
    {
        return Err(io::Error::other("missing existing vault Git directory"));
    }
    let history = history.canonicalize()?;
    let roots = [&cellar, &sessions, &history, &dir];
    if roots.iter().enumerate().any(|(i, a)| {
        a.parent().is_none()
            || roots[..i]
                .iter()
                .any(|b| a.starts_with(b) || b.starts_with(a))
    }) {
        return Err(io::Error::other("unsafe existing paths"));
    }

    let before = paths::optional(&file, 1024 * 1024)?;
    let config = Config::load(&paths, [])?;
    let mut table: toml::Table = toml::from_str(
        std::str::from_utf8(before.as_deref().unwrap_or_default())
            .map_err(|_| io::Error::other("invalid existing configuration"))?,
    )
    .map_err(|_| io::Error::other("invalid existing configuration"))?;
    let new_paths = !table.contains_key("paths");
    let fields = table
        .entry("paths")
        .or_insert_with(|| toml::Table::new().into())
        .as_table_mut()
        .ok_or_else(|| io::Error::other("invalid paths"))?;
    let mut changed = false;
    for (key, path) in [
        ("cellar", &cellar),
        ("cellar_git", &history),
        ("sessions", &sessions),
    ] {
        let value = path
            .to_str()
            .filter(|s| !s.contains(char::is_control))
            .ok_or_else(|| io::Error::other("invalid existing path"))?;
        if fields.contains_key(key) {
            if config
                .get(&format!("paths.{key}"))
                .and_then(toml::Value::as_str)
                != Some(value)
            {
                return Err(io::Error::other(format!("conflicting paths.{key}")));
            }
        } else {
            fields.insert(key.into(), value.into());
            changed = true;
        }
    }
    let data = if new_paths {
        let mut bytes = before.clone().unwrap_or_default();
        bytes.extend_from_slice(b"\n[paths]\n");
        bytes.extend(toml::to_string(fields).map_err(io::Error::other)?.bytes());
        bytes
    } else {
        toml::to_string(&table)
            .map_err(io::Error::other)?
            .into_bytes()
    };
    if changed && data.len() > 1024 * 1024 {
        return Err(io::Error::other("configuration too large"));
    }
    let review = format!(
        "Host {alias}\nBoard {}\nMainframe {}\nGit {}\nSessions {}",
        route,
        cellar.display(),
        history.display(),
        sessions.display()
    );
    if !headless
        && !matches!(
            ask(&format!("{review}\nSave configuration only? [y/N]"))?
                .to_ascii_lowercase()
                .as_str(),
            "y" | "yes"
        )
    {
        return Err(io::Error::other("adoption declined"));
    }
    if write_host {
        install::atomic(&host, alias.as_bytes(), None)?;
    }
    if let Some(bytes) = inventory_bytes {
        install::atomic(&inventory, &bytes, None)?;
    }
    if existing.is_none()
        && let Some(bytes) = legacy
    {
        install::atomic(&settings, &bytes, None)?;
    }
    if changed {
        install::atomic(&file, &data, before.as_deref())?;
    }
    Ok(format!(
        "{review}\nConfiguration saved. Review ikarus install --diff next."
    ))
}
