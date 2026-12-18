use super::{Result, arg};
use clap::ArgMatches;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slop_core::api::{envelope::Operation, process, validate::is_git_sha};
use std::process::Command;
use std::time::Duration;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Probe {
    workspace: String,
    head: String,
    base: Option<String>,
    check_leak: bool,
}

fn git(ws: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut cmd = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") && key != "GIT_CEILING_DIRECTORIES" {
            cmd.env_remove(key);
        }
    }
    let out = process::run(
        cmd.current_dir(ws)
            .args([
                "--no-replace-objects",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args),
        Duration::from_secs(45),
        1024 * 1024,
    )
    .ok()?;
    (out.code == 0).then_some(out.stdout)
}

fn scan(ws: &str) -> bool {
    // A subdirectory would run the non-Git inventory without outgoing history.
    if !std::path::Path::new(ws).join(".git").exists() {
        return false;
    }
    let Ok(bin) = std::env::current_exe() else {
        return false;
    };
    let Ok(out) = process::run(
        Command::new(bin).args(["quality", "--inventory", "--root", ws]),
        Duration::from_secs(45),
        1024 * 1024,
    ) else {
        return false;
    };
    out.code == 0
        && [out.stdout, out.stderr]
            .iter()
            .all(|v| !String::from_utf8_lossy(v).contains("private identifiers not checked"))
}

impl Probe {
    fn validate(&self) -> Result<()> {
        super::bot::workspace(&self.workspace)?;
        if !matches!(self.head.len(), 7..=40 | 64)
            || !self.head.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(
                "use --head with git rev-parse HEAD (40 or 64 hex digits, or a 7-40 digit prefix)",
            );
        }
        if self.base.as_ref().is_some_and(|b| {
            !(1..=128).contains(&b.len())
                || b.starts_with('-')
                || b.contains("..")
                || !b
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c))
        }) {
            return Err("use --base with a single ancestor ref or commit, not a range");
        }
        Ok(())
    }

    pub(crate) fn local(&self) -> Result<Value> {
        self.validate()?;
        let ws = &self.workspace;
        let current = || {
            let raw = git(ws, &["rev-parse", "--verify", "HEAD"])?;
            let id = std::str::from_utf8(&raw).ok()?.trim();
            is_git_sha(id).then(|| id.to_owned())
        };
        let head = current();
        let matches = head
            .as_ref()
            .is_some_and(|id| id.starts_with(&self.head.to_ascii_lowercase()));
        let clean = || {
            git(ws, &["status", "--porcelain", "--untracked-files=no"])
                .is_some_and(|v| v.is_empty())
        };
        let mut checks = json!({"head_match":matches,"clean_tree":clean()});
        if let Some(base) = &self.base {
            checks["base_ancestor"] = git(ws, &["merge-base", "--is-ancestor", base, "HEAD"])
                .is_some()
                .into();
        }
        if self.check_leak {
            checks["leak_scan"] =
                (checks.as_object().unwrap().values().all(|v| v == true) && scan(ws)).into();
        }
        if matches {
            checks["head_match"] = json!(head == current());
            checks["clean_tree"] = json!(checks["clean_tree"] == true && clean());
        }
        Ok(checks)
    }
}

pub(super) fn check(
    m: &ArgMatches,
    host: &str,
    subject: &str,
    body: &str,
) -> Result<(Option<&'static str>, Value)> {
    let probe = Probe {
        workspace: arg(m, "workspace").ok_or("missing --workspace")?.into(),
        head: arg(m, "head").ok_or("missing --head")?.to_ascii_lowercase(),
        base: arg(m, "base").map(String::from),
        check_leak: m.get_flag("check-leak"),
    };
    probe.validate()?;
    if ![subject, body]
        .iter()
        .any(|s| s.to_ascii_lowercase().contains(&probe.head))
    {
        return Err("push-gate clearance subject or body must name --head");
    }
    let checks = if host == "local" {
        probe.local()?
    } else {
        crate::remote::request(
            host,
            Operation::WorkerStatus,
            json!({"host":host,"push":probe}),
            false,
        )
        .map_err(|_| "push verification probe failed")?
    };
    let mut required = vec![
        (
            "head_match",
            "check --workspace and set --head to git rev-parse HEAD",
        ),
        (
            "clean_tree",
            "inspect git status in --workspace and commit intended changes",
        ),
    ];
    if probe.base.is_some() {
        required.push((
            "base_ancestor",
            "fetch and verify --base is an ancestor of HEAD",
        ));
    }
    if probe.check_leak {
        required.push((
            "leak_scan",
            "--check-leak failed, run slop quality --inventory --root <workspace> on the worker",
        ));
    }
    let invalid = "malformed push verification";
    if checks.as_object().map(serde_json::Map::len) != Some(required.len()) {
        return Err(invalid);
    }
    let mut failure = None;
    for (key, hint) in required {
        if !checks[key].as_bool().ok_or(invalid)? {
            failure.get_or_insert(hint);
        }
    }
    Ok((failure, checks))
}
