use slop_core::api::{
    Unavailable,
    doctor::{Check, Status},
    paths::Paths,
    units::Unit,
};
use slop_policy::api::Client;
use slop_spine::api::Profile;

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub fn render(_client: Client, _profile: &Profile) -> Result<Vec<u8>, Unavailable> {
    Err(Unavailable)
}

pub fn doctor(_paths: &Paths, _checks: &[&[Check]]) -> Result<Vec<Status>, Unavailable> {
    Err(Unavailable)
}

pub fn units(_paths: &Paths, _declarations: &[&[Unit]]) -> Result<(), Unavailable> {
    Err(Unavailable)
}

use clap::ArgMatches;
use std::process::ExitCode;

pub type Module = (
    &'static [&'static [slop_core::Command]],
    &'static [Check],
    &'static [Unit],
);

pub fn run(command: &[&str], matches: &ArgMatches, modules: &[Module]) -> Option<ExitCode> {
    let result = match command {
        ["update"] => crate::update::run(matches),
        ["install", "clean"] => crate::config::home()
            .and_then(|home| crate::install::clean::run(&home, matches.get_flag("apply"))),
        ["node", "gc" | "server-gc"] => crate::gc::run(command[1] == "server-gc"),
        ["node", "schedule"] => crate::units::schedule::run(matches),
        ["node", "units"] => crate::units::run(modules, matches.get_flag("check")),
        ["onboard"] => crate::onboard::run(matches),
        ["doctor"] => crate::doctor::run(matches, modules),
        ["install"] | ["install", "drift"] => crate::install::run(matches, command.len() == 2),
        ["config", "check" | "show"] => crate::config::run(command[1] == "show"),
        ["check"] | ["quality"] => crate::check::run(matches, modules, command[0] == "check"),
        ["render"] => crate::render::run(std::path::Path::new("."), matches.get_flag("check")),
        _ => return None,
    };
    let code = if result.is_ok() { 0 } else { 1 };
    let message = result.unwrap_or_else(|e| e.to_string());
    if matches.get_flag("json") {
        println!(
            "{}",
            serde_json::json!({"v":1,"ok":code==0,"exit_code":code,"command":command.join(" "),"message":message})
        );
    } else if code == 0 {
        println!("{message}");
    } else {
        eprintln!("{message}");
    }
    Some(ExitCode::from(code))
}

pub fn workspace_tree(
    paths: &Paths,
    release: &slop_core::api::release::Digest,
) -> std::io::Result<std::path::PathBuf> {
    crate::render::workspace::produce(paths, release)
}
