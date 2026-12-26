use super::{
    cleanup::{self, Result},
    receive,
};
use slop_core::{Command, api::process};
use std::{path::Path, time::Duration};

pub const COMMANDS: &[Command] = &[Command {
    path: &["hologram", "publish"],
    flags: &[("config", 1), ("worktree", 1), ("page", 1)],
}];

fn git(root: &Path, args: &[&str]) -> Result<String> {
    if std::env::vars_os().any(|(k, _)| {
        matches!(
            k.to_str(),
            Some(
                "GIT_DIR"
                    | "GIT_WORK_TREE"
                    | "GIT_INDEX_FILE"
                    | "GIT_COMMON_DIR"
                    | "GIT_OBJECT_DIRECTORY"
                    | "GIT_ALTERNATE_OBJECT_DIRECTORIES"
                    | "GIT_CONFIG"
            )
        )
    }) {
        return Err("redirected Git".into());
    }
    let result = process::run(
        std::process::Command::new("git")
            .env_clear()
            .env("HOME", std::env::var_os("HOME").ok_or("home")?)
            .env("PATH", std::env::var_os("PATH").ok_or("path")?)
            .current_dir(root)
            .args(args),
        Duration::from_secs(30),
        1024 * 1024,
    )?;
    if result.code != 0 {
        return Err("invalid source".into());
    }
    Ok(String::from_utf8(result.stdout)?.trim_end().into())
}

pub(crate) fn run(root: &Path, page: &Path, config: &Path) -> Result<String> {
    let root = root.canonicalize()?;
    let page = root.join(page);
    let rel = page.strip_prefix(&root)?.to_str().ok_or("path")?;
    static PAGE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^bloom-[a-z0-9-]+\.html$").unwrap());
    if rel.chars().any(char::is_control)
        || rel.split('/').any(|p| p == "..")
        || !PAGE.is_match(page.file_name().and_then(|n| n.to_str()).ok_or("name")?)
    {
        return Err("invalid source".into());
    }
    for path in [&root, page.parent().ok_or("parent")?] {
        if Path::new(&git(path, &["rev-parse", "--show-toplevel"])?) != root {
            return Err("wrong worktree".into());
        }
    }
    if !git(&root, &["ls-files", "--", &format!(":(literal){rel}")])?.is_empty() {
        return Err("tracked source".into());
    }
    git(&root, &["check-ignore", "--", rel])?;
    let status = ["status", "--porcelain", "--untracked-files=all"];
    let before = git(&root, &status)?;
    let data = receive::read(cleanup::open(&page)?)?;
    let result = cleanup::config(config).and_then(|cfg| {
        if cfg.get("host").is_some() {
            remote(&cfg, &data)
        } else {
            receive::write(&cfg, &data)
        }
    });
    if before != git(&root, &status)? {
        return Err("worktree changed".into());
    }
    match result {
        Ok(url) => Ok(url),
        Err(_) => {
            eprintln!("Holodeck unavailable. Kept the page locally.");
            Ok(page.to_string_lossy().into_owned())
        }
    }
}

pub(crate) fn settings() -> std::path::PathBuf {
    if cfg!(target_os = "macos")
        && let Some(home) = std::env::var_os("HOME")
    {
        return Path::new(&home).join(".config/slopmeister/grove.json");
    }
    "/etc/slopmeister/grove.json".into()
}

fn remote(cfg: &serde_json::Value, data: &[u8]) -> Result<String> {
    use std::{
        io::{Read, Write},
        os::unix::fs::MetadataExt,
        process::Stdio,
        time::Instant,
    };
    let alias = cfg["host"].as_str().ok_or("host")?;
    if !slop_core::api::validate::is_slug(alias, usize::MAX) {
        return Err("invalid host".into());
    }
    let home = std::env::var_os("HOME").ok_or("home")?;
    let path = Path::new(&home).join(".ssh/slopmeister-remote.conf");
    let file = cleanup::open(&path)?;
    for item in path.ancestors() {
        let m = item.symlink_metadata()?;
        if (m.uid() != 0 && m.uid() != rustix::process::getuid().as_raw())
            || (m.mode() & 0o022 != 0 && !(m.is_dir() && m.uid() == 0 && m.mode() & 0o1000 != 0))
        {
            return Err("unsafe route".into());
        }
    }
    let mut routes = String::new();
    file.take(65537).read_to_string(&mut routes)?;
    static INCLUDE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?im)^\s*include[\s=]").unwrap());
    if routes.len() > 65536
        || INCLUDE.is_match(&routes)
        || !routes.lines().any(|line| {
            let mut fields = line.split('#').next().unwrap_or("").split_whitespace();
            fields
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case("host"))
                && fields.next() == Some(alias)
                && fields.next().is_none()
        })
    {
        return Err("undeclared route".into());
    }
    let mut cmd = std::process::Command::new("ssh");
    cmd.arg("-F").arg(path);
    for option in [
        "BatchMode=yes",
        "IdentityAgent=none",
        "IdentitiesOnly=yes",
        "StrictHostKeyChecking=yes",
        "ForwardAgent=no",
        "ForwardX11=no",
        "ClearAllForwardings=yes",
        "ControlMaster=no",
        "ControlPath=none",
        "PasswordAuthentication=no",
        "KbdInteractiveAuthentication=no",
        "PreferredAuthentications=publickey",
        "RequestTTY=no",
        "ConnectTimeout=8",
        "ServerAliveInterval=5",
        "ServerAliveCountMax=2",
    ] {
        cmd.args(["-o", option]);
    }
    let mut child = cmd
        .args(["--", alias, "/bin/zsh -lc '/usr/local/bin/grove receive'"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().ok_or("stdin")?;
    let output = child.stdout.take().ok_or("stdout")?;
    let mut reply = String::new();
    std::thread::scope(|scope| -> Result<()> {
        let writer = scope.spawn(move || {
            let result = input.write_all(data);
            drop(input);
            result
        });
        let reader = scope.spawn(|| output.take(1025).read_to_string(&mut reply));
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() < Duration::from_secs(30) => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => {
                    let _ = child.kill();
                    child.wait()?;
                    return Err("intake timeout".into());
                }
            }
        };
        writer.join().map_err(|_| "write")??;
        reader.join().map_err(|_| "read")??;
        if !status.success() {
            return Err("intake failed".into());
        }
        Ok(())
    })?;
    let base = cfg["base_url"].as_str().ok_or("origin")?;
    let page = reply.trim().strip_prefix(base).ok_or("receipt")?;
    if reply.len() > 1024
        || !page
            .strip_prefix('/')
            .and_then(|s| s.strip_suffix(".html"))
            .is_some_and(|s| slop_core::api::hex::is_lower_hex(s, 32))
    {
        return Err("invalid receipt".into());
    }
    Ok(reply.trim().into())
}
