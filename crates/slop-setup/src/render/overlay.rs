use super::{Tree, stored, workspace};
use crate::{config, install, quality::read};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use slop_core::{lock::Lock, paths::Paths, process, release::Digest, validate::is_git_sha};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Component, Path},
    process::Command,
    time::Duration,
};

const LIMIT: usize = 16 * 1024 * 1024;
const INVALID: &str = "unsafe overlay entry or size";
const CHANGED: &str = "overlay or backup changed, preserve local edits before proceeding";

fn git(repo: &Path, args: &[&str], cap: usize) -> io::Result<Vec<u8>> {
    let output = process::run(
        Command::new("/usr/bin/git")
            .current_dir(repo)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .args([
                "--no-replace-objects",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args),
        Duration::from_secs(10),
        cap,
    )?;
    if output.code != 0 {
        return Err(io::Error::other(
            "cannot read committed slop/ from local repository",
        ));
    }
    Ok(output.stdout)
}

fn import(repo: &Path, rev: &str, stage: &Path) -> io::Result<()> {
    if !is_git_sha(rev)
        || !repo.join(".git").try_exists()?
        || git(repo, &["cat-file", "-t", rev], 32)? != b"commit\n"
    {
        return Err(io::Error::other(
            "expected local checkout and full commit ID",
        ));
    }
    let listing = git(
        repo,
        &["ls-tree", "-rz", &format!("{rev}:slop")],
        1024 * 1024,
    )?;
    let dir = stage.join("overlay");
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let mut remaining = LIMIT;
    for (index, row) in std::str::from_utf8(&listing)
        .map_err(|_| io::Error::other(INVALID))?
        .split_terminator('\0')
        .enumerate()
    {
        let (header, name) = row
            .split_once('\t')
            .ok_or_else(|| io::Error::other(INVALID))?;
        let hash = header
            .strip_prefix("100644 blob ")
            .filter(|s| is_git_sha(s))
            .ok_or_else(|| io::Error::other(INVALID))?;
        let path = Path::new(name);
        if index >= 1024
            || name.contains(char::is_control)
            || path.components().count() > 32
            || !path.components().all(|c| matches!(c, Component::Normal(_)))
            || !matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("toml" | "md" | "json")
            )
        {
            return Err(io::Error::other(INVALID));
        }
        let bytes = git(repo, &["cat-file", "blob", hash], remaining)?;
        remaining -= bytes.len();
        install::atomic(&dir.join(path), &bytes, None)?;
    }
    if !dir.join("bots.toml").is_file() || dir.join("slop/bots.toml").exists() {
        return Err(io::Error::other("expected one slop/bots.toml"));
    }
    install::atomic(
        &stage.join("overlay.source"),
        format!("{rev}\n").as_bytes(),
        None,
    )
}

fn fingerprint(root: &Path) -> io::Result<String> {
    let mut tree = Tree::new();
    let mut remaining = LIMIT + 65;
    let mut entries = vec![root.join("overlay"), root.join("overlay.source")];
    let mut count = 0;
    while let Some(path) = entries.pop() {
        let meta = match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound && path.parent() == Some(root) => {
                continue;
            }
            other => other?,
        };
        count += 1;
        if count > 2048
            || meta.uid() != rustix::process::getuid().as_raw()
            || meta.mode() & 0o022 != 0
        {
            return Err(io::Error::other(INVALID));
        }
        let data = if meta.is_dir() && path != root.join("overlay.source") {
            for entry in path.read_dir()? {
                entries.push(entry?.path());
                if entries.len() > 2048 {
                    return Err(io::Error::other(INVALID));
                }
            }
            Vec::new()
        } else if meta.is_file() && meta.nlink() == 1 && path != root.join("overlay") {
            let bytes = read(&path, false)?;
            remaining = remaining
                .checked_sub(bytes.len())
                .ok_or_else(|| io::Error::other(INVALID))?;
            bytes
        } else {
            return Err(io::Error::other(INVALID));
        };
        tree.insert(
            path.strip_prefix(root).unwrap().to_owned(),
            (data, meta.mode()),
        );
    }
    Ok(slop_core::hex::sha256(workspace::checksum(&tree)))
}

// Exchange whole directories so readers never see a partially copied roster.
fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    let (from, to, flags) = match (a.try_exists()?, b.try_exists()?) {
        (true, true) => (a, b, RenameFlags::EXCHANGE),
        (true, false) => (a, b, RenameFlags::NOREPLACE),
        (false, true) => (b, a, RenameFlags::NOREPLACE),
        _ => return Ok(()),
    };
    Ok(renameat_with(CWD, from, CWD, to, flags)?)
}

fn switch(root: &Path, backup: &Path) -> io::Result<()> {
    let a = root.join("overlay");
    let b = backup.join("overlay");
    exchange(&a, &b)?;
    if let Err(e) = exchange(&root.join("overlay.source"), &backup.join("overlay.source")) {
        exchange(&a, &b)?;
        return Err(e);
    }
    Ok(())
}

pub(crate) fn run(args: &clap::ArgMatches) -> io::Result<String> {
    let repo = args.get_one::<String>("overlay");
    let revision = args.get_one::<String>("revision");
    let request = match (
        repo,
        revision,
        args.get_flag("rollback"),
        args.get_flag("check"),
    ) {
        (None, None, false, check) => return super::run(Path::new("."), check),
        (Some(repo), Some(rev), false, false) => Some((repo, rev)),
        (None, None, true, false) => None,
        _ => {
            return Err(io::Error::other(
                "choose --check, --overlay REPO --revision COMMIT or --rollback",
            ));
        }
    };
    let paths = Paths::new(&config::home()?)?;
    let root = paths.config();
    install::parents(&root, true)?;
    install::parents(&paths.state(), true)?;
    let _guard = Lock::acquire(&paths.state().join("install.lock"))?;
    if paths.overlay().is_symlink() {
        return Err(io::Error::other("cannot replace a linked overlay"));
    }
    let metadata = root.symlink_metadata()?;
    if metadata.uid() != rustix::process::getuid().as_raw() || metadata.mode() & 0o022 != 0 {
        return Err(io::Error::other("unsafe configuration directory"));
    }
    let current = fingerprint(&root)?;
    let pointer = root.join("overlay.previous");
    let prior = match read(&pointer, true) {
        Ok(data) => Some(data),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let previous = if let Some(data) = &prior {
        let (name, hashes): (String, [String; 2]) = serde_json::from_slice(data)?;
        if !name.starts_with("overlay-backup-") || !slop_core::validate::is_word(&name, 80) {
            return Err(io::Error::other(INVALID));
        }
        let dir = root.join(name);
        workspace::private(&dir)?;
        let mut actual = [current.clone(), fingerprint(&dir)?];
        actual.sort();
        if hashes != actual {
            return Err(io::Error::other(CHANGED));
        }
        Some(dir)
    } else {
        None
    };
    let temp = if let Some((repo, rev)) = request {
        let dir = tempfile::Builder::new()
            .prefix("overlay-backup-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(&root)?;
        import(Path::new(repo), rev, dir.path())?;
        Some(dir)
    } else {
        None
    };
    let stage = temp
        .as_ref()
        .map(|t| t.path())
        .or(previous.as_deref())
        .ok_or_else(|| io::Error::other("no previous overlay"))?;
    let next = fingerprint(stage)?;
    let mut reply = {
        let live = paths.overlay();
        let live = live.try_exists()?.then_some(live);
        stored::check(&paths, &stage.join("overlay"), live.as_deref())?
    };
    let release = Digest::of(&std::env::current_exe()?)?;
    let (dist, _) = workspace::produce_at(&paths, &release, &stage.join("overlay"), true)
        .map_err(|_| io::Error::other("invalid overlay or private render failed"))?;
    if fingerprint(&root)? != current || fingerprint(stage)? != next {
        return Err(io::Error::other(CHANGED));
    }
    if current != next {
        if let Some(temp) = temp {
            let mut hashes = [current, next];
            hashes.sort();
            let receipt =
                serde_json::to_vec(&(temp.path().file_name().unwrap().to_str().unwrap(), hashes))?;
            // Once it contains the old tree the stage must survive every error path.
            let backup = temp.keep();
            switch(&root, &backup)?;
            if let Err(e) = install::atomic(&pointer, &receipt, prior.as_deref()) {
                switch(&root, &backup)?;
                return Err(e);
            }
        } else {
            switch(&root, stage)?;
        }
    }
    reply.insert(0, format!("private overlay rendered in {}", dist.display()));
    Ok(reply.join("\n"))
}
