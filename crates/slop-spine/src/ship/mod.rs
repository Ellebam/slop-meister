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
pub fn output(cmd: &mut Command) -> Result<String> {
    let out = slop_core::api::process::run(cmd, Duration::from_secs(90), 1024 * 1024)
        .map_err(|_| "cannot run command")?;
    if out.code != 0 {
        return Err(format!(
            "{} failed ({})",
            cmd.get_program().to_string_lossy(),
            out.code
        ));
    }
    Ok(String::from_utf8(out.stdout)
        .map_err(|_| "invalid command output")?
        .trim_end_matches('\n')
        .to_string())
}
pub fn git(repo: &Path, args: &[&str]) -> Result<String> {
    output(child(repo, "git")?.args(args))
}
use crate::{candidate::oid, home, lock::Session};
use serde_json::Value;
use slop_core::api::release::Digest;

pub fn workspace(s: &Session) -> Result<()> {
    let pin = &s.launch.release;
    let path = home()?.release(pin);
    if !path.symlink_metadata().is_ok_and(|m| m.is_file())
        || !Digest::of(&path).is_ok_and(|d| &d == pin)
    {
        return Err("pinned workspace binary digest mismatch".into());
    }
    let mut cmd = Command::new(path);
    if s.guided_claude {
        crate::review::git_env(&mut cmd);
    }
    let out = output(
        cmd.current_dir(s.repo())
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
pub fn remote(s: &Session, name: &str) -> Result<Option<String>> {
    for line in s.git(&["ls-remote", "origin", name])?.lines() {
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
pub fn target(s: &Session, sha: &str) -> Result<(String, String)> {
    let saved = &s.launch.ship_target;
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
        || s.git(&["remote", "get-url", "--all", "origin"])? != saved.remote
        || s.git(&["remote", "get-url", "--push", "--all", "origin"])? != saved.remote
    {
        return Err("origin differs from saved single remote".into());
    }
    if saved.branch.is_empty() || s.git(&["branch", "--show-current"])? != saved.branch {
        return Err("current branch changed or detached".into());
    }
    let push = saved.push.as_ref().unwrap_or(&saved.branch);
    s.git(&["check-ref-format", &format!("refs/heads/{push}")])?;
    let refs = s.git(&["ls-remote", "--symref", "origin", "HEAD"])?;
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
            "origin",
            &format!("refs/heads/{base}"),
        ])?;
    }
    let ancestor = s.git(&["merge-base", sha, &tip])?;
    if !oid(&ancestor) || !oid(&s.launch.baseline) {
        return Err("invalid launch baseline".into());
    }
    if !s.launch.roots.is_empty() {
        let changed = |base: &str| -> Result<bool> {
            let mut args = vec![
                "--literal-pathspecs",
                "diff",
                "--name-only",
                "--no-renames",
                base,
                sha,
                "--",
            ];
            args.extend(s.launch.roots.iter().map(String::as_str));
            Ok(!s.git(&args)?.is_empty())
        };
        if changed(&ancestor)?
            && (s
                .git(&["merge-base", "--is-ancestor", &s.launch.baseline, &ancestor])
                .is_ok()
                || changed(&s.launch.baseline)?)
        {
            return Err("delivered configuration changed".into());
        }
    }
    Ok((push.clone(), base.to_string()))
}
pub fn push(s: &Session, id: &str, name: &str) -> Result<()> {
    workspace(s)?;
    s.git(&[
        "push",
        "--no-follow-tags",
        "--no-recurse-submodules",
        "origin",
        &format!("{id}:{name}"),
    ])?;
    if remote(s, name)?.as_deref() != Some(id) {
        return Err("push unconfirmed".into());
    }
    Ok(())
}
