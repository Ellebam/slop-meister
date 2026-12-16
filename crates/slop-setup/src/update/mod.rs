use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["update"],
    flags: &[("to", 1), ("rollback", 0), ("local", 1)],
}];

use crate::{config, install};
use slop_core::{lock::Lock, paths::Paths, process, release::Digest};
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::Duration,
};

const REPO: &str = "Ellebam/slop-meister";
const WORKFLOW: &str = "Ellebam/slop-meister/.github/workflows/slop.yml";

pub(crate) fn release(root: &Path, link: &str) -> io::Result<Option<PathBuf>> {
    let dest = match fs::read_link(root.join(link)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let invalid = || io::Error::other("invalid release link");
    let id = dest
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(invalid)?;
    let digest = Digest::try_from(id.to_string()).map_err(|_| invalid())?;
    if dest != Path::new("releases").join(id) {
        return Err(invalid());
    }
    let path = root.join(&dest);
    install::parents(&path, false)?;
    let exe = path.join("slop");
    let info = exe.symlink_metadata()?;
    if !info.is_file()
        || info.uid() != rustix::process::getuid().as_raw()
        || info.mode() & 0o777 != 0o755
        || Digest::of(&exe)? != digest
    {
        return Err(invalid());
    }
    Ok(Some(dest))
}

fn switch(root: &Path, next: &Path) -> io::Result<()> {
    let old = release(root, "current")?;
    release(root, "previous")?;
    if old.as_deref() == Some(next) {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(root)?;
    symlink(next, temp.path().join("current"))?;
    if let Some(old) = old {
        symlink(old, temp.path().join("previous"))?;
        fs::rename(temp.path().join("previous"), root.join("previous"))?;
    }
    fs::rename(temp.path().join("current"), root.join("current"))
}

fn verify(
    root: &Path,
    artifacts: &Path,
    expected: &Digest,
    revision: &str,
    pr: u64,
    gh: &Path,
) -> io::Result<()> {
    if revision.len() != 40 || !revision.bytes().all(|c| c.is_ascii_hexdigit()) || pr == 0 {
        return Err(io::Error::other("invalid build identity"));
    }
    let name = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "slop-x86_64-unknown-linux-musl",
        ("macos", "aarch64") => "slop-aarch64-apple-darwin",
        _ => return Err(io::Error::other("unsupported platform")),
    };
    let input = artifacts.join(name);
    let list = artifacts.join("SHA256SUMS");
    let bundle = artifacts.join("bundle.json");
    for (path, limit) in [
        (&input, 128 * 1024 * 1024),
        (&bundle, 4 * 1024 * 1024),
        (&list, 256),
    ] {
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || meta.len() > limit {
            return Err(io::Error::other("invalid artifact"));
        }
    }
    let stage = stage_binary(root, &input)?;
    let exe = stage.path().join("slop");
    if Digest::of(&exe)? != *expected
        || fs::read_to_string(list)? != format!("{}  {name}\n", expected.as_str())
    {
        return Err(io::Error::other("digest mismatch"));
    }
    let mut command = std::process::Command::new(gh);
    command
        .args(["attestation", "verify"])
        .arg(&exe)
        .arg("--bundle")
        .arg(bundle)
        .args([
            "--repo",
            REPO,
            "--signer-workflow",
            WORKFLOW,
            "--cert-oidc-issuer",
            "https://token.actions.githubusercontent.com",
            "--source-digest",
            revision,
            "--source-ref",
            &format!("refs/pull/{pr}/merge"),
            "--deny-self-hosted-runners",
        ]);
    if process::run(&mut command, Duration::from_secs(60), 1024 * 1024)?.code != 0
        || Digest::of(&exe)? != *expected
    {
        return Err(io::Error::other("attestation refused"));
    }
    activate(root, stage, expected)
}

fn stage_binary(root: &Path, input: &Path) -> io::Result<tempfile::TempDir> {
    if !input.symlink_metadata()?.is_file() {
        return Err(io::Error::other("expected regular binary"));
    }
    let stage = tempfile::tempdir_in(root)?;
    let exe = stage.path().join("slop");
    let mut output = fs::File::create_new(&exe)?;
    io::copy(
        &mut fs::File::open(input)?.take(128 * 1024 * 1024 + 1),
        &mut output,
    )?;
    output.sync_all()?;
    drop(output);
    Ok(stage)
}

fn activate(root: &Path, stage: tempfile::TempDir, expected: &Digest) -> io::Result<()> {
    let exe = stage.path().join("slop");
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
    let next = Path::new("releases").join(expected.as_str());
    let dir = root.join(&next);
    install::parents(dir.parent().unwrap(), true)?;
    if dir.try_exists()? {
        install::parents(&dir, false)?;
        let existing = dir.join("slop");
        let meta = existing.symlink_metadata()?;
        if !meta.is_file()
            || meta.uid() != rustix::process::getuid().as_raw()
            || meta.mode() & 0o777 != 0o755
            || Digest::of(&existing)? != *expected
        {
            return Err(io::Error::other("installed release differs"));
        }
    } else {
        fs::set_permissions(stage.path(), fs::Permissions::from_mode(0o700))?;
        fs::rename(stage.path(), &dir)?;
    }
    switch(root, &next)
}

fn local(root: &Path, checkout: &Path) -> io::Result<String> {
    if !checkout.join("crates/slop/Cargo.toml").is_file() || !checkout.join("Cargo.lock").is_file()
    {
        return Err(io::Error::other("expected a local slop checkout root"));
    }
    let mut cargo = std::process::Command::new("cargo");
    cargo
        .current_dir(checkout)
        .env("CARGO_PROFILE_DEV_DEBUG", "0")
        .args([
            "build",
            "--locked",
            "-p",
            "slop",
            "--bin",
            "slop",
            "--message-format=json",
        ]);
    let result = process::run(&mut cargo, Duration::from_secs(120), 4 * 1024 * 1024)?;
    if result.code != 0 {
        return Err(io::Error::other(
            "local build failed or timed out, run cargo build --locked -p slop for diagnostics",
        ));
    }
    let artifact = result
        .stdout
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<serde_json::Value>(line).ok())
        .find(|m| {
            m["reason"] == "compiler-artifact"
                && m["target"]["name"] == "slop"
                && m["target"]["kind"] == serde_json::json!(["bin"])
        })
        .ok_or_else(|| io::Error::other("missing slop build result"))?;
    let input = Path::new(
        artifact["executable"]
            .as_str()
            .ok_or_else(|| io::Error::other("missing local executable"))?,
    );
    let stage = stage_binary(root, input)?;
    let exe = stage.path().join("slop");
    let digest = Digest::of(&exe)?;
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
    let smoke = process::run(
        std::process::Command::new(&exe).arg("--version"),
        Duration::from_secs(5),
        4096,
    )?;
    if smoke.code != 0 || !smoke.stdout.starts_with(b"slop ") || Digest::of(&exe)? != digest {
        return Err(io::Error::other("local build failed version check"));
    }
    activate(root, stage, &digest)?;
    Ok(format!("selected local build {}", digest.as_str()))
}

pub(crate) fn run(args: &clap::ArgMatches) -> io::Result<String> {
    let digest = args.get_one::<String>("to");
    let checkout = args.get_one::<String>("local");
    if args.contains_id("operands")
        || args.get_many::<String>("to").is_some_and(|v| v.len() > 1)
        || args
            .get_many::<String>("local")
            .is_some_and(|v| v.len() > 1)
        || (digest.is_some() && checkout.is_some())
        || (args.get_flag("rollback") && (digest.is_some() || checkout.is_some()))
    {
        return Err(io::Error::other(
            "select one of --local PATH, --to DIGEST or --rollback",
        ));
    }
    let home = config::home()?;
    let paths = Paths::new(&home)?;
    let root = paths.data();
    install::parents(&root, true)?;
    let _guard = Lock::acquire(&root.join("update.lock"))?;
    if let Some(checkout) = checkout {
        let active = release(&root, "current")?
            .ok_or_else(|| io::Error::other("install a release before a local update"))?;
        let link = home.join(".local/bin/slop");
        install::parents(link.parent().unwrap(), false)?;
        if !fs::read_link(&link).is_ok_and(|p| {
            p == root.join("current/slop") || p == Path::new("../share/slop/current/slop")
        }) || link.canonicalize()? != root.join(active).join("slop")
        {
            return Err(io::Error::other(
                "expected ~/.local/bin/slop linked to the active release",
            ));
        }
        return local(&root, Path::new(checkout));
    }
    if args.get_flag("rollback") {
        let previous =
            release(&root, "previous")?.ok_or_else(|| io::Error::other("no previous release"))?;
        switch(&root, &previous)?;
        return Ok("restored previous release".into());
    }
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err(io::Error::other(
            "no CI artifact for this host, use a locally verified release",
        ));
    }
    let cfg = config::load(&config::home()?)?;
    let missing = || {
        io::Error::other(
            "configure update.digest, update.revision, update.pr and update.run from the reviewed build",
        )
    };
    let digest = digest
        .map(String::as_str)
        .or_else(|| cfg.get("update.digest")?.as_str())
        .ok_or_else(missing)?;
    let expected = Digest::try_from(digest.to_owned()).map_err(io::Error::other)?;
    let revision = cfg
        .get("update.revision")
        .and_then(|v| v.as_str())
        .ok_or_else(missing)?;
    let number = |key| {
        cfg.get(key)
            .and_then(|v| v.as_integer())
            .and_then(|v| u64::try_from(v).ok())
            .filter(|v| *v > 0)
            .ok_or_else(missing)
    };
    let pr = number("update.pr")?;
    let run = number("update.run")?;
    let stage = tempfile::tempdir_in(&root)?;
    let mut command = std::process::Command::new("gh");
    command
        .args([
            "run",
            "download",
            &run.to_string(),
            "--repo",
            REPO,
            "--name",
            "candidate-x86_64-unknown-linux-musl",
            "--dir",
        ])
        .arg(stage.path());
    if process::run(&mut command, Duration::from_secs(120), 1024 * 1024)?.code != 0 {
        return Err(io::Error::other("candidate download failed"));
    }
    verify(
        &root,
        stage.path(),
        &expected,
        revision,
        pr,
        Path::new("gh"),
    )?;
    Ok("verified and selected candidate".into())
}

#[test]
#[cfg(target_os = "linux")]
fn refuses_mismatched_digest_and_attestation() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let artifact = dir.join("slop-x86_64-unknown-linux-musl");
    let gh = dir.join("verify");
    fs::write(
        &gh,
        r#"#!/bin/sh
set -eu
[ "$1 $2" = "attestation verify" ]
[ -s "$3" ] && [ "$4" = "--bundle" ] && [ -f "$5" ] || exit 1
shift 5
[ "$*" = "--repo Ellebam/slop-meister --signer-workflow Ellebam/slop-meister/.github/workflows/slop.yml --cert-oidc-issuer https://token.actions.githubusercontent.com --source-digest aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa --source-ref refs/pull/42/merge --deny-self-hosted-runners" ]
"#,
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(dir.join("bundle.json"), "{}").unwrap();
    let stage = |body: &str| {
        fs::write(&artifact, body).unwrap();
        let digest = Digest::of(&artifact).unwrap();
        fs::write(
            dir.join("SHA256SUMS"),
            format!("{}  slop-x86_64-unknown-linux-musl\n", digest.as_str()),
        )
        .unwrap();
        digest
    };
    let apply = |id: &Digest| verify(&dir, &dir, id, &"a".repeat(40), 42, &gh);
    let first = stage("first");
    apply(&first).unwrap();
    let second = stage("second");
    assert_eq!(apply(&first).unwrap_err().to_string(), "digest mismatch");
    fs::write(&gh, "#!/bin/sh\nexit 1\n").unwrap();
    assert_eq!(
        apply(&second).unwrap_err().to_string(),
        "attestation refused"
    );
    assert_eq!(fs::read(dir.join("current/slop")).unwrap(), b"first");
    assert!(!dir.join("previous").is_symlink());
}
