mod group;
pub(crate) use group::*;
use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["workspace", "repository", "add"],
        flags: &[("workspace", 1), ("repo", 1), ("push-branch", 1)],
    },
    Command {
        path: &["workspace", "repository", "status"],
        flags: &[("workspace", 1)],
    },
];

#[test]
fn worktree_keeps_identity_and_isolates_tracked_instructions() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().canonicalize().unwrap();
    git(&repo, &["init", "-q"]).unwrap();
    git(&repo, &["config", "user.name", "Example"]).unwrap();
    git(&repo, &["config", "user.email", "user@example.invalid"]).unwrap();
    git(&repo, &["config", "user.signingkey", "fixture"]).unwrap();
    fs::create_dir_all(repo.join("nested/.agents")).unwrap();
    for file in ["AGENTS.md", "nested/.agents/settings", "product"] {
        fs::write(repo.join(file), "upstream").unwrap();
    }
    git(&repo, &["add", "."]).unwrap();
    git(&repo, &["commit", "--no-gpg-sign", "-qm", "Base"]).unwrap();
    let ws = repo.join(".worktrees/example-worker");
    let roots = roots(&repo).unwrap();
    create(&repo, &ws, "example-worker", &roots).unwrap();
    assert!(!ws.join("nested/.agents").exists());
    assert!(!ws.join("AGENTS.md").exists());
    assert_eq!(fs::read(ws.join("product")).unwrap(), b"upstream");
    let dir = crate::workspace::location(&ws).unwrap();
    fs::create_dir(&dir).unwrap();
    isolate(&ws, &dir, &roots).unwrap();
    fs::write(ws.join("AGENTS.md"), "delivered").unwrap();
    assert_eq!(git(&ws, &["status", "--porcelain"]).unwrap(), "");
    assert_eq!(git(&ws, &["config", "user.signingkey"]).unwrap(), "fixture");
    assert_eq!(
        git(&ws, &["config", "user.email"]).unwrap(),
        "user@example.invalid"
    );
    assert_eq!(fs::read(repo.join("AGENTS.md")).unwrap(), b"upstream");
    assert!(create(&repo, &ws, "example-worker", &roots).is_err());
    assert_eq!(fs::read(ws.join("AGENTS.md")).unwrap(), b"delivered");
}

use crate::workspace::ROOTS;
use slop_spine::ship::{child, git};
use std::{collections::BTreeSet, fs, path::Path, time::Duration};

pub fn roots(repo: &Path) -> Result<Vec<String>, String> {
    if Path::new(&git(repo, &["rev-parse", "--show-toplevel"])?) != repo
        || repo.join(".worktrees").is_symlink()
    {
        return Err("unsafe worktree root".into());
    }
    let mut roots: BTreeSet<_> = ROOTS.iter().map(|s| s.to_string()).collect();
    for path in git(repo, &["ls-tree", "-rz", "--name-only", "HEAD"])?.split_terminator('\0') {
        let mut prefix = vec![];
        for part in path.split('/') {
            if prefix.is_empty()
                && [
                    ".worktrees",
                    ".slopmeister-tmp",
                    ".slopmeister-repos",
                    ".slot.env",
                ]
                .iter()
                .any(|key| part.eq_ignore_ascii_case(key))
            {
                return Err("tracked session storage".into());
            }
            if ROOTS.iter().any(|k| k.eq_ignore_ascii_case(part)) && !ROOTS.contains(&part) {
                return Err("case-folded configuration collision".into());
            }
            prefix.push(part);
            if (prefix.len() == 1 && ROOTS.contains(&part))
                || matches!(part, ".agents" | ".claude" | ".codex" | ".mcp.json")
            {
                if prefix.iter().any(|s| {
                    s.chars()
                        .any(|c| c.is_control() || matches!(c, '[' | ']' | '?' | '*' | '\\'))
                }) {
                    return Err("unsafe configuration name".into());
                }
                roots.insert(prefix.join("/"));
                break;
            }
        }
    }
    Ok(roots.into_iter().collect())
}

pub fn create(repo: &Path, ws: &Path, name: &str, roots: &[String]) -> Result<(), String> {
    if !crate::plots::name(name)
        || ws.symlink_metadata().is_ok()
        || repo.join(".worktrees").is_symlink()
        || ws != repo.join(".worktrees").join(name)
    {
        return Err("workspace exists or is unsafe".into());
    }
    checkout_worktree(repo, ws, name, roots)
}
fn checkout_worktree(repo: &Path, ws: &Path, name: &str, roots: &[String]) -> Result<(), String> {
    let oid = git(repo, &["rev-parse", "HEAD"])?;
    if self::roots(repo)? != roots {
        return Err("repository layout changed".into());
    }
    git(
        repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "--no-checkout",
            "--no-track",
            "-b",
            name,
            ws.to_str().ok_or("invalid path")?,
            &oid,
        ],
    )?;
    git(ws, &["read-tree", "HEAD"])?;
    let mut paths = vec!["--literal-pathspecs", "ls-files", "-z", "--"];
    paths.extend(roots.iter().map(String::as_str));
    let tracked = git(ws, &paths)?;
    if !tracked.is_empty() {
        let result = crate::remote::input(
            child(ws, "git")?.args(["update-index", "--skip-worktree", "-z", "--stdin"]),
            tracked.as_bytes(),
            Duration::from_secs(30),
            65536,
        )
        .map_err(|_| "unable to isolate tracked files")?;
        if result.code != 0 {
            return Err("cannot mark tracked configuration".into());
        }
    }
    git(ws, &["checkout-index", "--all"])?;
    registered(repo, ws, name)
}

pub(crate) fn sanitize(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            // Control characters drive the terminal, and these format characters reorder or hide text.
            '\u{61c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}' => c.escape_debug().to_string(),
            _ if c.is_control() => c.escape_debug().to_string(),
            _ => c.to_string(),
        })
        .collect()
}

pub fn registered(repo: &Path, ws: &Path, name: &str) -> Result<(), String> {
    let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    if git(repo, &common)? != git(ws, &common)?
        || !git(repo, &["worktree", "list", "--porcelain", "-z"])?
            .split('\0')
            .any(|v| v == format!("worktree {}", ws.display()))
    {
        return Err("foreign workspace or branch".into());
    }
    let current = git(ws, &["branch", "--show-current"])?;
    if current != name {
        let safe_ws = crate::clients::quote(&sanitize(&ws.to_string_lossy()));
        let safe_name = sanitize(name);
        return Err(if current.is_empty() {
            format!(
                "workspace HEAD is detached; expected branch {safe_name}. Return to it with: git -C {safe_ws} switch {safe_name}"
            )
        } else {
            let safe_current = sanitize(&current);
            format!(
                "workspace is on branch {safe_current}; expected branch {safe_name}. Return to it with: git -C {safe_ws} switch {safe_name}"
            )
        });
    }
    Ok(())
}

pub fn isolate(ws: &Path, dir: &Path, roots: &[String]) -> Result<String, String> {
    let mut ignore = match git(ws, &["config", "--path", "--get", "core.excludesFile"]) {
        Ok(path) => ws.join(path),
        Err(_) => std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(&std::env::var_os("HOME").unwrap_or_default()).join(".config")
            })
            .join("git/ignore"),
    };
    let mut bytes = if ignore.try_exists().map_err(|e| e.to_string())? {
        if !ignore
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() < 1024 * 1024)
        {
            return Err("invalid git ignore file".into());
        }
        fs::read(&ignore).map_err(|e| e.to_string())?
    } else {
        vec![]
    };
    bytes.push(b'\n');
    for root in roots {
        bytes.extend_from_slice(format!("/{root}\n").as_bytes());
    }
    bytes.extend_from_slice(b"/.slopmeister-tmp/\n/.slopmeister-repos/\n/*-NOTES.md\n");
    ignore = dir.join("exclude");
    fs::write(&ignore, &bytes).map_err(|e| e.to_string())?;
    let ancestor = ws
        .ancestors()
        .find(|p| ignore.starts_with(p))
        .ok_or("unrelated git directory")?;
    let mut relative = std::path::PathBuf::new();
    for _ in ws.strip_prefix(ancestor).unwrap().components() {
        relative.push("..");
    }
    relative.push(ignore.strip_prefix(ancestor).unwrap());
    if git(ws, &["config", "--bool", "extensions.worktreeConfig"]).as_deref() != Ok("true") {
        git(
            ws,
            &["config", "--local", "extensions.worktreeConfig", "true"],
        )?;
    }
    git(
        ws,
        &[
            "config",
            "--worktree",
            "core.excludesFile",
            relative.to_str().ok_or("invalid ignore path")?,
        ],
    )?;
    Ok(crate::workspace::hash(&bytes))
}
