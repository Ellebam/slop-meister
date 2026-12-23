use super::{home, occupants, remove, verify};
use crate::{clients, launch::pin};
use serde_json::{Value, json};
use std::{
    env,
    io::{IsTerminal, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const PARENT: &str = "SLOP_RETIRE_PARENT";
const WAIT: Duration = Duration::from_secs(5);
const LIMIT: u64 = 64 * 1024;

fn report() -> Result<String, String> {
    if std::io::stdin().is_terminal() {
        return Err("pipe a harvest report to --self".into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = tx.send(
            std::io::stdin()
                .take(LIMIT + 1)
                .read_to_string(&mut text)
                .map(|_| text),
        );
    });
    let text = rx
        .recv_timeout(WAIT)
        .map_err(|_| "harvest report timed out")?
        .map_err(|_| "invalid harvest report")?;
    if text.trim().is_empty()
        || text.len() > LIMIT as usize
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err("invalid or empty harvest report".into());
    }
    Ok(text)
}

pub(crate) fn calling(ws: &Path, handle: &str) -> Result<Value, String> {
    let state = verify(ws)?;
    let name = state["task"].as_str().ok_or("missing task")?;
    let root = PathBuf::from(env::var_os("HOME").ok_or("missing home")?);
    let mut live = occupants(ws)?;
    if live.len() != 1
        || live[0]["cwd"] != json!(ws)
        || live[0]["command"] != state["tool"]
        || clients::known(ws, &root, name)?.as_deref() != Some(handle)
    {
        return Err("expected only the calling worker and its terminal".into());
    }
    let worker = live.pop().unwrap();
    let mut id = std::process::id();
    for _ in 0..64 {
        if id <= 1 {
            break;
        }
        if worker["pid"] == id {
            return Ok(worker);
        }
        let parent = slop_spine::ship::output(Command::new("ps").args([
            "-p",
            &id.to_string(),
            "-o",
            "ppid=",
        ]))?;
        id = parent
            .trim()
            .parse()
            .map_err(|_| "unknown process parent")?;
    }
    Err("occupant is not the calling worker".into())
}

fn detach(ws: &Path, stop_only: bool) -> Result<Value, String> {
    let text = report()?;
    if !stop_only {
        super::notes::check(ws, &text)?;
    }
    let dir = home()?.state().join("retirement");
    pin::ensure(&dir)?;
    let mut file = tempfile::Builder::new()
        .suffix(".log")
        .tempfile_in(&dir)
        .map_err(|_| "cannot create retirement log")?;
    writeln!(file, "{text}")
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| "cannot save harvest report")?;
    let (output, log) = file.keep().map_err(|_| "cannot retain harvest report")?;
    let mut child = Command::new(env::current_exe().map_err(|_| "missing launcher")?)
        .args(env::args_os().skip(1))
        .env(PARENT, std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(output)
        .spawn()
        .map_err(|_| "cannot detach cleanup")?;
    let mut stdout = child.stdout.take().unwrap();
    let mut ready = [0; 1];
    if stdout.read_exact(&mut ready).is_err() || ready != [1] {
        let _ = child.wait();
        return Err(format!("cleanup refused, see {}", log.display()));
    }
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&[1])
        .map_err(|_| "cannot confirm cleanup")?;
    Ok(json!({"pending":true,"report":text,"log":log,"branches_kept":true}))
}

pub(super) fn disconnect(ws: &Path, handle: &str, caller: &Value) -> Result<(), String> {
    let parent = env::var(PARENT)
        .ok()
        .and_then(|v| v.parse::<i32>().ok())
        .ok_or("missing cleanup parent")?;
    let attached =
        || rustix::process::getppid().is_some_and(|id| id.as_raw_nonzero().get() == parent);
    if !attached() || caller != &calling(ws, handle)? {
        return Err("worker changed before detach".into());
    }
    rustix::process::setsid().map_err(|_| "cannot detach cleanup")?;
    std::io::stdout()
        .write_all(&[1])
        .and_then(|_| std::io::stdout().flush())
        .map_err(|_| "cannot announce cleanup")?;
    let mut line = [0; 1];
    if std::io::stdin().read_exact(&mut line).is_err() || line != [1] {
        return Err("cleanup handoff failed".into());
    }
    let until = Instant::now() + WAIT;
    while attached() {
        if Instant::now() >= until {
            return Err("cleanup still attached".into());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if occupants(ws)?.as_slice() != std::slice::from_ref(caller) {
        return Err("worker changed after detach".into());
    }
    Ok(())
}

pub(crate) fn retire(ws: &Path, force: bool, stop_only: bool) -> Result<Value, String> {
    let detached = env::var_os(PARENT).is_some();
    let result = (|| {
        if stop_only && force {
            return Err("--stop-only refuses --force".into());
        }
        let handle =
            env::var("ORCA_TERMINAL_HANDLE").map_err(|_| "missing calling worker terminal")?;
        let caller = calling(ws, &handle)?;
        if !detached {
            return detach(ws, stop_only);
        }
        env::set_current_dir(ws.parent().ok_or("missing workspace parent")?)
            .map_err(|_| "cannot leave workspace")?;
        remove::execute(ws, force, None, Some((&caller, &handle, stop_only)))
    })();
    if detached {
        match result {
            Ok(_) if stop_only => eprintln!("session stopped, workspace kept: {}", ws.display()),
            Ok(_) => eprintln!("workspace removed, branches kept: {}", ws.display()),
            Err(e) => {
                eprintln!("cleanup incomplete for {}: {e}", ws.display());
                std::process::exit(1)
            }
        }
        std::process::exit(0)
    }
    result
}
