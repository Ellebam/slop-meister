use crate::{Result, install};
use serde_json::{Value, json};
use std::{
    env,
    io::{Read, Seek},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn clean_checkout(commit: Option<&str>) -> Result<()> {
    let git = |args: &[&str]| -> Result<String> {
        let out = Command::new("git").args(args).output()?;
        if !out.status.success() {
            return Err("cannot verify live checkout".into());
        }
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    };
    if !git(&["status", "--porcelain"])?.is_empty() {
        return Err("live starts require a clean checkout".into());
    }
    let head = git(&["rev-parse", "HEAD"])?;
    if !install::valid_hex(&head, 40) || commit.is_some_and(|sha| sha != head) {
        return Err("wrong live proof commit".into());
    }
    Ok(())
}

fn complete(bytes: &[u8], mac: &str, linux: &str, run: &str) -> bool {
    let host = |sha: &str| json!({"release":sha,"run":run,"tools":["claude","codex","agy"],"modes":{"claude":"bypassPermissions","codex":"never/danger-full-access","agy":"always-proceed"}});
    serde_json::from_slice::<Value>(bytes).is_ok_and(|v| {
        v == json!({"v":1,"ok":true,"exit_code":0,"result":{"mac":host(mac),"linux":host(linux)}})
    })
}

/// The one fixed line in which the program names the host, the tool and the refused rule.
/// Only reasons of the list of the program are shown, so no text of an answer gets out.
fn reason(bytes: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let line = v["error"].as_str()?;
    let start = line.strip_prefix("Linux: ").unwrap_or(line);
    let known = match start.split_once(" live start failed during ") {
        Some((tool, stage)) => ["claude", "codex", "agy"].contains(&tool).then_some(stage),
        None => Some(line),
    }?;
    include_str!("../../crates/slop-session/src/launch/live-reasons.txt")
        .lines()
        .any(|fixed| fixed == known)
        .then(|| line.into())
}

pub(super) fn run(args: &[String]) -> Result<()> {
    if env::var_os("CI").is_some() || env::var_os("GITHUB_ACTIONS").is_some() {
        return Err("live starts run only on a local Mac".into());
    }
    if args == ["--check-ref"] {
        return clean_checkout(Some(&env::var("SLOP_PROOF_COMMIT")?));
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
    // The release caller checks the tag and signed build. Local proof needs no remote.
    clean_checkout(None)?;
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
        let why = reason(&bytes).map_or_else(String::new, |line| format!(" {line}."));
        return Err(format!(
            "live starts failed.{why} Inspect both hosts and rerun all six checks."
        )
        .into());
    }
    for host in ["Mac", "Linux"] {
        println!(
            "{host} workers confirmed Claude bypassPermissions, Codex never/danger-full-access and agy always-proceed"
        );
    }
    println!("Six first replies verified.");
    Ok(())
}

#[test]
fn both_hosts_must_report_the_same_fresh_run() {
    let mut response = json!({"v":1,"ok":true,"exit_code":0,"result":{
        "mac":{"release":"a","run":"r","tools":["claude","codex","agy"],"modes":{"claude":"bypassPermissions","codex":"never/danger-full-access","agy":"always-proceed"}},
        "linux":{"release":"b","run":"r","tools":["claude","codex","agy"],"modes":{"claude":"bypassPermissions","codex":"never/danger-full-access","agy":"always-proceed"}}}});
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
        for field in ["run", "release", "modes"] {
            let mut stale = response.clone();
            stale["result"][host][field] = json!("old");
            assert!(!valid(&stale));
        }
    }
    response["result"]["linux"] = Value::Null;
    assert!(!valid(&response));
}

#[test]
fn a_failure_names_its_reason_and_no_answer() {
    let read = |error: Value| {
        reason(
            json!({"v":1,"ok":false,"error":error})
                .to_string()
                .as_bytes(),
        )
    };
    for line in [
        "codex live start failed during first reply: missing storage alternatives",
        "Linux: agy live start failed during permission check",
        "missing client",
    ] {
        assert_eq!(read(json!(line)).as_deref(), Some(line));
    }
    for odd in [
        json!(""),
        json!("**Goal** Keep notes.\n**Plan** Save them."),
        json!("word ".repeat(40)),
        json!("my private words"),
        json!("Linux: my private words"),
        json!("codex live start failed during first reply: my private words"),
        json!("my private words live start failed during launch"),
        Value::Null,
    ] {
        assert_eq!(read(odd), None);
    }
    assert_eq!(reason(b"no json"), None);
}
