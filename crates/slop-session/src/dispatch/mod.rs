use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["dispatch"],
    flags: &[("open", 0), ("host-name", 0), ("model", 1)],
}];

use crate::{
    api::Renderer,
    clients::{self, quote},
    launch::{self, Options},
    workspace,
};
use clap::ArgMatches;
use serde_json::{Value, json};
use slop_core::api::hosts;
use std::{
    collections::BTreeMap,
    env,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::Command as Process,
};

pub(crate) fn run(args: &[&str], m: &ArgMatches, render: Renderer) -> Result<Value, String> {
    let tool = args.first().copied().unwrap_or("claude");
    if args.len() > 2
        || !matches!(tool, "claude" | "codex")
        || args.len() == 2 && m.get_flag("host-name")
    {
        return Err("expected [claude|codex] [name|--host-name]".into());
    }
    let paths = workspace::home()?;
    let name = if m.get_flag("host-name") {
        let alias = hosts::own(&paths.config().join("host")).map_err(|_| "missing host alias")?;
        format!("{alias}-{tool}")
    } else {
        args.get(1).copied().unwrap_or_default().into()
    };
    if (args.len() == 2 || m.get_flag("open")) && (!crate::plots::name(&name) || name.len() > 64) {
        return Err("expected dispatcher name".into());
    }
    let mut flags = BTreeMap::from([
        ("directory".into(), vec![]),
        ("tool".into(), vec![tool.into()]),
    ]);
    if let Some(values) = m.get_many::<String>("model") {
        let list: Vec<_> = values.cloned().collect();
        if list.len() != 1
            || list[0].trim().is_empty()
            || list[0].starts_with('-')
            || list[0].chars().any(char::is_control)
        {
            return Err("invalid dispatcher model".into());
        }
        flags.insert("model".into(), list);
    }
    if !name.is_empty() {
        let marker = if tool == "claude" {
            format!("--remote-control={name}")
        } else {
            format!("slopmeister-dispatcher={name} role=standing")
        };
        let ps = slop_core::api::process::run(
            Process::new("ps").args(["-Aww", "-o", "args="]),
            std::time::Duration::from_secs(10),
            16 * 1024 * 1024,
        )
        .map_err(|_| "cannot check dispatcher name")?;
        if ps.code != 0 {
            return Err("cannot inspect dispatcher processes".into());
        }
        if String::from_utf8_lossy(&ps.stdout).lines().any(|line| {
            line.contains(&marker)
                && line
                    .split_whitespace()
                    .any(|word| Path::new(word).file_name().is_some_and(|v| v == tool))
        }) {
            return Err("dispatcher name already in use".into());
        }
    }
    let task = format!(
        "dispatcher-{}-{tool}-{}",
        if name.is_empty() { "unnamed" } else { &name },
        clients::uuid()
    );
    let o = Options {
        repo: None,
        plot: "slopmeister".into(),
        name: task,
        slot: false,
        flags,
        native: vec![],
    };
    launch::prepare(
        &o,
        render,
        None,
        None,
        Some((&name, m.get_flag("open"))),
        &mut None,
    )
}

pub(crate) fn start(
    o: &Options,
    policy: clients::Policy,
    state: &Value,
    settings: &slop_spine::profile::Resolved,
    name: &str,
    open: bool,
) -> Result<Value, String> {
    let ws = Path::new(
        state["worktree"]
            .as_str()
            .ok_or("missing dispatcher workspace")?,
    );
    let home = PathBuf::from(env::var_os("HOME").ok_or("missing home")?);
    let source = if o.tool() == "codex" {
        ".agents"
    } else {
        ".claude"
    };
    let body = workspace::read(&instructions(&ws.join(source).join("skills")))?;
    let mut kickoff = String::from_utf8(body).map_err(|_| "invalid dispatcher instructions")?;
    if !name.is_empty() && o.tool() == "codex" {
        kickoff.insert_str(
            0,
            &format!("slopmeister-dispatcher={name} role=standing\n\n"),
        );
    }
    let dir = env::var_os("DISPATCH_STATE_DIR")
        .map(PathBuf::from)
        .unwrap_or(workspace::home()?.state().join("dispatch"));
    launch::pin::ensure(&dir)?;
    let file = dir.join(format!("{}.md", o.name));
    let script = dir.join(format!("{}.command", o.name));
    let line = clients::script(o, policy, &home, state, settings, &file, name)?;
    clients::write(&file, &kickoff, 0o600)?;
    clients::write(&script, &line, 0o700)?;
    if env::var("DISPATCH_NO_LAUNCH").as_deref() == Ok("1") {
        return Ok(
            json!({"workspace":ws,"skipped":true,"kickoff":file,"command":line,"release":state["release"]}),
        );
    }
    if open {
        clients::register(ws, true)?;
        let result = clients::orca(&[
            "terminal",
            "create",
            "--worktree",
            &format!("path:{}", ws.display()),
            "--title",
            &format!("{name} dispatcher"),
            "--command",
            &quote(&script.to_string_lossy()),
        ])
        .map_err(|_| "uncertain_mutation")?;
        let terminal = result["terminal"]["handle"]
            .as_str()
            .filter(|v| v.starts_with("term_"))
            .ok_or("uncertain_mutation")?;
        return Ok(json!({"workspace":ws,"terminal":terminal,"release":state["release"]}));
    }
    let mut run = Process::new(script);
    if o.tool() == "claude" {
        run.env_remove("CLAUDE_CONFIG_DIR");
    }
    Err(format!(
        "dispatcher execution failed: {}",
        run.exec().kind()
    ))
}

/// A workspace from an older release has the older folder.
fn instructions(skills: &Path) -> PathBuf {
    let [new, old] =
        ["launch-agent", "plot-session"].map(|name| skills.join(name).join("dispatcher.md"));
    if new.exists() { new } else { old }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_workspace_still_gives_the_dispatcher_its_text() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["plot-session", "launch-agent"] {
            let file = dir.path().join(name).join("dispatcher.md");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, name).unwrap();
            assert_eq!(instructions(dir.path()), file);
        }
    }
}
