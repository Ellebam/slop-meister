use crate::Result;
use serde_json::Value;
use std::{fs, path::Path, process::Command};

const USAGE: &str = "mutate --file crates/<package>/src/<file>.rs [--re <mutation pattern>]";

pub(super) fn run(args: &[String]) -> Result<()> {
    let [flag, file, rest @ ..] = args else {
        return Err(USAGE.into());
    };
    let parts: Vec<_> = file.split('/').collect();
    let ["crates", package, "src", source @ ..] = parts.as_slice() else {
        return Err(USAGE.into());
    };
    if flag != "--file"
        || source.is_empty()
        || !file.ends_with(".rs")
        || !parts.iter().all(|s| {
            !s.is_empty()
                && *s != ".."
                && *s != "."
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
        || !Path::new(file).is_file()
        || fs::canonicalize(file)? != std::env::current_dir()?.join(file)
        || !matches!(rest, [] | [_, _])
        || !rest.is_empty() && (rest[0] != "--re" || rest[1].is_empty())
    {
        return Err(USAGE.into());
    }
    let version = Command::new("cargo-mutants")
        .args(["mutants", "--version"])
        .output()?;
    if !version.status.success() || version.stdout != b"cargo-mutants 27.1.0\n" {
        return Err("expected cargo-mutants 27.1.0".into());
    }
    let tool = || {
        let mut cmd = Command::new("cargo-mutants");
        cmd.args(["mutants", "--no-config", "--gitignore=true", "--file", file])
            .args(rest);
        cmd
    };
    let list = tool().arg("--list").output()?;
    if !list.status.success() {
        return Err(String::from_utf8_lossy(&list.stderr).into_owned().into());
    }
    if list.stdout.trim_ascii().is_empty() {
        return Err("no matching mutations".into());
    }
    // The top-level target directory is always excluded from the build copy.
    fs::create_dir_all("target")?;
    let scratch = tempfile::tempdir_in(fs::canonicalize("target")?)?;
    let mut run = tool();
    run.env("TMPDIR", scratch.path());
    // The copy has no repository, so the program cannot read its commit there.
    let head = Command::new("git").args(["rev-parse", "HEAD"]).output()?;
    if !head.status.success() {
        return Err("expected a Git checkout".into());
    }
    run.env(
        "SLOP_BUILD_COMMIT",
        String::from_utf8(head.stdout)?.trim_ascii(),
    );
    // --test-package skips CLI tests in the baseline. Pass the same packages to both builds.
    run.args([
        "--jobs",
        "1",
        "--baseline",
        "run",
        // As long as the full test of this project may take.
        "--timeout",
        "1800",
        "--build-timeout",
        "600",
        "--cargo-arg=--locked",
    ]);
    if *package != "slop" {
        run.arg("--cargo-arg=--package=slop");
    }
    let status = run.arg("--output").arg(scratch.path()).status()?;
    if !status.success() {
        return Err(format!("cargo-mutants failed with {status}").into());
    }
    let report: Value =
        serde_json::from_slice(&fs::read(scratch.path().join("mutants.out/outcomes.json"))?)?;
    if report["caught"].as_u64().unwrap_or(0) == 0 || report["caught"] != report["total_mutants"] {
        return Err("expected tests to catch every selected mutant".into());
    }
    Ok(())
}
