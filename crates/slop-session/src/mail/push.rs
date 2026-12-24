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

const SCAN_LIMIT: Duration = Duration::from_secs(45);
const REASON_LIMIT: usize = 400;

// The text of a failed check can come from another host, so keep one bounded printable line.
fn reason(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::clients::sanitize_text(&line, REASON_LIMIT)
}

// The place of a match can hold the value too, for example in a file name, so it stays on the worker.
fn placeless(message: &str) -> &str {
    if message.ends_with(": private identifier or secret") {
        "private identifier or secret found, run ikarus quality --inventory --root <workspace> on the worker to see where"
    } else {
        message
    }
}

fn scan(ws: &str) -> std::result::Result<(), String> {
    // A subdirectory would run the non-Git inventory without outgoing history.
    if !std::path::Path::new(ws).join(".git").exists() {
        return Err("--workspace is not the root of a Git checkout".into());
    }
    let bin =
        std::env::current_exe().map_err(|e| format!("cannot find the ikarus program: {e}"))?;
    let out = process::run(
        Command::new(bin).args(["quality", "--inventory", "--root", ws]),
        SCAN_LIMIT,
        1024 * 1024,
    )
    .map_err(|e| format!("ikarus quality did not run: {e}"))?;
    // The process helper gives this code to a command it had to stop.
    if out.code == 124 {
        return Err(format!(
            "ikarus quality did not end within {} s",
            SCAN_LIMIT.as_secs()
        ));
    }
    let text = [out.stderr, out.stdout].map(|v| String::from_utf8_lossy(&v).trim().to_owned());
    if text
        .iter()
        .any(|v| v.contains("private identifiers not checked"))
    {
        return Err("private identifiers not checked".into());
    }
    if out.code != 0 {
        let message = text.iter().find(|v| !v.is_empty());
        let message = message.map_or("no message", |v| placeless(v));
        return Err(reason(&format!(
            "{message} (ikarus quality exit code {})",
            out.code
        )));
    }
    Ok(())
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
            checks["leak_scan"] = false.into();
            if checks
                .as_object()
                .unwrap()
                .iter()
                .all(|(k, v)| k == "leak_scan" || v == true)
            {
                match scan(ws) {
                    Ok(()) => checks["leak_scan"] = true.into(),
                    Err(why) => checks["leak_reason"] = why.into(),
                }
            }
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
) -> Result<(Option<String>, Value)> {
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
    let mut checks = if host == "local" {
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
            "--check-leak failed, run ikarus quality --inventory --root <workspace> on the worker",
        ));
    }
    let failure = verdict(&mut checks, required)?;
    Ok((failure, checks))
}

// The checks can come from another host. An older worker sends no reason, so the hint alone still has to work.
fn verdict(checks: &mut Value, required: Vec<(&str, &str)>) -> Result<Option<String>> {
    let invalid = "malformed push verification";
    let mut fields = required.len();
    let mut why = String::new();
    if let Some(text) = checks.get("leak_reason") {
        if checks["leak_scan"] != false {
            return Err(invalid);
        }
        why = reason(text.as_str().ok_or(invalid)?);
        fields += 1;
    }
    if checks.as_object().map(serde_json::Map::len) != Some(fields) {
        return Err(invalid);
    }
    let mut failure = None;
    for (key, hint) in required {
        if !checks[key].as_bool().ok_or(invalid)? {
            failure.get_or_insert_with(|| match key {
                "leak_scan" if !why.is_empty() => format!("--check-leak failed: {why}"),
                _ => hint.into(),
            });
        }
    }
    if !why.is_empty() {
        checks["leak_reason"] = why.into();
    }
    Ok(failure)
}

#[test]
fn a_leak_reason_from_another_host_is_optional_and_bounded() {
    let read = |mut checks: Value| {
        verdict(&mut checks, vec![("leak_scan", "old hint")]).map(|text| (text, checks))
    };
    assert_eq!(read(json!({"leak_scan":true})).unwrap().0, None);
    let (older, _) = read(json!({"leak_scan":false})).unwrap();
    assert_eq!(older.unwrap(), "old hint");
    let place = placeless("notes-SYNTHETIC_99.md:1: private identifier or secret");
    assert!(place.starts_with("private identifier or secret found") && !place.contains("99"));
    let noisy = format!("a.md:1:\u{1b}[31m\u{202e}\n secret {}", "x".repeat(900));
    let (text, checks) = read(json!({"leak_scan":false,"leak_reason":noisy})).unwrap();
    let text = text.unwrap();
    assert!(
        text.starts_with("--check-leak failed: a.md:1:\\u{1b}[31m\\u{202e} secret xx"),
        "{text}"
    );
    assert!(checks["leak_reason"].as_str().unwrap().len() < REASON_LIMIT + 20);
    for bad in [
        json!({"leak_scan":true,"leak_reason":"passed anyway"}),
        json!({"leak_scan":false,"leak_reason":7}),
        json!({"leak_scan":false,"other":"field"}),
        json!({"leak_reason":"no result"}),
    ] {
        assert_eq!(read(bad).unwrap_err(), "malformed push verification");
    }
}
