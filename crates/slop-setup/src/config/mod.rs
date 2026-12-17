pub(crate) mod bots;
use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["config", "show"],
        flags: &[],
    },
    Command {
        path: &["config", "check"],
        flags: &[],
    },
];

use slop_core::{config::Config, paths::Paths};
use std::{
    io,
    path::{Path, PathBuf},
};

pub(crate) fn home() -> io::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.parent().is_some())
        .ok_or_else(|| io::Error::other("expected an absolute home"))
}
pub(crate) fn load(home: &Path) -> io::Result<Config> {
    let env = ["SLOP_CELLAR", "SLOP_SESSION_ROOT"]
        .into_iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| (k, v)))
        .collect::<Vec<_>>();
    Config::load(
        &Paths::new(home)?,
        env.iter().map(|(k, v)| (*k, v.as_str())),
    )
}
pub(crate) fn run(show: bool) -> io::Result<String> {
    let config = load(&home()?)?;
    if !show {
        return Ok("configuration valid".into());
    }
    Ok([
        "features.core",
        "paths.cellar",
        "paths.sessions",
        "paths.skills",
    ]
    .map(|key| format!("{key} = {}", config.show(key)))
    .join("\n"))
}
