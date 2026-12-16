use super::*;
use sha2::{Digest as _, Sha256};
use slop_core::api::{paths::Paths, release::Digest, state};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::{env, fs};

const BAD: &str = "invalid or unconfirmed session";
const FOREIGN: &str = "CI target outside this session";
const CHANGED: &str = "pinned workspace changed";

fn sha256(bytes: impl AsRef<[u8]>) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub(crate) fn owner(home: &Path) -> Result<PathBuf> {
    let raw = PathBuf::from(env::var_os("SLOPMEISTER_SESSION_WORKSPACE").ok_or(BAD)?);
    let path = raw.canonicalize().map_err(|_| BAD)?;
    let name = format!("{}.json", sha256(path.as_os_str().as_encoded_bytes()));
    let root = home.join(".local/state");
    let mut record = root.join("slop/launch").join(&name);
    let legacy =
        matches!(record.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound);
    if legacy {
        record = root.join("slopmeister/launch").join(name)
    }
    let id: Value = state::load(&record).map_err(|_| BAD)?;
    let tool = text(&id["tool"])?;
    let session = text(&id["session_id"])?;
    if !raw.is_absolute()
        || id["state"] != "confirmed"
        || id["version"] != 1
        || id["workspace"] != path.to_str().ok_or(BAD)?
        || path.file_name().and_then(|n| n.to_str()) != Some(text(&id["task"])?)
        || !Regex::new("^[a-z0-9][a-z0-9-]{0,63}$")
            .unwrap()
            .is_match(text(&id["task"])?)
        || !matches!(tool, "opencode" | "codex" | "claude" | "agy")
        || (tool != "opencode"
            && !Regex::new("^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$")
                .unwrap()
                .is_match(session))
        || (legacy && (!id["manager_run"].is_null() || !id["terminal"].is_null()))
        || (tool == "codex" && env::var_os("CODEX_THREAD_ID").is_some_and(|s| s != session))
    {
        return Err(BAD);
    }
    Ok(path)
}

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    execute(
        repo,
        std::process::Command::new("git").args(args),
        Duration::from_secs(30),
    )
}

fn read(repo: &Path) -> Result<(PathBuf, Value)> {
    let dir =
        PathBuf::from(git(repo, &["rev-parse", "--absolute-git-dir"])?).join("slopmeister-config");
    let m = dir.symlink_metadata().map_err(|_| BAD)?;
    if !m.is_dir() || m.uid() != rustix::process::getuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(BAD);
    }
    let launch: Value = state::load(&dir.join("state.json")).map_err(|_| BAD)?;
    if launch["worktree"] != repo.to_str().ok_or(BAD)?
        || launch["directory"] != false
        || !launch["proof_owner"].is_null()
    {
        return Err(BAD);
    }
    Ok((dir, launch))
}

fn verify(path: &Path, expected: &Value) -> Result<()> {
    if !path.symlink_metadata().is_ok_and(|m| m.is_file())
        || Digest::of(path).map_err(|_| CHANGED)?.as_str() != text(expected)?
    {
        return Err(CHANGED);
    }
    Ok(())
}

fn snapshot(root: &Path, dir: &Path, files: &serde_json::Map<String, Value>) -> Result<usize> {
    let mut count = 0;
    for entry in fs::read_dir(dir).map_err(|_| CHANGED)? {
        let file = entry.map_err(|_| CHANGED)?.path();
        let kind = file.symlink_metadata().map_err(|_| CHANGED)?;
        if kind.is_symlink() {
            return Err(CHANGED);
        }
        if kind.is_dir() {
            if file.file_name().unwrap() != "__pycache__" {
                count += snapshot(root, &file, files)?
            }
        } else if file != root.join("manifest.json") {
            let name = file.strip_prefix(root).unwrap().to_str().ok_or(CHANGED)?;
            let expected = files.get(name).ok_or(CHANGED)?;
            if !kind.is_file()
                || kind.len() > 32 * 1024 * 1024
                || sha256(fs::read(file).map_err(|_| CHANGED)?) != *expected
            {
                return Err(CHANGED);
            }
            count += 1;
        }
    }
    Ok(count)
}

fn workspace(repo: &Path, home: &Path, dir: &Path, s: &Value) -> Result<()> {
    if let Some(release) = s.get("release") {
        let digest: Digest = serde_json::from_value(release.clone()).map_err(|_| BAD)?;
        let binary = Paths::new(home).map_err(|_| BAD)?.release(&digest);
        verify(&binary, release)?;
        verify(&dir.join("spine.lock.toml"), &s["spine_digest"])?;
        let receipt = execute(
            repo,
            std::process::Command::new(binary)
                .args(["--json", "workspace", "check", "--verify-only"])
                .arg(repo),
            Duration::from_secs(30),
        )?;
        let v = parse(&receipt)?;
        let proof = &v["result"];
        if v["v"] != 1
            || v["ok"] != true
            || v["exit_code"] != 0
            || proof["worktree"] != s["worktree"]
            || proof["verified"] != true
            || text(&proof["task"])? != text(&s["task"])?
        {
            return Err(CHANGED);
        }
    } else {
        let root = dir.join("snapshot");
        if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(CHANGED);
        }
        let manifest = root.join("manifest.json");
        verify(&manifest, &s["snapshot_sha256"])?;
        let files = parse(&fs::read_to_string(manifest).map_err(|_| CHANGED)?)?;
        let files = files.as_object().ok_or(CHANGED)?;
        if files.is_empty() || snapshot(&root, &root, files)? != files.len() {
            return Err(CHANGED);
        }
        let helper = dir.join("config-install.py");
        verify(&helper, &s["helper_sha256"])?;
        execute(
            repo,
            std::process::Command::new("python3")
                .arg("-I")
                .arg(helper)
                .arg("--verify-shipping"),
            Duration::from_secs(30),
        )?;
    }
    Ok(())
}

pub(super) fn open(cwd: Option<&String>, id: u64) -> Result<(Context, PathBuf)> {
    let home = PathBuf::from(env::var_os("HOME").ok_or(BAD)?);
    let owner = owner(&home)?;
    let repo = match cwd {
        Some(c) => Path::new(c).canonicalize().map_err(|_| FOREIGN)?,
        None => owner.clone(),
    };
    if owner != repo {
        let (_, primary) = read(&owner)?;
        let members = primary["repositories"].as_array().ok_or(FOREIGN)?;
        if repo.parent() != Some(owner.join(".slopmeister-repos").as_path())
            || !members
                .iter()
                .any(|m| m["worktree"] == repo.to_string_lossy().as_ref() && m["status"] == "ready")
        {
            return Err(FOREIGN);
        }
    }
    let (dir, s) = read(&repo)?;
    if owner != repo && s["session"] != owner.to_string_lossy().as_ref() {
        return Err(FOREIGN);
    }
    let t = &s["ship_target"];
    let remote = text(&t["remote"])?;
    if git(&repo, &["remote", "get-url", "--all", "origin"])? != remote
        || git(&repo, &["remote", "get-url", "--push", "--all", "origin"])? != remote
        || git(&repo, &["branch", "--show-current"])? != text(&t["branch"])?
    {
        return Err("origin or branch differs from saved task");
    }
    let branch = text(t.get("push").unwrap_or(&t["branch"]))?.to_owned();
    let sha = git(&repo, &["rev-parse", "HEAD"])?;
    let (host, project, provider) = origin(remote)?;
    workspace(&repo, &home, &dir, &s)?;
    Ok((
        Context {
            repo,
            branch,
            sha,
            host,
            project,
            provider,
            id,
            deadline: Instant::now() + Duration::from_secs(90),
        },
        dir,
    ))
}

fn origin(remote: &str) -> Result<(String, String, Provider)> {
    const INVALID: &str = "unsupported repository remote";
    let url = if let Some(tail) = remote
        .strip_prefix("git@ssh.dev.azure.com:v3/")
        .or_else(|| {
            remote
                .split_once("@vs-ssh.visualstudio.com:v3/")
                .filter(|(user, _)| !user.is_empty() && !user.contains(['@', '/']))
                .map(|(_, tail)| tail)
        }) {
        format!("dev.azure.com/{tail}")
    } else if let Some(tail) = remote.strip_prefix("git@") {
        tail.replacen(':', "/", 1)
    } else {
        remote.strip_prefix("https://").ok_or(INVALID)?.to_string()
    };
    let (host, path) = url.split_once('/').ok_or(INVALID)?;
    let host = host.to_ascii_lowercase();
    let name = Regex::new("^[A-Za-z0-9_. -]+$").unwrap();
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .replace("%20", " ");
    let parts = path.split('/').collect::<Vec<_>>();
    if !Regex::new("^[a-z0-9][a-z0-9.-]*$").unwrap().is_match(&host)
        || parts.len() < 2
        || parts
            .iter()
            .any(|p| matches!(*p, "." | "..") || !name.is_match(p))
    {
        return Err(INVALID);
    }
    match (host.as_str(), parts.as_slice()) {
        ("github.com", [_, _]) => Ok((host, path, Provider::Github)),
        ("dev.azure.com", [org, project, "_git", repo] | [org, project, repo]) => {
            Ok((host, format!("{org}/{project}/{repo}"), Provider::Azure))
        }
        (h, [project, "_git", repo]) if h.ends_with(".visualstudio.com") => Ok((
            "dev.azure.com".into(),
            format!("{}/{project}/{repo}", h.split('.').next().unwrap()),
            Provider::Azure,
        )),
        _ => Ok((host, path, Provider::Gitlab)),
    }
}

#[test]
fn remotes_require_exact_provider_authorities() {
    for s in [
        "https://host/project@ssh.dev.azure.com:v3/example/group/repo",
        "https://example.test/x@y@vs-ssh.visualstudio.com:v3/a/b/c",
        "https://user@github.com/org/repo",
        "https://github.com/org/..",
        "git@github.com:org/repo#tag",
    ] {
        assert!(origin(s).is_err());
    }
    for s in [
        "git@ssh.dev.azure.com:v3/a/b/c",
        "example@vs-ssh.visualstudio.com:v3/a/b/c",
        "https://dev.azure.com/a/b/_git/c",
    ] {
        let (host, path, provider) = origin(s).unwrap();
        assert_eq!(host, "dev.azure.com");
        assert_eq!(path, "a/b/c");
        assert!(provider == Provider::Azure);
    }
}
