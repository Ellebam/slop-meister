use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["update"],
    flags: &[
        ("to", 1),
        ("rollback", 0),
        ("local", 1),
        ("allow-unsigned", 0),
        ("signed", 1),
        ("revision", 1),
        ("trial", 0),
    ],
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

const REPO: &str = "Ellebam/ikarus";
// A certificate keeps the repository name of its signing time. Only the ID survives a rename.
const SIGNERS: [&str; 3] = [REPO, "Ellebam/slop-meister", "Ellebam/slopmeister"];
const REPO_ID: &str = "1413165074";
const RELEASE_KEY: &str = include_str!("release.pub");
// Empty until the owner creates the trial key. Every signed trial is refused until then.
const TRIAL_KEY: &str = include_str!("trial.pub");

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

fn platform() -> io::Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok("x86_64-unknown-linux-musl"),
        ("macos", "aarch64") => Ok("aarch64-apple-darwin"),
        _ => Err(io::Error::other("unsupported platform")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SourceRef {
    Main,
    PullRequest(u64),
}

impl SourceRef {
    fn from_config(cfg: &slop_core::config::Config) -> io::Result<Self> {
        match cfg.get("update.pr") {
            None => Ok(Self::Main),
            Some(value) => value
                .as_integer()
                .and_then(|v| u64::try_from(v).ok())
                .filter(|v| *v > 0)
                .map(Self::PullRequest)
                .ok_or_else(|| io::Error::other("invalid update.pr")),
        }
    }

    fn git_ref(self) -> String {
        match self {
            Self::Main => "refs/heads/main".into(),
            Self::PullRequest(pr) => format!("refs/pull/{pr}/merge"),
        }
    }
}

fn verify(
    root: &Path,
    artifacts: &Path,
    expected: &Digest,
    revision: &str,
    source: SourceRef,
    gh: &Path,
) -> io::Result<()> {
    if revision.len() != 40
        || !revision.bytes().all(|c| c.is_ascii_hexdigit())
        || matches!(source, SourceRef::PullRequest(0))
    {
        return Err(io::Error::other("invalid build identity"));
    }
    let platform = platform()?;
    // GitHub still stores a candidate under the first name, because older versions look for that one.
    let name = ["ikarus", "slop"]
        .map(|name| format!("{name}-{platform}"))
        .into_iter()
        .find(|name| artifacts.join(name).symlink_metadata().is_ok())
        .ok_or_else(|| io::Error::other("invalid artifact"))?;
    let input = artifacts.join(&name);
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
    let source_ref = source.git_ref();
    for repo in SIGNERS {
        let mut command = std::process::Command::new(gh);
        command
            .args(["attestation", "verify"])
            .arg(&exe)
            .arg("--bundle")
            .arg(&bundle)
            .args(["--repo", repo, "--signer-workflow"])
            .arg(format!("{repo}/.github/workflows/slop.yml"))
            .args([
                "--cert-oidc-issuer",
                "https://token.actions.githubusercontent.com",
                "--source-digest",
                revision,
                "--source-ref",
                &source_ref,
                "--deny-self-hosted-runners",
                "--format",
                "json",
                "--jq",
                ".[].verificationResult.signature.certificate.sourceRepositoryIdentifier",
            ]);
        let out = process::run(&mut command, Duration::from_secs(60), 1024 * 1024)?;
        if out.code == 0
            && out.stdout.trim_ascii() == REPO_ID.as_bytes()
            && Digest::of(&exe)? == *expected
        {
            return activate(root, stage, expected);
        }
    }
    Err(io::Error::other("attestation refused"))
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
    let _guard = Lock::releases(root, false)?;
    let exe = stage.path().join("slop");
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
    let next = Path::new("releases").join(expected.as_str());
    let dir = root.join(&next);
    install::parents(dir.parent().unwrap(), true)?;
    // A clean-up that stopped halfway can leave the empty folder. Only an empty one goes.
    let _ = fs::remove_dir(&dir);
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
        return Err(io::Error::other("expected a local ikarus checkout root"));
    }
    let program = slop_spine::gate::program("cargo").unwrap_or_else(|| {
        #[cfg(test)]
        {
            PathBuf::from(env!("CARGO"))
        }
        #[cfg(not(test))]
        {
            PathBuf::from("cargo")
        }
    });
    let mut cargo = std::process::Command::new(program);
    cargo
        .current_dir(checkout)
        .env_remove("CARGO_TARGET_DIR")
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
    select_build(root, input, None)
}

fn select_build(root: &Path, input: &Path, signed: Option<(&str, bool)>) -> io::Result<String> {
    let stage = stage_binary(root, input)?;
    let exe = stage.path().join("slop");
    let digest = Digest::of(&exe)?;
    let kind = if let Some((revision, trial)) = signed {
        if !slop_core::api::hex::is_lower_hex(revision, 40) {
            return Err(io::Error::other("expected full commit SHA"));
        }
        // Each purpose has its own key. The purpose alone is only text that every signer can choose.
        let (kind, public) = if trial {
            ("trial", TRIAL_KEY)
        } else {
            ("release", RELEASE_KEY)
        };
        if public.trim().is_empty() {
            return Err(io::Error::other("this build has no key for trials"));
        }
        let target = match (trial, platform()?) {
            (true, "x86_64-unknown-linux-musl") => "x86_64-unknown-linux-gnu",
            (_, platform) => platform,
        };
        let namespace = format!("slop-{kind}-{target}-{revision}");
        let mut signature = input.as_os_str().to_owned();
        signature.push(".sig");
        let signature = crate::quality::read(Path::new(&signature), false)?;
        if signature.len() > 4096 {
            return Err(io::Error::other("invalid signature size"));
        }
        // Keep proof inputs outside the single-file release directory.
        let proof = tempfile::tempdir_in(root)?;
        let key = proof.path().join("allowed");
        let sig = proof.path().join("signature");
        fs::write(&key, format!("slop {public}"))?;
        fs::write(&sig, signature)?;
        let status = std::process::Command::new("/usr/bin/ssh-keygen")
            .args(["-Y", "verify", "-q", "-I", "slop", "-n", &namespace, "-f"])
            .arg(key)
            .arg("-s")
            .arg(sig)
            .stdin(fs::File::open(&exe)?)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        if !status.success() || Digest::of(&exe)? != digest {
            return Err(io::Error::other("signature refused"));
        }
        kind
    } else {
        "unsigned local"
    };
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
    Ok(format!("selected {kind} build {}", digest.as_str()))
}

// A worker can supply flags or a pseudo-terminal. Require a separate desktop decision.
fn approve_unsigned(checkout: &Path) -> io::Result<PathBuf> {
    let path = checkout.canonicalize()?;
    let message = format!(
        "Build and install unsigned code from {path:?}? This runs its build scripts and replaces the active ikarus binary."
    );
    #[cfg(target_os = "macos")]
    let mut prompt = {
        let mut cmd = std::process::Command::new("/usr/bin/osascript");
        cmd.args(["-e", "on run argv", "-e", r#"display dialog (item 1 of argv) buttons {"Cancel", "Install unsigned"} default button "Cancel" cancel button "Cancel" with icon caution"#, "-e", "end run", "--"]).arg(message);
        cmd
    };
    #[cfg(not(target_os = "macos"))]
    let mut prompt = {
        let mut cmd = std::process::Command::new("/usr/bin/zenity");
        cmd.args([
            "--question",
            "--default-cancel",
            "--no-markup",
            "--ok-label=Install unsigned",
            "--text",
            &message,
        ]);
        cmd
    };
    if !process::run(&mut prompt, Duration::from_secs(60), 4096).is_ok_and(|out| out.code == 0) {
        return Err(io::Error::other("unsigned build needs desktop approval"));
    }
    Ok(path)
}

pub(crate) fn shell_arg(path: &Path) -> String {
    let text = path.to_string_lossy();
    if text
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_'))
    {
        return text.into_owned();
    }
    if !text.chars().any(char::is_control) {
        return format!("'{}'", text.replace('\'', "'\\''"));
    }
    let mut out = String::from("$'");
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            c if c.is_ascii_control() => out.push_str(&format!("\\x{:02x}", c as u8)),
            c if c.is_control() && (c as u32) <= 0xFFFF => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c if c.is_control() => out.push_str(&format!("\\U{:08x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

fn short_reason(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("skills sync failed");
    let out: String = line.chars().filter(|c| !c.is_control()).take(120).collect();
    if out.is_empty() {
        "skills sync failed".into()
    } else {
        out
    }
}

/// Whether a release knows this name for itself. A release from before the second name answers with the first one.
pub(crate) fn answers(root: &Path, link: &str, name: &str) -> io::Result<bool> {
    use std::os::unix::process::CommandExt;
    let Some(release) = release(root, link)? else {
        return Ok(false);
    };
    let mut cmd = std::process::Command::new(root.join(release).join("slop"));
    cmd.arg0(name).arg("--version");
    // The first start of a new program can take long, and no answer would drop the link.
    Ok(process::run(&mut cmd, Duration::from_secs(60), 4096)
        .is_ok_and(|out| out.code == 0 && out.stdout.starts_with(format!("{name} ").as_bytes())))
}

fn finish_update(root: &Path, home: &Path, message: String) -> io::Result<String> {
    // Before any step that can stop here, because an older release must not keep the second name.
    let mut notes = install::link_name(home).unwrap_or_else(|e| {
        vec![format!(
            "~/.local/bin/ikarus not checked: {e}, remove this link when ikarus --version answers slop"
        )]
    });
    let refresh = install::refresh_bot_releases(home).map_err(|e| {
        let notes: String = notes.iter().map(|note| format!("{note}; ")).collect();
        io::Error::other(format!(
            "{notes}release selected but bot refresh failed: {e}. Review ikarus install --diff"
        ))
    })?;
    let mut failed = refresh.refused;
    if !refresh.sync.is_empty() {
        let active =
            release(root, "current")?.ok_or_else(|| io::Error::other("missing active release"))?;
        let dir = root.join(&active);
        let exe = dir.join("slop");
        for skills in &refresh.sync {
            let mut cmd = std::process::Command::new(&exe);
            cmd.current_dir(&dir)
                .env("HOME", home)
                .args(["install", "--"])
                .arg(skills);
            match process::run(&mut cmd, Duration::from_secs(60), 1024 * 1024) {
                Ok(out) if out.code == 0 => {}
                Ok(out) => failed.push((skills.clone(), short_reason(&out.stderr))),
                Err(_) => failed.push((skills.clone(), "could not start new release".into())),
            }
        }
    }
    // This comes first, because the notes below end with a command to copy.
    match crate::gc::collect(home) {
        Ok((_, 0)) => (),
        Ok((_, count)) => notes.push(format!("removed {count} unused releases")),
        Err(e) => notes.push(format!("kept all releases: {e}")),
    }
    if !failed.is_empty() {
        let folders = failed
            .iter()
            .map(|(path, why)| {
                let folder = path
                    .parent()
                    .unwrap_or(path)
                    .to_string_lossy()
                    .escape_default()
                    .to_string();
                format!("{folder} ({why})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let args = failed
            .iter()
            .map(|(path, _)| shell_arg(path))
            .collect::<Vec<_>>()
            .join(" ");
        notes.push(format!(
            "bot skills not refreshed for {folders}; run: (cd {} && ./slop install -- {args})",
            shell_arg(&root.join("current"))
        ));
    }
    if !refresh.stale_roster.is_empty() {
        let folders = refresh
            .stale_roster
            .iter()
            .map(|path| {
                path.parent()
                    .unwrap_or(path)
                    .to_string_lossy()
                    .escape_default()
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join(", ");
        notes.push(format!(
            "bot skills skipped for {folders} (roster changed); run: ikarus install --diff"
        ));
    }
    if notes.is_empty() {
        Ok(message)
    } else {
        Ok(format!("{message}; {}", notes.join("; ")))
    }
}

pub(crate) fn run(args: &clap::ArgMatches) -> io::Result<String> {
    let digest = args.get_one::<String>("to");
    let checkout = args.get_one::<String>("local");
    let signed = args.get_one::<String>("signed");
    let revision = args.get_one::<String>("revision");
    let rollback = args.get_flag("rollback");
    if args.contains_id("operands")
        || ["to", "signed", "revision", "local"]
            .iter()
            .any(|key| args.get_many::<String>(key).is_some_and(|v| v.len() > 1))
        || [
            digest.is_some(),
            checkout.is_some(),
            signed.is_some(),
            rollback,
        ]
        .into_iter()
        .filter(|v| *v)
        .count()
            > 1
        || signed.is_some() != revision.is_some()
        || (args.get_flag("trial") && signed.is_none())
        || (args.get_flag("allow-unsigned") && checkout.is_none())
    {
        return Err(io::Error::other(
            "select one of --signed FILE --revision SHA [--trial], --local PATH --allow-unsigned, --to DIGEST or --rollback",
        ));
    }
    let checkout = if let Some(path) = checkout {
        if !args.get_flag("allow-unsigned")
            || [
                "SLOPMEISTER_SESSION_WORKSPACE",
                "SLOPMEISTER_SECRET_BROKER",
                "ORCA_TERMINAL_HANDLE",
            ]
            .iter()
            .any(|key| std::env::var_os(key).is_some())
        {
            return Err(io::Error::other(
                "unsigned builds require --allow-unsigned outside workers",
            ));
        }
        Some(approve_unsigned(Path::new(path))?)
    } else {
        None
    };
    let home = config::home()?;
    let paths = Paths::new(&home)?;
    let root = paths.data();
    install::parents(&root, true)?;
    let finish = |message| finish_update(&root, &home, message);
    if checkout.is_some() || signed.is_some() {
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
        if let Some(checkout) = checkout {
            return finish(local(&root, &checkout)?);
        }
        if let (Some(input), Some(revision)) = (signed, revision) {
            return finish(select_build(
                &root,
                Path::new(input),
                Some((revision, args.get_flag("trial"))),
            )?);
        }
    }
    if args.get_flag("rollback") {
        let guard = Lock::releases(&root, false)?;
        let previous =
            release(&root, "previous")?.ok_or_else(|| io::Error::other("no previous release"))?;
        switch(&root, &previous)?;
        drop(guard);
        return finish("restored previous release".into());
    }
    let artifact = format!("candidate-{}", platform()?);
    let cfg = config::load(&config::home()?)?;
    let missing = || {
        io::Error::other(
            "configure update.digest, update.revision and update.run (plus update.pr for pull request builds) from the reviewed build",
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
    let source = SourceRef::from_config(&cfg)?;
    let run = cfg
        .get("update.run")
        .and_then(|v| v.as_integer())
        .and_then(|v| u64::try_from(v).ok())
        .filter(|v| *v > 0)
        .ok_or_else(missing)?;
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
            &artifact,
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
        source,
        Path::new("gh"),
    )?;
    finish("verified and selected candidate".into())
}

#[test]
fn refuses_mismatched_digest_and_attestation() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let name = format!("slop-{}", platform().unwrap());
    let artifact = dir.join(&name);
    let gh = dir.join("verify");
    // Stands in for a certificate that names `signer` and carries the repository ID `id`.
    let write_cert = |signer: &str, workflow: &str, id: &str, expected_ref: &str| {
        slop_testkit::api::write_program(
            &gh,
            format!(
                r#"#!/bin/sh
set -eu
[ "$1 $2" = "attestation verify" ]
[ -s "$3" ] && [ "$4" = "--bundle" ] && [ -f "$5" ] || exit 1
shift 5
[ "$*" = "--repo {signer} --signer-workflow {signer}/.github/workflows/{workflow} --cert-oidc-issuer https://token.actions.githubusercontent.com --source-digest aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa --source-ref {expected_ref} --deny-self-hosted-runners --format json --jq .[].verificationResult.signature.certificate.sourceRepositoryIdentifier" ]
echo {id}
"#
            ),
            0o700,
        );
    };
    let write_gh = |expected_ref: &str| {
        write_cert(
            "Ellebam/slop-meister",
            "slop.yml",
            "1413165074",
            expected_ref,
        );
    };
    fs::write(dir.join("bundle.json"), "{}").unwrap();
    let stage = |body: &str| {
        fs::write(&artifact, body).unwrap();
        let digest = Digest::of(&artifact).unwrap();
        fs::write(
            dir.join("SHA256SUMS"),
            format!("{}  {name}\n", digest.as_str()),
        )
        .unwrap();
        digest
    };
    let rev = "a".repeat(40);
    write_gh("refs/pull/42/merge");
    let first = stage("first");
    verify(&dir, &dir, &first, &rev, SourceRef::PullRequest(42), &gh).unwrap();
    let second = stage("second");
    assert_eq!(
        verify(&dir, &dir, &first, &rev, SourceRef::PullRequest(42), &gh)
            .unwrap_err()
            .to_string(),
        "digest mismatch"
    );
    // Cross-ref refusal: PR verifier must not accept a main source ref.
    assert_eq!(
        verify(&dir, &dir, &second, &rev, SourceRef::Main, &gh)
            .unwrap_err()
            .to_string(),
        "attestation refused"
    );
    assert_eq!(fs::read(dir.join("current/slop")).unwrap(), b"first");
    assert!(!dir.join("previous").is_symlink());

    // Main-branch ref installs matching commit and refuses wrong commit or PR ref.
    write_gh("refs/heads/main");
    assert_eq!(
        verify(&dir, &dir, &second, &"b".repeat(40), SourceRef::Main, &gh)
            .unwrap_err()
            .to_string(),
        "attestation refused"
    );
    assert_eq!(
        verify(&dir, &dir, &second, &rev, SourceRef::PullRequest(42), &gh)
            .unwrap_err()
            .to_string(),
        "attestation refused"
    );
    assert_eq!(fs::read(dir.join("current/slop")).unwrap(), b"first");
    assert!(!dir.join("previous").is_symlink());
    verify(&dir, &dir, &second, &rev, SourceRef::Main, &gh).unwrap();
    assert_eq!(fs::read(dir.join("current/slop")).unwrap(), b"second");
    assert_eq!(fs::read(dir.join("previous/slop")).unwrap(), b"first");

    // After a rename a certificate has the new name and the same repository ID.
    let third = stage("third");
    for (signer, workflow, id) in [
        ("Ellebam/slopmeister", "slop.yml", "1"),
        ("Ellebam/slop-meister", "slop.yml", "1"),
        ("Ellebam/ikarus", "slop.yml", "1"),
        ("stranger/slopmeister", "slop.yml", "1413165074"),
        ("stranger/ikarus", "slop.yml", "1413165074"),
        ("Ellebam/other", "slop.yml", "1413165074"),
        ("Ellebam/slopmeister", "other.yml", "1413165074"),
        ("Ellebam/ikarus", "other.yml", "1413165074"),
    ] {
        write_cert(signer, workflow, id, "refs/heads/main");
        assert_eq!(
            verify(&dir, &dir, &third, &rev, SourceRef::Main, &gh)
                .unwrap_err()
                .to_string(),
            "attestation refused",
            "must refuse {signer} {workflow} {id}"
        );
        assert_eq!(fs::read(dir.join("current/slop")).unwrap(), b"second");
    }
    for (signer, body) in [
        ("Ellebam/slopmeister", "third"),
        ("Ellebam/ikarus", "fourth"),
        ("Ellebam/slop-meister", "fifth"),
    ] {
        let digest = stage(body);
        write_cert(signer, "slop.yml", "1413165074", "refs/heads/main");
        verify(&dir, &dir, &digest, &rev, SourceRef::Main, &gh)
            .unwrap_or_else(|e| panic!("must accept {signer}: {e}"));
        assert_eq!(fs::read(dir.join("current/slop")).unwrap(), body.as_bytes());
    }

    // The same file under the new name counts only with a list that has the new name too.
    let digest = stage("sixth");
    let renamed = name.replacen("slop", "ikarus", 1);
    fs::rename(&artifact, dir.join(&renamed)).unwrap();
    assert_eq!(
        verify(&dir, &dir, &digest, &rev, SourceRef::Main, &gh)
            .unwrap_err()
            .to_string(),
        "digest mismatch"
    );
    fs::write(
        dir.join("SHA256SUMS"),
        format!("{}  {renamed}\n", digest.as_str()),
    )
    .unwrap();
    verify(&dir, &dir, &digest, &rev, SourceRef::Main, &gh).unwrap();
    assert_eq!(fs::read(dir.join("current/slop")).unwrap(), b"sixth");
}

#[test]
fn trial_key_is_not_the_release_key() {
    // Only the key material counts, because the comment behind it can differ.
    let material = |key: &str| {
        key.lines()
            .filter_map(|line| line.split_whitespace().nth(1).map(str::to_owned))
            .collect::<Vec<_>>()
    };
    let release = material(RELEASE_KEY);
    assert_eq!(release.len(), 1);
    let trial = material(TRIAL_KEY);
    assert!(trial.len() <= 1 && trial != release);
    assert!(trial.is_empty() || TRIAL_KEY.starts_with("ssh-ed25519 "));
}

#[test]
fn selects_main_or_pr_ref_and_refuses_malformed_pr() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let dir = home.join(".config/slop");
    fs::create_dir_all(&dir).unwrap();
    let load_ref = |body: &str| {
        let path = dir.join("config.toml");
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let cfg = config::load(&home).unwrap();
        SourceRef::from_config(&cfg)
    };
    assert_eq!(
        load_ref("[update]\nrevision = \"a\"\nrun = 1\n").unwrap(),
        SourceRef::Main
    );
    assert_eq!(
        load_ref("[update]\nrevision = \"a\"\nrun = 1\npr = 42\n").unwrap(),
        SourceRef::PullRequest(42)
    );
    for bad in [
        "pr = 0",
        "pr = -1",
        "pr = \"42\"",
        "pr = \"\"",
        "pr = 1.5",
        "pr = true",
    ] {
        assert_eq!(
            load_ref(&format!("[update]\nrevision = \"a\"\nrun = 1\n{bad}\n"))
                .unwrap_err()
                .to_string(),
            "invalid update.pr",
            "must refuse {bad}"
        );
    }
}

#[test]
fn local_compile_error_keeps_selected_binary() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let checkout = root.join("source");
    assert!(
        local(&root, &checkout)
            .unwrap_err()
            .to_string()
            .contains("expected a local ikarus checkout")
    );
    let project = checkout.join("crates/slop");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(
        checkout.join("Cargo.toml"),
        "[workspace]\nmembers=['crates/slop']\nresolver='2'",
    )
    .unwrap();
    fs::write(
        project.join("Cargo.toml"),
        "[package]\nname='slop'\nversion='1.0.0'\nedition='2024'",
    )
    .unwrap();
    fs::write(
        checkout.join("Cargo.lock"),
        "version = 4\n[[package]]\nname = \"slop\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    let source = project.join("src/main.rs");
    fs::write(&source, r#"fn main(){println!("slop test")}"#).unwrap();
    local(&root, &checkout).unwrap();
    let before = release(&root, "current").unwrap().unwrap();
    fs::write(source, "compile_error!(\"fixture\");").unwrap();
    assert!(
        local(&root, &checkout)
            .unwrap_err()
            .to_string()
            .contains("local build failed")
    );
    assert_eq!(release(&root, "current").unwrap(), Some(before));
    assert!(!root.join("previous").is_symlink());
}

#[test]
fn shell_arg_escapes_control_characters() {
    assert_eq!(
        shell_arg(Path::new(".orca/bots/Example/skills")),
        ".orca/bots/Example/skills"
    );
    assert_eq!(
        shell_arg(Path::new(".orca/bots/Build | Manager/skills")),
        "'.orca/bots/Build | Manager/skills'"
    );
    let escaped = shell_arg(Path::new(".orca/bots/Bad\x1b[31m'\u{0085}Name/skills"));
    assert!(!escaped.chars().any(char::is_control), "{escaped:?}");
    assert_eq!(escaped, "$'.orca/bots/Bad\\x1b[31m\\'\\u0085Name/skills'");
}
