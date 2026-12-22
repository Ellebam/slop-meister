use super::{Allocation, FILE, Row, data_root, live, number, read};
use crate::{
    launch::pin,
    workspace::{self, absent},
};
use slop_spine::ship::output;
use std::{fs, path::Path, process::Command};

/// Reads the slot from the state folder. The copy in the worktree must equal it.
/// `finish` completes a removal that stopped halfway, so with a slot number that copy may be missing.
pub(crate) fn owned(
    repo: &Path,
    ws: &Path,
    plot: &str,
    wanted: Option<&str>,
    finish: bool,
) -> Result<Allocation, String> {
    let file = ws.join(FILE);
    let copy = if finish && wanted.is_some() && absent(&file) {
        if !pin::namesakes(ws)?.is_empty() {
            return Err(
                "another repository has a workspace with this name, slot owner unknown".into(),
            );
        }
        None
    } else {
        Some(read(&file)?)
    };
    let n = wanted
        .or(copy.as_ref().map(|c| c["SLOT"].as_str()))
        .filter(|n| number(n))
        .ok_or("invalid slot number")?;
    let project = format!("{plot}-slot{n}");
    let data = data_root()?.join(&project);
    workspace::private(&data)?;
    let env = read(&data.join(FILE))?;
    if env["SLOT_TARGET"] != plot
        || env["SLOT"] != n
        || ws.file_name().and_then(|v| v.to_str()) != Some(env["SLOT_NAME"].as_str())
        || env.get("SLOT_PROJECT") != Some(&project)
        || env.get("SLOT_DATA").map(Path::new) != Some(data.as_path())
        || copy.as_ref().is_some_and(|c| *c != env)
        || foreign(&env, ws)?
        || live(repo)?.iter().any(|row| {
            row["SLOT_TARGET"] == plot && row["SLOT"] == n && row["SLOT_NAME"] != env["SLOT_NAME"]
        })
    {
        return Err("slot owner mismatch".into());
    }
    let slot = Allocation { env, data };
    slot.check()?;
    Ok(slot)
}

/// A slot record names its workspace but no repository. Its stack file or a live namesake with the same
/// record shows that the slot belongs to another repository.
pub(super) fn foreign(env: &Row, ws: &Path) -> Result<bool, String> {
    Ok(env
        .get("SLOT_COMPOSE")
        .is_some_and(|file| !Path::new(file).starts_with(ws))
        || pin::namesakes(ws)?
            .iter()
            .any(|other| read(&other.join(FILE)).is_ok_and(|row| row == *env)))
}

/// Whether the state folder still holds anything for this slot number.
pub(crate) fn holds(plot: &str, n: &str) -> Result<bool, String> {
    if !number(n) {
        return Err("invalid slot number".into());
    }
    Ok(!absent(&data_root()?.join(format!("{plot}-slot{n}"))))
}

impl Allocation {
    pub fn check(&self) -> Result<(), String> {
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
        // The record goes last, so a release that stops can run again.
        let clear = || -> std::io::Result<()> {
            for entry in fs::read_dir(&self.data)? {
                let entry = entry?;
                if entry.file_name() == FILE {
                    continue;
                }
                if entry.file_type()?.is_dir() {
                    fs::remove_dir_all(entry.path())?;
                } else {
                    fs::remove_file(entry.path())?;
                }
            }
            fs::remove_dir_all(&self.data)
        };
        clear().map_err(|_| "slot data retained".into())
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
