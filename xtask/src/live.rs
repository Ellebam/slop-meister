use crate::{Result, install};
use serde_json::{Value, json};
use std::{
    env,
    io::{Read, Seek},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn trusted_checkout() -> Result<()> {
    let git = |args: &[&str]| -> Result<String> {
        let out = Command::new("git").args(args).output()?;
        if !out.status.success() {
            return Err("cannot verify release checkout".into());
        }
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    };
    if !git(&["status", "--porcelain"])?.is_empty() {
        return Err("live starts require a clean checkout".into());
    }
    let head = git(&["rev-parse", "HEAD"])?;
    // The release caller also verifies the tag, ancestry and signed run.
    let refs = git(&[
        "ls-remote",
        "https://github.com/Ellebam/slop-meister.git",
        "refs/heads/main",
        "refs/tags/v*",
    ])?;
    if !refs.lines().any(|line| {
        let Some((id, name)) = line.split_once('\t') else {
            return false;
        };
        let name = name.strip_suffix("^{}").unwrap_or(name);
        id == head
            && (name == "refs/heads/main"
                || name.strip_prefix("refs/tags/v").is_some_and(|tag| {
                    tag.split('.').count() == 3
                        && tag
                            .split('.')
                            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                }))
    }) {
        return Err("live starts require trusted main or a release tag".into());
    }
    Ok(())
}

fn complete(bytes: &[u8], mac: &str, linux: &str, run: &str) -> bool {
    let host = |sha: &str| json!({"release":sha,"run":run,"tools":["claude","codex","agy"]});
    serde_json::from_slice::<Value>(bytes).is_ok_and(|v| {
        v == json!({"v":1,"ok":true,"exit_code":0,"result":{"mac":host(mac),"linux":host(linux)}})
    })
}

pub(super) fn run(args: &[String]) -> Result<()> {
    if env::var_os("CI").is_some() || env::var_os("GITHUB_ACTIONS").is_some() {
        return Err("live starts run only on a local Mac".into());
    }
    if args == ["--check-ref"] {
        return trusted_checkout();
    }
    if !cfg!(target_os = "macos") {
        return Err("live starts require a local Mac".into());
    }
    let [mac, linux] = args else {
        return Err("expected Mac and Linux digests".into());
    };
    let alias = env::var("SLOP_LINUX_HOST")?;
    if !install::valid_hex(mac, 64)
        || !install::valid_hex(linux, 64)
        || mac == linux
        || alias.is_empty()
        || alias.starts_with('-')
        || alias.len() > 32
        || !alias
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("invalid host alias or candidate digest".into());
    }
    trusted_checkout()?;
    let bin = PathBuf::from(env::var_os("HOME").ok_or("missing HOME")?)
        .join(".local/bin/slop")
        .canonicalize()?;
    if install::digest(&bin)? != *mac {
        return Err("wrong installed Mac candidate".into());
    }
    let id = Command::new("/usr/bin/uuidgen").output()?;
    if !id.status.success() {
        return Err("missing run ID".into());
    }
    let run = String::from_utf8(id.stdout)?.trim().to_ascii_lowercase();
    let mut output = tempfile::tempfile()?;
    let mut child = Command::new(bin)
        .args([
            "--json",
            "worker",
            "live-starts",
            "--paid",
            mac,
            linux,
            &alias,
            &run,
        ])
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(1500);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline || output.metadata()?.len() > 8192 {
            child.kill()?;
            child.wait()?;
            return Err("live starts exceeded the time or output limit".into());
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    output.rewind()?;
    let mut bytes = Vec::new();
    output.take(8193).read_to_end(&mut bytes)?;
    if !status.success() || bytes.len() > 8192 || !complete(&bytes, mac, linux, &run) {
        return Err("live starts failed. Inspect both hosts and rerun all six checks.".into());
    }
    println!("Mac and Linux each confirmed Claude, Codex and agy. Six first replies verified.");
    Ok(())
}

#[test]
fn both_hosts_must_report_the_same_fresh_run() {
    let mut response = json!({"v":1,"ok":true,"exit_code":0,"result":{
        "mac":{"release":"a","run":"r","tools":["claude","codex","agy"]},
        "linux":{"release":"b","run":"r","tools":["claude","codex","agy"]}}});
    let valid = |v: &Value| complete(v.to_string().as_bytes(), "a", "b", "r");
    assert!(valid(&response));
    for host in ["mac", "linux"] {
        for i in 0..3 {
            let mut fewer = response.clone();
            fewer["result"][host]["tools"]
                .as_array_mut()
                .unwrap()
                .remove(i);
            assert!(!valid(&fewer));
        }
        for field in ["run", "release"] {
            let mut stale = response.clone();
            stale["result"][host][field] = json!("old");
            assert!(!valid(&stale));
        }
    }
    response["result"]["linux"] = Value::Null;
    assert!(!valid(&response));
}
