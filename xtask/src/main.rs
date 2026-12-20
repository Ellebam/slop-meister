mod install;
mod live;
mod mutate;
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
        Some("live-starts") => live::run(&args[1..]),
        Some("graph") => graph(),
        Some("mutate") => mutate::run(&args[1..]),
        Some("vm-gh-login") => vm::run(&args[1..]),
        Some("assets") => assets(),
        _ => Err("expected graph, assets, install, live-starts, mutate or vm-gh-login".into()),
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
        .args(["ls-files", "--stage", "-z", "--", "assets"])
        .output()?;
    if !source.status.success() || source.stdout.is_empty() {
        return Err("cannot enumerate public assets".into());
    }
    let mut files_on_disk = BTreeSet::new();
    files(Path::new("assets"), &mut files_on_disk)?;
    for item in std::str::from_utf8(&source.stdout)?.split_terminator('\0') {
        let (entry, name) = item.split_once('\t').ok_or("invalid asset entry")?;
        let path = Path::new(name);
        if !files_on_disk.remove(path) || !entry.ends_with(" 0") {
            return Err(format!("missing or unresolved asset {name}").into());
        }
        let executable = fs::symlink_metadata(path)?.permissions().mode() & 0o111 != 0;
        let mode = if executable { "100755 " } else { "100644 " };
        if !entry.starts_with(mode) {
            return Err(format!("unexpected file type or mode for {name}").into());
        }
        if name.ends_with(".py")
            || name.ends_with(".pyc")
            || (executable
                && fs::read_to_string(path)?
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
                    .any(|word| {
                        matches!(word, "python" | "python3" | "uv") || word.starts_with("python3.")
                    }))
        {
            return Err(format!("retired interpreter dependency in {name}").into());
        }
        if name.ends_with(".md") {
            for (i, line) in fs::read_to_string(path)?.lines().enumerate() {
                if legacy(line) {
                    return Err(format!(
                        "{name}:{}: legacy command, interpreter or script reference",
                        i + 1
                    )
                    .into());
                }
            }
        }
    }
    if let Some(extra) = files_on_disk.first() {
        return Err(format!("untracked asset {extra:?}").into());
    }
    println!("public assets verified");
    Ok(())
}
