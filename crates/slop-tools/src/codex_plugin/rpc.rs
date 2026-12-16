use super::*;
use rustix::process::{Pid, Signal, kill_process_group};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::{
    fs::{OpenOptionsExt, symlink},
    process::CommandExt,
};
use std::process::{Command, Stdio};
use std::time::Duration;

pub(super) fn call(
    home: &Path,
    root: &Path,
    config: &[u8],
    plugins: Option<&Path>,
    write: Option<Value>,
    sync: bool,
) -> Result<Vec<Value>> {
    let temp = tempfile::tempdir()?;
    let base = temp.path();
    let ws = base.join("ws");
    let probe = base.join("codex");
    for name in ["ws", "tmp", "sqlite", "logs", "codex"] {
        fs::create_dir(base.join(name))?;
    }
    let mut messages = vec![
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"slopmeister-doctor","version":"1"},"capabilities":{"experimentalApi":true}}}),
        json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
    ];
    let target = if let Some(params) = write {
        messages.push(json!({"jsonrpc":"2.0","id":2,"method":"config/batchWrite","params":params}));
        root
    } else {
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(probe.join("config.toml"))?
            .write_all(config)?;
        if let Some(plugins) = plugins {
            symlink(plugins, probe.join("plugins"))?
        }
        messages.push(json!({"jsonrpc":"2.0","id":2,"method":"hooks/list","params":{"cwds":[ws]}}));
        if sync {
            messages.push(json!({"jsonrpc":"2.0","id":3,"method":"config/read","params":{"includeLayers":true}}))
        }
        &probe
    };
    let mut child = Command::new(home.join(".local/bin/codex"))
        .args([
            "app-server",
            "-c",
            "features.daemon_auto_start=false",
            "-c",
            "features.remote_plugin=false",
            "-c",
            "project_root_markers=[]",
            "-c",
            &format!("sqlite_home={}", json!(base.join("sqlite"))),
            "-c",
            &format!("log_dir={}", json!(base.join("logs"))),
        ])
        .current_dir(ws)
        .env_clear()
        .env("HOME", home)
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("TMPDIR", base.join("tmp"))
        .env("CODEX_HOME", target)
        .env("GIT_ALLOW_PROTOCOL", "none")
        .env("GIT_TERMINAL_PROMPT", "0")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let result = std::thread::scope(|scope| {
        scope.spawn(move || {
            let exchange = || -> Result<Vec<Value>> {
                let mut replies = vec![Value::Null; messages.len() - 2];
                for message in messages {
                    writeln!(input, "{message}")?;
                }
                for line in BufReader::new(output.take(LIMIT)).lines() {
                    let v: Value = serde_json::from_str(&line?)?;
                    if let Some(id @ 2..=3) = v["id"].as_u64()
                        && let Some(slot) = replies.get_mut(id as usize - 2)
                    {
                        *slot = v.get("result").ok_or("RPC refused")?.clone();
                        if replies.iter().all(Value::is_object) {
                            return Ok(replies);
                        }
                    }
                }
                Err("missing RPC response".into())
            };
            let _ = tx.send(exchange().ok());
        });
        let result = rx.recv_timeout(Duration::from_secs(30));
        let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
        let _ = child.wait();
        result
    });
    result?.ok_or("Codex RPC unavailable".into())
}
