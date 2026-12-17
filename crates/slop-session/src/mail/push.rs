use super::{Result, arg};
use clap::ArgMatches;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slop_core::api::{envelope::Operation, process};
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
    let out = process::run(
        Command::new("git")
            .args([
                "-C",
                ws,
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE"),
        Duration::from_secs(45),
        1024 * 1024,
    )
    .ok()?;
    (out.code == 0).then_some(out.stdout)
}

fn scan(ws: &str) -> bool {
    let Ok(bin) = std::env::current_exe() else {
        return false;
    };
    let Ok(out) = process::run(
        Command::new(bin).args(["quality", "--root", ws]),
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
        if !(7..=40).contains(&self.head.len()) || !self.head.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("--head must be a 7-40 character hex commit SHA");
        }
        if self.base.as_ref().is_some_and(|b| {
            !(1..=128).contains(&b.len())
                || b.starts_with('-')
                || b.contains("..")
                || !b
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c))
        }) {
            return Err("invalid --base ref or commit");
        }
        Ok(())
    }

    pub(crate) fn local(&self) -> Result<Value> {
        self.validate()?;
        let ws = &self.workspace;
        let head = git(ws, &["rev-parse", "HEAD"]);
        let matches = head
            .as_ref()
            .is_some_and(|h| h.starts_with(self.head.to_ascii_lowercase().as_bytes()));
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
            checks["leak_scan"] = (self.passed(&checks) && scan(ws)).into();
        }
        if matches && (head != git(ws, &["rev-parse", "HEAD"]) || !clean()) {
            checks["head_match"] = json!(head == git(ws, &["rev-parse", "HEAD"]));
            checks["clean_tree"] = false.into();
        }
        Ok(checks)
    }

    fn passed(&self, v: &Value) -> bool {
        v["head_match"] == true
            && v["clean_tree"] == true
            && (self.base.is_none() || v["base_ancestor"] == true)
    }
}

pub(super) fn check(
    m: &ArgMatches,
    host: &str,
    subject: &str,
    body: &str,
) -> Result<(bool, Value)> {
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
    if !checks.as_object().is_some_and(|obj| {
        obj.len() == 2 + usize::from(probe.base.is_some()) + usize::from(probe.check_leak)
            && obj.iter().all(|(k, v)| {
                matches!(
                    k.as_str(),
                    "head_match" | "clean_tree" | "base_ancestor" | "leak_scan"
                ) && v.is_boolean()
            })
    }) {
        return Err("malformed push verification");
    }
    Ok((
        probe.passed(&checks) && (!probe.check_leak || checks["leak_scan"] == true),
        checks,
    ))
}
