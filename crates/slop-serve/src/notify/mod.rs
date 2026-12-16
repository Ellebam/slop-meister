use crate::board::{
    CONFIG, Result,
    actions::{owner, valid},
    call, field, settings,
};
use serde_json::{Value, json};
use slop_core::{Command, api::process};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    time::{Duration, Instant},
};

pub const COMMANDS: &[Command] = &[Command {
    path: &["serve", "board-notify"],
    flags: &[("config", 1), ("channel", 1), ("once", 0)],
}];
const WAIT: Duration = Duration::from_secs(30);

fn orca(program: &str, args: &[&str]) -> Result<Value> {
    let out = process::run(
        std::process::Command::new(program).args(args).arg("--json"),
        WAIT,
        1024 * 1024,
    )?;
    let mut data: Value = serde_json::from_slice(&out.stdout)?;
    if out.code != 0 || data["ok"] != true || !data["result"].is_object() {
        return Err("no receipt".into());
    }
    Ok(data["result"].take())
}

fn send(config: &Value, item: &Value, n: u64) -> Result<()> {
    let program = field(config, "orca")?;
    let run = field(item, "run")?;
    let env = item["environment"].as_str().ok_or("environment")?;
    owner(run, env)?;
    let bot = run.starts_with("bot:");
    let target = if bot {
        run.to_string()
    } else if env.is_empty() {
        format!("run:{run}")
    } else {
        let record = orca(
            program,
            &[
                "orchestration",
                "run-show",
                "--environment",
                env,
                "--id",
                run,
                "--full",
            ],
        )?;
        let r = &record["run"];
        let handle = field(r, "coordinator_handle")?;
        if r["id"] != run || r["legacy"] != 0 || !valid(handle, "term_[A-Za-z0-9_-]{1,128}") {
            return Err("unknown coordinator".into());
        }
        handle.into()
    };
    let event = if item["removed"] == 1 {
        "was removed by the operator"
    } else {
        "has an answer"
    };
    let subject = format!("Decision board: question {n} {event}");
    let body = format!(
        "Question {n} on the decision board {event}. Pick it up by its number with the board skill. This notice is information and carries no answer."
    );
    let mut args = vec!["orchestration", "send"];
    if !env.is_empty() {
        args.extend(["--on", env])
    }
    args.extend(["--to", &target]);
    if bot {
        args.extend(["--type", "status"])
    }
    args.extend(["--subject", &subject, "--body", &body]);
    if !valid(
        field(&orca(program, &args)?, "messageId")?,
        "msg_[A-Za-z0-9_-]{1,128}",
    ) {
        return Err("invalid receipt".into());
    }
    let ack = call(config, &json!({"op":"delivered","number":n}))?;
    if ack["delivered"] != n {
        return Err("no acknowledgement".into());
    }
    Ok(())
}

fn round(config: &Value, retry: &mut HashMap<u64, Instant>) -> Result<()> {
    let pending = call(config, &json!({"op":"pending"}))?;
    retry.retain(|_, t| t.elapsed() < Duration::from_secs(300));
    for item in pending["pending"].as_array().ok_or("pending")? {
        let n = item["number"].as_u64().filter(|n| *n > 0).ok_or("number")?;
        if !retry.contains_key(&n) && send(config, item, n).is_err() {
            retry.insert(n, Instant::now());
        }
    }
    if !retry.is_empty() {
        return Err("not delivered".into());
    }
    Ok(())
}

fn launch(config: &Value, path: &Path) -> Result<()> {
    let dir = tempfile::Builder::new()
        .prefix("board-")
        .tempdir_in(std::env::var_os("RUNTIME_DIRECTORY").unwrap_or_else(|| "/tmp".into()))?;
    let channel = dir.path().join("sender");
    let listener = UnixListener::bind(&channel)?;
    listener.set_nonblocking(true)?;
    let quote = |p: &Path| -> Result<String> {
        Ok(format!(
            "'{}'",
            p.to_str().ok_or("path")?.replace('\'', "'\"'\"'")
        ))
    };
    let cmd = format!(
        "ulimit -c 0 && exec /usr/bin/setpriv --no-new-privs {} serve board-notify --config {} --channel {}",
        quote(&std::env::current_exe()?)?,
        quote(&path.canonicalize()?)?,
        quote(&channel)?
    );
    let worktree = format!("path:{}", std::env::current_dir()?.display());
    let receipt = orca(
        field(config, "orca")?,
        &[
            "terminal",
            "create",
            "--worktree",
            &worktree,
            "--title",
            "Decision board notices",
            "--command",
            &cmd,
        ],
    )?;
    let handle = field(&receipt["terminal"], "handle")?;
    let start = Instant::now();
    let mut stream = loop {
        match listener.accept() {
            Ok((s, _)) => break s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && start.elapsed() < WAIT => {
                std::thread::sleep(Duration::from_millis(50))
            }
            Err(e) => return Err(e.into()),
        }
    };
    stream.set_read_timeout(Some(WAIT))?;
    let mut line = String::new();
    BufReader::new((&stream).take(150)).read_line(&mut line)?;
    if line != format!("{handle}\n") {
        return Err("wrong sender".into());
    }
    stream.write_all(b"1")?;
    drop(dir);
    stream.set_read_timeout(None)?;
    if let Some(path) = std::env::var_os("NOTIFY_SOCKET") {
        std::os::unix::net::UnixDatagram::unbound()?.send_to(b"READY=1", path)?;
    }
    stream.read_exact(&mut [0])?;
    Err("sender disconnected".into())
}

pub(crate) fn start(args: &clap::ArgMatches) -> Result<()> {
    let path = Path::new(
        args.get_one::<String>("config")
            .map_or(CONFIG, String::as_str),
    );
    let config = settings(path)?;
    let mut retry = HashMap::new();
    if args.get_flag("once") {
        return round(&config, &mut retry);
    }
    let Some(channel) = args.get_one::<String>("channel") else {
        return launch(&config, path);
    };
    let handle = std::env::var("ORCA_TERMINAL_HANDLE")?;
    if !valid(&handle, "term_[A-Za-z0-9_-]{1,128}") {
        return Err("sender".into());
    }
    let mut stream = UnixStream::connect(channel)?;
    stream.set_read_timeout(Some(WAIT))?;
    writeln!(stream, "{handle}")?;
    let mut ack = [0];
    stream.read_exact(&mut ack)?;
    if ack != *b"1" {
        return Err("wrong channel".into());
    }
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    loop {
        if round(&config, &mut retry).is_err() {
            eprintln!("Board notice delivery pending")
        }
        match stream.read(&mut ack) {
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            _ => return Ok(()),
        }
    }
}
