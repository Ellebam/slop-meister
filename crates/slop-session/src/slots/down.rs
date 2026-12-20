use super::{Allocation, FILE, data_root, live, read};
use crate::workspace;
use slop_spine::ship::output;
use std::{fs, path::Path, process::Command};

pub(crate) fn owned(
    repo: &Path,
    ws: &Path,
    plot: &str,
    wanted: Option<&str>,
) -> Result<Allocation, String> {
    let env = read(&ws.join(FILE))?;
    let n = &env["SLOT"];
    let project = format!("{plot}-slot{n}");
    let data = data_root()?.join(&project);
    if env["SLOT_TARGET"] != plot
        || wanted.is_some_and(|v| v != n)
        || ws.file_name().and_then(|v| v.to_str()) != Some(env["SLOT_NAME"].as_str())
        || env.get("SLOT_PROJECT") != Some(&project)
        || env.get("SLOT_DATA").map(Path::new) != Some(data.as_path())
        || live(repo)?
            .iter()
            .filter(|row| row["SLOT_TARGET"] == plot && row["SLOT"] == *n)
            .count()
            != 1
    {
        return Err("slot owner mismatch".into());
    }
    workspace::private(&data)?;
    let slot = Allocation { env, data };
    slot.check()?;
    Ok(slot)
}

impl Allocation {
    fn check(&self) -> Result<(), String> {
        if self.data.join("tester.json").symlink_metadata().is_ok()
            || read(&self.data.join(FILE))? != self.env
        {
            return Err("check lease or inconsistent slot data".into());
        }
        Ok(())
    }
    pub fn stop(&self) -> Result<(), String> {
        self.check()?;
        if !self.env.contains_key("SLOT_COMPOSE") {
            return Ok(());
        }
        let filter = format!(
            "label=com.docker.compose.project={}",
            self.env["SLOT_PROJECT"]
        );
        for kind in ["container", "volume", "network"] {
            let list = || {
                let mut cmd = Command::new("docker");
                cmd.args([kind, "ls", "--quiet", "--filter", &filter]);
                if kind == "container" {
                    cmd.arg("--all");
                }
                output(&mut cmd)
            };
            let ids = list()?;
            if !ids.is_empty() {
                if ids.lines().any(|id| {
                    id.is_empty() || id.starts_with('-') || id.chars().any(char::is_whitespace)
                }) {
                    return Err("invalid resource id".into());
                }
                let mut cmd = Command::new("docker");
                cmd.args([kind, "rm"]);
                if kind == "container" {
                    cmd.args(["--force", "--volumes"]);
                }
                output(cmd.args(ids.lines()))?;
                if !list()?.is_empty() {
                    return Err("compose resources remain".into());
                }
            }
        }
        Ok(())
    }
    pub fn release(&self) -> Result<(), String> {
        self.check()?;
        fs::remove_dir_all(&self.data).map_err(|_| "slot data retained".into())
    }
}
use serde_json::{Value, json};
pub(crate) fn run(
    action: &str,
    args: &[&str],
    m: &clap::ArgMatches,
    render: crate::api::Renderer,
) -> Result<Value, String> {
    let down = action == "down";
    let slot = if down {
        m.get_one::<String>("slot").map(String::as_str)
    } else {
        None
    };
    let force = down && m.get_flag("force");
    if let Some(host) = m.get_one::<String>("host") {
        return crate::remote::request(
            host,
            slop_core::api::envelope::Operation::Slots,
            json!({"host":host,"action":action,"args":args,"slot":slot,"force":force}),
            down,
        );
    }
    execute(action, args, slot, force, render)
}
pub(crate) fn execute(
    action: &str,
    args: &[&str],
    slot: Option<&str>,
    force: bool,
    render: crate::api::Renderer,
) -> Result<Value, String> {
    match (action, args) {
        ("status", _) if slot.is_none() && !force => super::status(args, render).map(Value::String),
        ("down", [repo, plot, name])
            if crate::plots::name(plot)
                && crate::plots::name(name)
                && name.starts_with(&format!("{plot}-")) =>
        {
            let root = Path::new(repo)
                .canonicalize()
                .map_err(|_| "invalid slot checkout")?;
            workspace::remove(
                &root.join(".worktrees").join(name),
                force,
                Some((plot, slot)),
            )
        }
        _ => Err("expected slot status [repo] or slot down repo plot name".into()),
    }
}
