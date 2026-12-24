use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["spine", "resolve"],
        flags: &[
            ("plot", 1),
            ("profile", 1),
            ("kind", 1),
            ("tool", 1),
            ("set", 1),
            ("proposal", 1),
        ],
    },
    Command {
        path: &["spine", "explain"],
        flags: &[("cwd", 1)],
    },
];

use crate::{
    Result, arg,
    profile::{self, Request},
};
pub fn show(args: &clap::ArgMatches) -> Result<serde_json::Value> {
    let mut req = Request::new(arg(args, "plot").ok_or("missing --plot")?);
    // Matches the `ikarus launch` default so a pre-launch check resolves the same worker.
    req.worker = arg(args, "tool").unwrap_or("claude");
    req.kind = arg(args, "kind").unwrap_or("planning");
    req.profile = arg(args, "profile");
    req.proposal =
        toml::from_str(arg(args, "proposal").unwrap_or("")).map_err(|_| "invalid proposal")?;
    let mut sets = String::new();
    for s in args.get_many::<String>("set").into_iter().flatten() {
        let (key, value) = s.split_once('=').ok_or("expected --set key=value")?;
        if !key.split('.').all(crate::valid_id) || !value.split('.').all(crate::valid_id) {
            return Err("invalid --set".into());
        }
        let value = if matches!(value, "true" | "false") || value.parse::<u8>().is_ok() {
            value.to_string()
        } else {
            format!("{value:?}")
        };
        sets.push_str(&format!("{key}={value}\n"));
    }
    req.order = toml::from_str(&sets).map_err(|_| "invalid or duplicate --set")?;
    serde_json::to_value(profile::load(req)?).map_err(|e| e.to_string())
}

// Fresh workers, proof sessions and reviewers share the same explicit opt-outs.
pub fn full_permission(tool: &str, plot: &str) -> Result<bool> {
    let cfg = slop_core::api::config::Config::load(&crate::home()?, [])
        .map_err(|_| "invalid permission configuration")?;
    let mut full = true;
    for key in [
        "permissions.mode".to_string(),
        format!("permissions.{tool}.mode"),
        format!("permissions.{tool}.{plot}.mode"),
    ] {
        if let Some(value) = cfg.get(&key) {
            full = match value.as_str() {
                Some("full") => true,
                Some("ask-first") => false,
                _ => return Err("expected full or ask-first permission mode".into()),
            };
        }
    }
    Ok(full)
}
