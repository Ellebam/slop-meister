use super::{BUNDLE, LIMIT, MANIFEST, SOURCE, bundle, scan};
use regex::Regex;
use slop_core::{api::validate::is_git_sha, process};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

// Read the requested checkout even when the caller exports Git identity or repository settings.
fn child(tool: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(tool);
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            cmd.env_remove(key);
        }
    }
    cmd
}

fn git(root: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    let mut cmd = child("git");
    cmd.current_dir(root);
    cmd.args([
        "--no-replace-objects",
        "--literal-pathspecs",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
    ]);
    let out = process::run(cmd.args(args), Duration::from_secs(30), LIMIT)?;
    if out.code != 0 {
        return Err(io::Error::other(format!(
            "git {} failed, check --root and fetch complete history",
            args[0]
        )));
    }
    Ok(out.stdout)
}

fn verify(root: &Path) -> io::Result<()> {
    let bad = || {
        io::Error::other(
            "unverified launcher copies, run slop workspace check --verify-only on --root",
        )
    };
    let out = process::run(
        child(std::env::current_exe()?)
            .args(["--json", "workspace", "check", "--verify-only"])
            .arg(root),
        Duration::from_secs(30),
        LIMIT,
    )?;
    let receipt: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| bad())?;
    if out.code != 0
        || receipt["v"] != 1
        || receipt["ok"] != true
        || receipt["result"]["verified"] != true
        || receipt["result"]["worktree"] != serde_json::json!(root)
    {
        return Err(bad());
    }
    Ok(())
}

pub(super) fn files(root: &Path, pattern: &Regex) -> io::Result<Vec<PathBuf>> {
    let names = text(root, &["ls-files", "-tco", "--exclude-standard", "-z"])?;
    let mut verified = false;
    let mut files = vec![];
    for entry in names.split_terminator('\0') {
        let (tag, name) = entry
            .split_once(' ')
            .ok_or_else(|| io::Error::other("invalid Git inventory"))?;
        scan(pattern, name.as_bytes(), "file name")?;
        let file = root.join(name);
        let meta = fs::symlink_metadata(&file);
        if tag == "S" {
            // A skip bit alone does not establish that the launcher owns the disk copy.
            let absent = meta
                .as_ref()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
            let config = matches!(
                name,
                "AGENTS.md" | "CLAUDE.md" | "AGENTS.override.md" | "CLAUDE.local.md" | ".mcp.json"
            ) || [".agents", ".claude", ".codex"]
                .iter()
                .any(|r| Path::new(name).starts_with(r));
            let replacement = matches!(name, "AGENTS.md" | "CLAUDE.md" | ".claude/settings.json")
                && meta.as_ref().is_ok_and(|m| m.is_file());
            if config && (absent || replacement || meta.as_ref().is_ok_and(|m| m.is_dir())) {
                if !verified {
                    verify(root)?;
                    verified = true;
                }
                git(
                    root,
                    &["diff-index", "--cached", "--quiet", "HEAD", "--", name],
                )
                .map_err(|_| {
                    io::Error::other("launcher index differs from HEAD, inspect git diff --cached")
                })?;
                scan(
                    pattern,
                    &git(root, &["cat-file", "blob", &format!(":{name}")])?,
                    "launcher index",
                )?;
                continue;
            }
        }
        let meta = meta?;
        if meta.is_symlink() {
            if name == BUNDLE {
                return Err(io::Error::other(
                    "unreviewed bundle link, restore host/dil/bloom.js.gz",
                ));
            }
            scan(
                pattern,
                fs::read_link(&file)?.as_os_str().as_encoded_bytes(),
                "tracked link",
            )?;
        } else if meta.is_dir() {
            return Err(io::Error::other("tracked file replaced by a directory"));
        } else {
            files.push(file);
        }
    }
    Ok(files)
}

fn text(root: &Path, args: &[&str]) -> io::Result<String> {
    String::from_utf8(git(root, args)?).map_err(|_| io::Error::other("invalid Git output"))
}

fn base(root: &Path) -> io::Result<String> {
    let missing = || {
        io::Error::other(
            "cannot verify origin/HEAD, fetch origin and run git remote set-head origin --auto",
        )
    };
    let reference =
        text(root, &["symbolic-ref", "refs/remotes/origin/HEAD"]).map_err(|_| missing())?;
    let reference = reference.trim_end();
    if !reference.starts_with("refs/remotes/origin/") {
        return Err(missing());
    }
    let tip = text(root, &["show-ref", "--verify", "--hash", reference]).map_err(|_| missing())?;
    let incomplete = || {
        io::Error::other(
            "need one merge base and complete history, fetch the default branch and unshallow the checkout if needed",
        )
    };
    if !is_git_sha(tip.trim())
        || text(root, &["rev-parse", "--is-shallow-repository"])?.trim() != "false"
    {
        return Err(incomplete());
    }
    let base =
        text(root, &["merge-base", "--all", tip.trim(), "HEAD"]).map_err(|_| incomplete())?;
    if !is_git_sha(base.trim()) {
        return Err(incomplete());
    }
    Ok(base.trim().into())
}

pub(super) fn history(root: &Path, pattern: &Regex) -> io::Result<()> {
    let base = base(root)?;
    changes(root, pattern, None, "index")?;
    scan(
        pattern,
        &git(root, &["branch", "--show-current"])?,
        "branch",
    )?;
    let log = text(
        root,
        &[
            "log",
            "--no-show-signature",
            "--no-patch",
            "-z",
            "--format=%H %h%n%an %ae%n%cn %ce",
            &format!("{base}..HEAD"),
            "--",
        ],
    )?;
    for entry in log.split_terminator('\0') {
        let (line, authors) = entry
            .split_once('\n')
            .ok_or_else(|| io::Error::other("missing Git identity"))?;
        let (id, short) = line
            .split_once(' ')
            .filter(|(id, short)| is_git_sha(id) && id.starts_with(short))
            .ok_or_else(|| io::Error::other("invalid Git commit ID"))?;
        let label = format!("commit:{short}");
        // Keep per-line identity rules and scan the raw message even after invalid bytes.
        scan(pattern, authors.as_bytes(), &label)?;
        scan(pattern, &git(root, &["cat-file", "commit", id])?, &label)?;
        changes(root, pattern, Some(id), &label)?;
    }
    Ok(())
}

fn changes(root: &Path, pattern: &Regex, commit: Option<&str>, label: &str) -> io::Result<()> {
    // Compare every parent and read raw blobs. Patches can hide binary and merge changes.
    let mut args = match commit {
        Some(_) => vec!["diff-tree", "-m", "--root", "--no-commit-id"],
        None => vec!["diff-index", "--cached"],
    };
    args.extend([
        "-r",
        "-z",
        "--no-renames",
        "--no-abbrev",
        commit.unwrap_or("HEAD"),
        "--",
    ]);
    let raw = text(root, &args)?;
    let bad = || io::Error::other("incomplete Git change record");
    let mut entries = raw.split_terminator('\0');
    let mut check_bundle = false;
    while let Some(header) = entries.next() {
        let path = entries.next().ok_or_else(bad)?;
        scan(pattern, path.as_bytes(), label)?;
        if matches!(path, BUNDLE | MANIFEST | SOURCE) {
            check_bundle = true;
        }
        let blob = header
            .split(' ')
            .nth(3)
            .filter(|v| is_git_sha(v))
            .ok_or_else(bad)?;
        if !header.ends_with(" D") && path != BUNDLE {
            scan(pattern, &git(root, &["cat-file", "blob", blob])?, label)?;
        }
    }
    if check_bundle {
        let mut args = match commit {
            Some(id) => vec!["ls-tree", id],
            None => vec!["ls-files", "--stage"],
        };
        args.extend(["--", BUNDLE, MANIFEST, SOURCE]);
        let tree = text(root, &args)?;
        if tree.lines().any(|entry| entry.ends_with(BUNDLE)) {
            bundle(pattern, |path| {
                if !tree
                    .lines()
                    .any(|entry| entry.starts_with("100") && entry.ends_with(path))
                {
                    return Err(bad());
                }
                let spec = format!("{}:{path}", commit.unwrap_or(""));
                git(root, &["cat-file", "blob", &spec])
            })
            .map_err(|e| io::Error::other(format!("{label}: {e}")))?;
        }
    }
    Ok(())
}
