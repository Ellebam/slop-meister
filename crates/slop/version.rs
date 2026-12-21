use std::path::Path;
use std::process::Command;

fn valid_commit(value: &str) -> Option<&str> {
    (7..=40)
        .contains(&value.len())
        .then_some(value)
        .filter(|s| s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .map(|s| &s[..7])
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .current_dir(root)
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8(out.stdout).ok())?
}

fn format_version(pkg: &str, commit: Option<&str>, dirty: bool) -> String {
    match (commit, dirty) {
        (Some(short), true) => format!("{pkg} ({short}-dirty)"),
        (Some(short), false) => format!("{pkg} ({short})"),
        (None, _) => format!("{pkg} (unknown)"),
    }
}

fn resolve_version(pkg: &str, root: &Path, env_commit: Option<&str>) -> String {
    if let Some(raw) = env_commit {
        return format_version(pkg, valid_commit(raw.trim()), false);
    }
    if !root.join(".git").exists() {
        return format_version(pkg, None, false);
    }
    let Some(head) = git(root, &["rev-parse", "HEAD"]) else {
        return format_version(pkg, None, false);
    };
    let Some(short) = valid_commit(head.trim()) else {
        return format_version(pkg, None, false);
    };
    let dirty = git(root, &["status", "--porcelain", "--untracked-files=no"])
        .is_some_and(|s| !s.is_empty());
    format_version(pkg, Some(short), dirty)
}
