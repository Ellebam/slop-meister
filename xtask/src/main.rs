mod install;
mod record;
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
        Some("assets") => assets(),
        Some("record") if args == ["record", "kickoff"] => record::kickoff(),
        _ => Err("expected graph, assets, install or record kickoff".into()),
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
            || fs::read(path)? != fs::read(&copy)?
        {
            eprintln!("missing or changed {copy:?}");
            differences += 1;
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
