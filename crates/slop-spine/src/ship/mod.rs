use crate::Result;
use std::{path::Path, process::Command, time::Duration};

pub fn child(repo: &Path, tool: &str) -> Result<Command> {
    let mut cmd = Command::new(tool);
    cmd.current_dir(repo);
    for (name, _) in std::env::vars_os() {
        let key = name.to_string_lossy();
        if matches!(
            key.as_ref(),
            "GIT_CONFIG_COUNT" | "GIT_CONFIG_PARAMETERS" | "GIT_ASKPASS" | "SSH_ASKPASS"
        ) || key.starts_with("GIT_CONFIG_KEY_")
            || key.starts_with("GIT_CONFIG_VALUE_")
        {
            cmd.env_remove(name);
        } else if key.starts_with("GIT_")
            && !matches!(
                key.as_ref(),
                "GIT_CONFIG_GLOBAL"
                    | "GIT_CONFIG_NOSYSTEM"
                    | "GIT_EDITOR"
                    | "GIT_PAGER"
                    | "GIT_TERMINAL_PROMPT"
            )
        {
            return Err("Git context override refused".into());
        }
    }
    Ok(cmd)
}
const OUTPUT_LIMIT: usize = 1024 * 1024;
// Applied per stream (stdout/stderr) to ship::git so large tracked trees pass while memory stays bounded.
const GIT_OUTPUT_LIMIT: usize = 32 * 1024 * 1024;

fn subcommand(cmd: &Command) -> Option<String> {
    let arg = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy())
        .find(|arg| !matches!(arg.as_ref(), "--literal-pathspecs" | "--json"))?;
    (!arg.is_empty()
        && arg.len() <= 32
        && arg.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && arg
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
    .then(|| arg.into_owned())
}

fn describe(cmd: &Command) -> String {
    let program = crate::gate::sanitize(&cmd.get_program().to_string_lossy());
    let label = match subcommand(cmd) {
        Some(sub) => format!("{program} {sub}"),
        None => program,
    };
    match cmd.get_current_dir() {
        Some(dir) => format!(
            "{label} in {}",
            crate::gate::sanitize(&dir.to_string_lossy())
        ),
        None => label,
    }
}

fn output_with_limit(cmd: &mut Command, limit: usize) -> Result<String> {
    let out = slop_core::api::process::run(cmd, Duration::from_secs(90), limit).map_err(|e| {
        let reason = if e.kind() == std::io::ErrorKind::FileTooLarge {
            format!("output exceeded {limit} bytes")
        } else {
            crate::gate::sanitize(&e.to_string())
        };
        format!("cannot run {}: {reason}", describe(cmd))
    })?;
    if out.code != 0 {
        let program = crate::gate::sanitize(&cmd.get_program().to_string_lossy());
        let suffix = if out.code == 124 {
            ", may have timed out"
        } else {
            ""
        };
        return Err(format!(
            "{program} failed ({}{suffix}): {}",
            out.code,
            describe(cmd)
        ));
    }
    Ok(String::from_utf8(out.stdout)
        .map_err(|_| format!("invalid command output from {}", describe(cmd)))?
        .trim_end_matches('\n')
        .to_string())
}

pub fn output(cmd: &mut Command) -> Result<String> {
    output_with_limit(cmd, OUTPUT_LIMIT)
}
pub fn git(repo: &Path, args: &[&str]) -> Result<String> {
    output_with_limit(child(repo, "git")?.args(args), GIT_OUTPUT_LIMIT)
}
/// Runs Git with only the user's trusted folders, because any other setting can redirect a clone.
pub fn plain_git(repo: &Path, args: &[&str]) -> Result<String> {
    use std::io::Write;
    let mut ask = child(repo, "git")?;
    ask.args("config -z --show-scope --get-all safe.directory".split(' '));
    let found = slop_core::api::process::run(&mut ask, Duration::from_secs(90), OUTPUT_LIMIT)
        .map_err(|e| crate::gate::sanitize(&e.to_string()))?;
    // Git ends with 1 when there is no such entry.
    if found.code > 1 {
        return Err(format!("git failed ({}): {}", found.code, describe(&ask)));
    }
    let mut trusted = b"[safe]\n".to_vec();
    let mut fields = found.stdout.split(|b| *b == 0);
    while let (Some(scope), Some(dir)) = (fields.next(), fields.next()) {
        // Git itself ignores such an entry in a repository. An empty one resets the list.
        if matches!(scope, b"system" | b"global") {
            trusted.extend(b"directory = \"");
            trusted.extend(dir.iter().flat_map(|b| match b {
                b'\n' => vec![b'\\', b'n'],
                b'"' | b'\\' => vec![b'\\', *b],
                _ => vec![*b],
            }));
            trusted.extend(b"\"\n");
        }
    }
    let mut file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    file.write_all(&trusted).map_err(|e| e.to_string())?;
    let mut cmd = child(repo, "git")?;
    cmd.args(args)
        .env("GIT_CONFIG_GLOBAL", file.path())
        .env("GIT_CONFIG_NOSYSTEM", "1");
    output(&mut cmd)
}
use crate::{candidate::oid, home, lock::Session};
use serde_json::Value;
use slop_core::api::release::Digest;
use std::hash::{BuildHasher, Hasher, RandomState};

pub fn workspace(s: &Session) -> Result<()> {
    let pin = &s.launch.release;
    let path = home()?.release(pin);
    if !path.symlink_metadata().is_ok_and(|m| m.is_file())
        || !Digest::of(&path).is_ok_and(|d| &d == pin)
    {
        return Err("pinned workspace binary digest mismatch".into());
    }
    let out = output(
        Command::new(path)
            .current_dir(s.repo())
            .args(["--json", "workspace", "check", "--verify-only"])
            .arg(s.repo()),
    )
    .map_err(|_| "pinned workspace check failed")?;
    let v: Value = serde_json::from_str(&out).map_err(|_| "invalid workspace receipt")?;
    let proof = &v["result"];
    if v["v"] != 1
        || v["ok"] != true
        || v["exit_code"] != 0
        || proof["worktree"] != s.repo().to_string_lossy().as_ref()
        || proof["task"] != s.launch.task
        || proof["verified"] != true
    {
        return Err("failed or foreign workspace receipt".into());
    }
    Ok(())
}
/// Where to read what a push changes. The name keeps the settings of `origin` and reads its fetch
/// address, so a clone that pushes elsewhere reads the saved address.
pub fn source(s: &Session) -> Result<&str> {
    let target = s.launch.ship_target.as_ref();
    let saved = &target.ok_or("shipping not allowed")?.remote;
    if s.git(&["remote", "get-url", "--all", "origin"])? == *saved {
        return Ok("origin");
    }
    // Url rewrites or a remote with this name can redirect reads only. The checks must see the
    // repository that gets the push.
    if s.git(&["ls-remote", "--get-url", "--", saved])? != *saved
        || s.git(&["remote"])?.lines().any(|name| name == saved)
    {
        return Err("Git settings redirect reads of the saved remote".into());
    }
    Ok(saved)
}
pub fn remote(s: &Session, name: &str) -> Result<Option<String>> {
    for line in s.git(&["ls-remote", "--", source(s)?, name])?.lines() {
        if let Some((id, r)) = line.split_once('\t')
            && r == name
        {
            if !oid(id) {
                return Err("invalid remote object".into());
            }
            return Ok(Some(id.into()));
        }
    }
    Ok(None)
}
/// Refuses a pushed commit that brings launcher text or an old rule text under a delivered path.
fn rules(s: &Session, sha: &str, tip: &str, ancestor: &str, baseline: &str) -> Result<()> {
    let literal = |args: &[&str], paths: &[&str]| {
        s.git(&[&["--literal-pathspecs"], args, &["--"], paths].concat())
    };
    let roots: Vec<_> = s.launch.roots.iter().map(String::as_str).collect();
    let newer = s.git(&["merge-base", "--is-ancestor", baseline, ancestor]);
    let start = if newer.is_ok() { ancestor } else { baseline };
    let blob = |rev: &str, path: &str| {
        s.git(&["rev-parse", "--verify", "-q", &format!("{rev}:{path}")])
            .ok()
    };
    let text = |id: &String| s.git(&["cat-file", "blob", id]);
    let bad = |rev: &str, path: &str, history: &str| -> Result<bool> {
        let known: Vec<_> = [start, ancestor, baseline]
            .iter()
            .filter_map(|r| blob(r, path))
            .collect();
        let Some(new) = blob(rev, path) else {
            return Ok(blob(ancestor, path).is_some());
        };
        if blob(history, path).as_ref() == Some(&new) {
            return Ok(false);
        }
        let find = format!("--find-object={new}");
        let past = ["log", "-1", "--full-history", "--format=%H", &find, history];
        if known.is_empty() || !literal(&past, &[path])?.is_empty() {
            return Ok(true);
        }
        let copy = match std::fs::read(s.repo().join(path)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            copy => String::from_utf8_lossy(&copy.map_err(|e| e.to_string())?).into_owned(),
        };
        let new = text(&new)?;
        let known = known.iter().map(text).collect::<Result<Vec<_>>>()?;
        // An edited copy is launcher text too. Fences, rules and short headings stand in any file.
        let words = |line: &str| {
            let words = line.split(|c: char| !c.is_alphanumeric());
            words.filter(|w| !w.is_empty()).count()
        };
        Ok(new == copy.trim_end_matches('\n')
            || new.lines().any(|line| {
                words(line) > 2
                    && copy.lines().any(|l| l == line)
                    && !known.iter().any(|k| k.lines().any(|l| l == line))
            }))
    };
    let (tip, base) = (format!("^{tip}"), format!("^{baseline}"));
    let list = ["rev-list", "--reverse", "--full-history", sha, &tip, &base];
    let commits = literal(&list, &roots)?;
    let tree = "diff-tree -c -r -z --root --no-commit-id --no-renames --name-only";
    let tree: Vec<_> = tree.split(' ').collect();
    let each = commits.lines().map(|id| (id, vec![id], baseline));
    // A merge can take back a newer rule file without a change of its own.
    for (id, revs, history) in each.chain([(sha, vec![start, sha], start)]) {
        for path in literal(&[&tree[..], &revs].concat(), &roots)?.split_terminator('\0') {
            if bad(id, path, history)? {
                let path = crate::gate::sanitize(path);
                return Err(format!(
                    "delivered configuration changed in {id} ({path}), if upstream changed it sync the default branch of your fork"
                ));
            }
        }
    }
    Ok(())
}
pub fn target(s: &Session, sha: &str) -> Result<(String, String)> {
    let Some(saved) = &s.launch.ship_target else {
        return Err("shipping not allowed".into());
    };
    if s.launch.shipping != "allow" || !matches!(s.launch.commit.as_str(), "allow" | "deny") {
        return Err("shipping not allowed".into());
    }
    if s.git(&["rev-parse", "HEAD"])? != sha
        || !s
            .git(&["status", "--porcelain", "--untracked-files=no"])?
            .is_empty()
    {
        return Err("uncommitted or changed HEAD".into());
    }
    if saved.remote.is_empty()
        || saved.remote.contains('\n')
        || s.git(&["remote", "get-url", "--push", "--all", "origin"])? != saved.remote
    {
        return Err("origin differs from saved single remote".into());
    }
    if saved.branch.is_empty() || s.git(&["branch", "--show-current"])? != saved.branch {
        return Err("current branch changed or detached".into());
    }
    let push = saved.push.as_ref().unwrap_or(&saved.branch);
    s.git(&["check-ref-format", &format!("refs/heads/{push}")])?;
    let refs = s.git(&["ls-remote", "--symref", "--", source(s)?, "HEAD"])?;
    let base = refs
        .lines()
        .find_map(|line| {
            line.strip_prefix("ref: refs/heads/")?
                .strip_suffix("\tHEAD")
        })
        .ok_or("unknown remote default branch")?;
    if push == base || push == "main" || saved.branch == "main" || saved.branch == base {
        return Err("refusing main or default branch".into());
    }
    let tip = remote(s, &format!("refs/heads/{base}"))?.ok_or("missing default branch")?;
    if s.git(&["cat-file", "-e", &format!("{tip}^{{commit}}")])
        .is_err()
    {
        s.git(&[
            "fetch",
            "-q",
            "--no-tags",
            "--",
            source(s)?,
            &format!("refs/heads/{base}"),
        ])?;
    }
    let ancestor = s.git(&["merge-base", sha, &tip])?;
    let Some(baseline) = s.launch.baseline.as_deref() else {
        return Err("invalid launch baseline".into());
    };
    if !oid(&ancestor) || !oid(baseline) {
        return Err("invalid launch baseline".into());
    }
    if !s.launch.roots.is_empty() {
        rules(s, sha, &tip, &ancestor, baseline)?;
    }
    Ok((push.clone(), base.to_string()))
}
pub fn push(s: &Session, id: &str, name: &str) -> Result<()> {
    workspace(s)?;
    let target = s.launch.ship_target.as_ref();
    let saved = &target.ok_or("shipping not allowed")?.remote;
    // Settings can redirect a plain address, so this push uses a remote name that none can match.
    let once = format!("slop-{:x}", RandomState::new().build_hasher().finish());
    output(
        child(s.repo(), "git")?
            .args(["push", "--no-follow-tags", "--no-recurse-submodules"])
            .args([&once, &format!("{id}:{name}")])
            .env("GIT_CONFIG_COUNT", "2")
            .env("GIT_CONFIG_KEY_0", format!("remote.{once}.url"))
            .env("GIT_CONFIG_VALUE_0", format!("{once}:"))
            .env("GIT_CONFIG_KEY_1", format!("url.{saved}.pushInsteadOf"))
            .env("GIT_CONFIG_VALUE_1", format!("{once}:")),
    )?;
    if remote(s, name)?.as_deref() != Some(id) {
        return Err("push unconfirmed".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_errors_name_command_path_and_cause() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();

        let mut large = Command::new("sh");
        large
            .current_dir(&root)
            .args(["-c", "printf '0123456789abcdef'"]);
        let err = output_with_limit(&mut large, 8).unwrap_err();
        assert_eq!(
            err,
            format!(
                "cannot run sh in {}: output exceeded 8 bytes",
                root.display()
            )
        );

        let mut missing = Command::new("/nonexistent-slop-tool");
        missing
            .current_dir(&root)
            .args(["--literal-pathspecs", "ls-tree", "-rz", "HEAD"]);
        let err = output_with_limit(&mut missing, OUTPUT_LIMIT).unwrap_err();
        assert!(
            err.starts_with(&format!(
                "cannot run /nonexistent-slop-tool ls-tree in {}:",
                root.display()
            )),
            "{err}"
        );
        assert_ne!(err, "cannot run command");

        let mut flag_first = Command::new("/nonexistent-slop-tool");
        flag_first.args(["-nP", "cwd"]);
        let err = output_with_limit(&mut flag_first, OUTPUT_LIMIT).unwrap_err();
        assert!(
            err.starts_with("cannot run /nonexistent-slop-tool: "),
            "{err}"
        );
        assert!(!err.contains("cwd"), "{err}");

        let mut failed = Command::new("sh");
        failed.current_dir(&root).args(["-c", "exit 7"]);
        let err = output_with_limit(&mut failed, OUTPUT_LIMIT).unwrap_err();
        assert_eq!(err, format!("sh failed (7): sh in {}", root.display()));

        let mut timed_out = Command::new("sh");
        timed_out.current_dir(&root).args(["-c", "exit 124"]);
        let err = output_with_limit(&mut timed_out, OUTPUT_LIMIT).unwrap_err();
        assert_eq!(
            err,
            format!(
                "sh failed (124, may have timed out): sh in {}",
                root.display()
            )
        );

        let mut non_utf8 = Command::new("sh");
        non_utf8
            .current_dir(&root)
            .args(["-c", "printf '\\377\\376'"]);
        let err = output_with_limit(&mut non_utf8, OUTPUT_LIMIT).unwrap_err();
        assert_eq!(
            err,
            format!("invalid command output from sh in {}", root.display())
        );

        let mut tainted = Command::new("/nonexistent-slop-tool");
        tainted
            .current_dir("/tmp/a\x1bb/\u{202e}c")
            .args(["rev-parse"]);
        let err = output_with_limit(&mut tainted, OUTPUT_LIMIT).unwrap_err();
        assert!(!err.contains('\x1b') && !err.contains('\u{202e}'), "{err}");
        assert!(
            err.contains(
                "cannot run /nonexistent-slop-tool rev-parse in /tmp/a\\u{1b}b/\\u{202e}c:"
            ),
            "{err}"
        );
    }
}
