pub use crate::COMMANDS;
use crate::repo::{self, Error};
use slop_core::api::{Unavailable, doctor::Check, units::Unit};
use slop_core::{
    doctor::Status,
    hosts::Part,
    units::{Account, Schedule},
};
use std::{ffi::OsString, path::Path, process::ExitCode};
pub const CHECKS: &[Check] = &[Check {
    name: "mainframe-history",
    run: |paths| {
        let Ok(r) = repo::Repo::load(paths) else {
            return Status::Problem("invalid mainframe settings");
        };
        if !r.dir.is_dir() {
            return Status::Disabled;
        }
        let copy = match crate::bundle::outside(&r) {
            Ok(None) => return Status::Problem("no copy outside this disk, set paths.bundle"),
            other => other.ok().flatten(),
        };
        if copy
            .and_then(|p| p.symlink_metadata().ok())
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() <= 2 * 86400)
        {
            Status::Healthy
        } else {
            Status::Problem("missing or stale mainframe bundle")
        }
    },
}];
pub const UNITS: &[Unit] = &[
    Unit {
        name: "slop-cellar",
        args: &["cellar", "sweep", "--kind", "scheduled"],
        part: Part::AgentHosts,
        feature: "core",
        account: Account::Agent,
        schedule: Schedule::Daily(&[8, 20]),
    },
    #[cfg(target_os = "linux")]
    Unit {
        name: "slop-drive-cellar",
        args: &["cellar", "drive-sync"],
        part: Part::AgentHosts,
        feature: "drive_sync",
        account: Account::Agent,
        schedule: Schedule::EverySeconds(300),
    },
];

pub struct Lease {
    _lock: slop_core::api::lock::Lock,
}

/// The notes below a folder in order, without links and hidden entries. A linked folder has none.
pub fn notes(dir: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let mut all = Vec::new();
    if dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        crate::lint::files(dir, &mut all).map_err(|Error(_, msg)| msg)?;
    }
    all.retain(|p| p.extension().is_some_and(|e| e == "md"));
    all.sort();
    Ok(all)
}

/// The root is the external Git directory shared by all writers.
pub fn acquire(root: &Path) -> Result<Lease, Unavailable> {
    crate::lease::lock(root)
        .map(|_lock| Lease { _lock })
        .map_err(|_| Unavailable)
}

// Preserve the literal -- boundary and provider flags before clap consumes them.
pub fn run(argv: &[OsString]) -> Option<ExitCode> {
    let mut args = argv
        .iter()
        .map(|a| a.to_str().unwrap_or_default())
        .collect::<Vec<_>>();
    let mut json = args.first() == Some(&"--json");
    if json {
        args.remove(0);
    }
    if !matches!(args.first(), Some(&"mainframe" | &"cellar")) || args.len() < 2 {
        return None;
    }
    args.remove(0);
    let mut literal = false;
    args.retain(|a| {
        if *a == "--" {
            literal = true
        }
        if !literal && *a == "--json" {
            json = true;
            false
        } else {
            true
        }
    });
    if args
        .iter()
        .take_while(|a| **a != "--")
        .any(|a| matches!(*a, "--help" | "-h"))
        || args.is_empty()
    {
        return None;
    }
    if args[0] == "obsidian" {
        return Some(ExitCode::from(crate::obsidian::run(&args[1..])));
    }
    let result = if argv.iter().any(|a| a.to_str().is_none()) {
        Err(Error(2, "expected UTF-8".into()))
    } else {
        repo::dispatch(args[0], &args[1..])
    };
    let (code, text) = match result {
        Ok(s) => (0, s),
        Err(Error(c, s)) => (c, s),
    };
    if json {
        let key = if code == 0 { "result" } else { "error" };
        println!(
            "{}",
            serde_json::json!({"v":1,"ok":code==0,"exit_code":code,(key):text})
        );
    } else if code == 0 {
        print!("{text}")
    } else {
        eprintln!("{text}")
    }
    Some(ExitCode::from(code))
}
