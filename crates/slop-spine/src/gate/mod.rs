use crate::{
    Result,
    profile::{Hook, Resolved},
};
use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["spine", "gate"],
    flags: &[("cwd", 1)],
}];

pub fn required(settings: &Resolved) -> Result<(&Hook, &'static str)> {
    let (hook, key, depth) = if settings.profile.stability == "high" {
        (&settings.mutation, "mutation", "mutation")
    } else {
        (&settings.gate, "gate", "standard")
    };
    let plot = &settings.plot;
    let hook = hook.as_ref().ok_or_else(|| format!(
        "Missing {depth} gate. In ~/.config/slop/spine.toml set the reviewed executable and arguments with a positive timeout in seconds.\n[plot.{plot}.{key}]\ncommand = [\"PROGRAM\", \"ARG\"]\ntimeout_s = 1800\nReplace PROGRAM and ARG. Check slop spine resolve --plot {plot} and repeat the original slop launch with --preflight before starting a new session."
    ))?;
    Ok((hook, depth))
}

pub fn run(s: &crate::lock::Session) -> Result<serde_json::Value> {
    let (hook, depth) = required(&s.settings)?;
    crate::receipt::hook(s, "gate", hook, depth)
}
