mod install;
mod mutate;
mod record;
mod vm;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "install") {
        return install::install(&args[1..]);
    }
    std::env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())?;
    match args.first().map(String::as_str) {
        Some("graph") => graph(),
        Some("mutate") => mutate::run(&args[1..]),
        Some("vm-gh-login") => vm::run(&args[1..]),
        Some("assets") => assets(),
        Some("record") if args == ["record", "kickoff"] => record::kickoff(),
        _ => Err("expected graph, assets, install, mutate, vm-gh-login or record kickoff".into()),
    }
}

fn graph() -> Result<()> {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--locked",
            "--format-version=1",
            "--all-features",
        ])
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    let members = metadata["workspace_members"]
        .as_array()
        .ok_or("missing workspace")?;
    let mut names = BTreeMap::new();
    for package in metadata["packages"].as_array().ok_or("missing packages")? {
        if members.contains(&package["id"]) {
            names.insert(
                package["id"].as_str().unwrap(),
                package["name"].as_str().unwrap(),
            );
        }
    }
    let mut actual = BTreeMap::new();
    for node in metadata["resolve"]["nodes"]
        .as_array()
        .ok_or("missing resolution")?
    {
        let Some(&name) = names.get(node["id"].as_str().unwrap()) else {
            continue;
        };
        let mut edges = BTreeSet::new();
        for dep in node["deps"].as_array().unwrap() {
            if let Some(&target) = names.get(dep["pkg"].as_str().unwrap()) {
                if target == "slop-testkit"
                    && dep["dep_kinds"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|k| k["kind"] == "dev")
                {
                    continue;
                }
                edges.insert(target);
            }
        }
        actual.insert(name, edges);
    }
    check_edges(actual)?;
    println!("workspace graph verified");
    Ok(())
}

fn check_edges(mut actual: BTreeMap<&str, BTreeSet<&str>>) -> Result<()> {
    let mut libraries = BTreeSet::from(["slop-core"]);
    for (name, extra) in [
        ("slop-transcripts", &[][..]),
        ("slop-policy", &[]),
        ("slop-secrets", &["slop-policy"]),
        ("slop-cellar", &[]),
        ("slop-spine", &[]),
        (
            "slop-session",
            &[
                "slop-transcripts",
                "slop-policy",
                "slop-spine",
                "slop-cellar",
            ],
        ),
        ("slop-setup", &["slop-policy", "slop-spine"]),
        ("slop-serve", &["slop-transcripts"]),
        ("slop-tools", &["slop-secrets"]),
    ] {
        libraries.insert(name);
        let mut expected = BTreeSet::from(["slop-core"]);
        expected.extend(extra);
        let edges = actual
            .remove(name)
            .ok_or_else(|| format!("missing {name}"))?;
        if expected != edges {
            return Err(format!("{name}: expected {expected:?}, found {edges:?}").into());
        }
    }
    for (name, expected) in [
        ("slop", libraries),
        ("slop-core", BTreeSet::new()),
        ("slop-testkit", BTreeSet::new()),
        ("xtask", BTreeSet::new()),
    ] {
        let edges = actual
            .remove(name)
            .ok_or_else(|| format!("missing {name}"))?;
        if expected != edges {
            return Err(format!("{name}: expected {expected:?}, found {edges:?}").into());
        }
    }
    if !actual.is_empty() {
        return Err(format!("unexpected workspace members {actual:?}").into());
    }
    Ok(())
}

fn files(root: &Path, paths: &mut BTreeSet<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            files(&entry.path(), paths)?;
        } else if kind.is_file() {
            paths.insert(entry.path());
        } else {
            return Err(format!("invalid asset {:?}", entry.path()).into());
        }
    }
    Ok(())
}

// These instructions use the Rust CLI. Every other source still mirrors the legacy tree.
const PORTED: &[&str] = &[
    "assets/home/global.md",
    "assets/home/orca/bots/bot.md",
    "assets/home/orca/bots/dispatcher.md",
    "assets/home/orca/bots/lead.md",
    "assets/plots/code/plot.md",
    "assets/plots/freeform/plot.md",
    "assets/plots/inject/conventions.md",
    "assets/plots/inject/local-qa-drive.md",
    "assets/plots/inject/local-qa-gates.md",
    "assets/plots/inject/project.md",
    "assets/plots/inject/security-classes.md",
    "assets/plots/inject/target.md",
    "assets/plots/inject/test-guide-access.md",
    "assets/plots/slopmeister/conventions.md",
    "assets/plots/slopmeister/local-qa-drive.md",
    "assets/plots/slopmeister/local-qa-gates.md",
    "assets/plots/slopmeister/project.md",
    "assets/plots/slopmeister/security-classes.md",
    "assets/plots/slopmeister/tail.md",
    "assets/plots/slopmeister/target.md",
    "assets/plots/slopmeister/test-guide-access.md",
    "assets/skills/bloom/SKILL.md",
    "assets/skills/board/SKILL.md",
    "assets/skills/browser-login/SKILL.md",
    "assets/skills/browser-login/login.md",
    "assets/skills/ci-rerun/SKILL.md",
    "assets/skills/council/SKILL.md",
    "assets/skills/cross-tool-review/SKILL.md",
    "assets/skills/cross-tool-review/agy.md",
    "assets/skills/deliver/SKILL.md",
    "assets/skills/desktop/SKILL.md",
    "assets/skills/dummy/SKILL.md",
    "assets/skills/execute-plan/SKILL.md",
    "assets/skills/glean/SKILL.md",
    "assets/skills/glean/fact-review.md",
    "assets/skills/glean/sessions.md",
    "assets/skills/groom/SKILL.md",
    "assets/skills/harvest/SKILL.md",
    "assets/skills/implement/SKILL.md",
    "assets/skills/local-qa/SKILL.md",
    "assets/skills/merge/SKILL.md",
    "assets/skills/merge/base.md",
    "assets/skills/plot-session/SKILL.md",
    "assets/skills/plot-session/communicate.md",
    "assets/skills/plot-session/dispatcher.md",
    "assets/skills/plot-session/hypergrowth.md",
    "assets/skills/plot-session/manage.md",
    "assets/skills/plot-session/recovery.md",
    "assets/skills/plot-session/swarm-mode.md",
    "assets/skills/prune/SKILL.md",
    "assets/skills/rinse/SKILL.md",
    "assets/skills/ripe/SKILL.md",
    "assets/skills/slot/SKILL.md",
    "assets/skills/sow/SKILL.md",
    "assets/skills/test-guide/SKILL.md",
    "assets/skills/vault-todos/SKILL.md",
    "assets/skills/workstation/SKILL.md",
    "assets/skills/workstation/plots-and-bots.md",
];
const RETIRED: &[&str] = &[
    "src/skills/bloom/scripts/bloom.py",
    "src/skills/board/scripts/board.py",
    "src/skills/browser-login/scripts/authenticator.py",
    "src/skills/browser-login/scripts/browser.py",
    "src/skills/browser-login/scripts/input.cjs",
    "src/skills/browser-login/scripts/own-tabs.cjs",
    "src/skills/browser-login/scripts/posts.cjs",
    "src/skills/ci-rerun/scripts/ci_rerun.py",
    "src/skills/deliver/scripts/deliver.py",
    "src/skills/plot-session/scripts/comm.py",
    "src/skills/plot-session/scripts/context_redispatch.py",
    "src/skills/plot-session/scripts/worker_status.py",
    "src/skills/vault-todos/scripts/vault_todos.py",
];

fn legacy(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    if [
        "slot:up",
        "--slopmeister",
        "slopmeister review",
        "scripts/",
        "bin/slopmeister",
        "vaultgit",
        "slopmeister-vault",
    ]
    .iter()
    .any(|key| line.contains(key))
    {
        return true;
    }
    line.split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .any(|word| {
            let word = word.trim_matches('.');
            matches!(
                word,
                "python" | "python3" | "bash" | "sh" | "zsh" | "node" | "ruby" | "perl"
            ) || word.starts_with("python3.")
                || word.rsplit_once('.').is_some_and(|(_, ext)| {
                    matches!(ext, "py" | "cjs" | "sh" | "mjs" | "js" | "rb" | "pl")
                })
        })
}

fn assets() -> Result<()> {
    let source = Command::new("git")
        .args(["ls-files", "-z", "--", "src/skills", "plots"])
        .output()?;
    if !source.status.success() || source.stdout.is_empty() {
        return Err("cannot enumerate public sources".into());
    }
    let mut copies = BTreeSet::new();
    for dir in ["assets/skills", "assets/plots", "assets/home"] {
        files(Path::new(dir), &mut copies)?;
    }
    let mut differences = 0;
    for name in std::str::from_utf8(&source.stdout)?.split_terminator('\0') {
        if RETIRED.contains(&name) {
            continue;
        }
        let path = Path::new(name);
        let relative = name
            .strip_prefix("src/")
            .or_else(|| {
                name.strip_prefix("plots/")
                    .filter(|p| p.starts_with("home/"))
            })
            .unwrap_or(name);
        let copy = Path::new("assets").join(relative);
        let meta = fs::symlink_metadata(path)?;
        if !copies.remove(&copy)
            || !meta.is_file()
            || meta.permissions().mode() & 0o111
                != fs::metadata(&copy)?.permissions().mode() & 0o111
            || !PORTED.contains(&copy.to_str().unwrap()) && fs::read(path)? != fs::read(&copy)?
        {
            eprintln!("missing or changed {copy:?}");
            differences += 1;
        } else if name.ends_with(".md") {
            for (i, line) in fs::read_to_string(&copy)?.lines().enumerate() {
                if legacy(line) {
                    eprintln!(
                        "{}:{}: legacy command, interpreter or script reference",
                        copy.display(),
                        i + 1
                    );
                    differences += 1;
                }
            }
        }
    }
    for path in copies {
        eprintln!("extra {path:?}");
        differences += 1;
    }
    if differences != 0 {
        return Err(format!("{differences} asset differences").into());
    }
    println!("public assets match");
    Ok(())
}
