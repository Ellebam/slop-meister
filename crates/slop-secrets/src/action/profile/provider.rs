use super::{BAD, FAILED, Result, field, tier, transport, validate};
use crate::action::{native, read, write};
use rustix::process::{Pid, Signal, kill_process_group};
use serde_json::{Value, json};
use std::{
    env,
    io::{Read, Write},
    os::{
        fd::OwnedFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Command, Stdio},
    sync::LazyLock,
    time::{Duration, Instant},
};

static SERVICE_TOKEN: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^ops_[A-Za-z0-9_-]+={0,2}$").unwrap());

const OP: &str = if cfg!(target_os = "macos") {
    "/opt/homebrew/bin/op"
} else {
    "/usr/bin/op"
};
const WINDOW: Duration = Duration::from_secs(300);
const TOKEN: &str = "OP_SERVICE_ACCOUNT_TOKEN";
fn account(data: &Value) -> Result<Command> {
    let bytes = tier::private(Path::new(field(data, "token_file")?))?;
    let token = std::str::from_utf8(&bytes)
        .map_err(|_| BAD)?
        .strip_prefix("OP_SERVICE_ACCOUNT_TOKEN=")
        .and_then(|v| v.strip_suffix('\n'))
        .ok_or(BAD)?;
    if !SERVICE_TOKEN.is_match(token) || bytes.len() > 16384 {
        return Err(BAD);
    }
    let mut op = Command::new(OP);
    let home = tier::home()?;
    op.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("OP_BIOMETRIC_UNLOCK_ENABLED", "false")
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env(TOKEN, token)
        .env(
            "HOME",
            if cfg!(target_os = "macos") {
                Path::new("/var/empty")
            } else {
                &home
            },
        );
    Ok(op)
}
fn verify(data: &Value, deadline: Instant) -> Result<Command> {
    let mut command = account(data)?;
    let call = |argv: &[&str]| {
        let mut op = Command::new(OP);
        op.env_clear()
            .envs(command.get_envs().filter_map(|(k, v)| v.map(|v| (k, v))))
            .args(argv);
        let out = slop_core::api::process::run(
            &mut op,
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_secs(30)),
            tier::LIMIT as usize,
        )
        .map_err(|_| FAILED)?;
        if out.code != 0 {
            return Err(FAILED);
        }
        Ok(out.stdout)
    };
    let user: Value = serde_json::from_slice(&call(&["user", "get", "--me", "--format", "json"])?)
        .map_err(|_| BAD)?;
    if user["type"] != "SERVICE_ACCOUNT"
        || user["state"] != "ACTIVE"
        || !field(&user, "id")?.eq_ignore_ascii_case(field(data, "account_id")?)
    {
        return Err("SERVICE_ACCOUNT_IDENTITY_MISMATCH");
    }
    let vaults: Vec<Value> =
        serde_json::from_slice(&call(&["vault", "list", "--format", "json"])?).map_err(|_| BAD)?;
    if vaults.len() != 1
        || vaults[0]["name"] != data["vault_name"]
        || !field(&vaults[0], "id")?.eq_ignore_ascii_case(field(data, "vault_id")?)
    {
        return Err("VAULT_SCOPE_MISMATCH");
    }
    command.args(["run", "--", "/usr/bin/env", "-u", TOKEN]);
    Ok(command)
}
pub(crate) fn execute(data: &Value, args: &[String], cancel: &dyn Fn() -> bool) -> Result<Value> {
    let action = field(data, "action")?;
    let deadline = Instant::now() + WINDOW;
    if action.ends_with("-write") {
        write::validate(action, args)?;
    } else {
        read::path(data, args)?;
    }
    transport::backend()?;
    if cancel() {
        return Err("CANCELLED");
    }
    let mut op = verify(data, deadline)?;
    let mut cert = vec![];
    if let Some(doc) = data["certificate_document"].as_str() {
        let mut fetch = Command::new(OP);
        fetch
            .env_clear()
            .envs(op.get_envs().filter_map(|(k, v)| v.map(|v| (k, v))))
            .args(["document", "get", doc, "--vault", field(data, "vault_id")?]);
        let out =
            slop_core::api::process::run(&mut fetch, Duration::from_secs(30), tier::LIMIT as usize)
                .map_err(|_| FAILED)?;
        if out.code != 0 || out.stdout.is_empty() {
            return Err("CERTIFICATE_INVALID");
        }
        cert = out.stdout;
    }
    for (name, key) in [
        ("JIRA_PAT", "pat_ref"),
        ("JIRA_CERT_PASSWORD", "password_ref"),
        ("ASC_KEY", "key_ref"),
        ("ASC_ISSUER", "issuer_ref"),
        ("ASC_KEY_ID", "key_id_ref"),
    ] {
        if let Some(v) = data[key].as_str() {
            op.env(name, v);
        }
    }
    let exe = env::current_exe().map_err(|_| BAD)?;
    let (mut socket, input) = UnixStream::pair().map_err(|_| FAILED)?;
    let payload = serde_json::to_vec(&json!({"config":data,"args":args})).map_err(|_| BAD)?;
    if payload.len() > tier::LIMIT as usize || cancel() {
        return Err(FAILED);
    }
    op.arg(exe)
        .args(["action", "--provider"])
        .stdin(Stdio::from(OwnedFd::from(input)))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let mut child = op.spawn().map_err(|_| FAILED)?;
    drop(op);
    let pid = Pid::from_child(&child);
    let out = child.stdout.take().ok_or(FAILED)?;
    let (bytes, status) = std::thread::scope(|s| {
        let send = s.spawn(move || -> std::io::Result<()> {
            socket.write_all(&(payload.len() as u32).to_be_bytes())?;
            socket.write_all(&payload)?;
            socket.write_all(&cert)?;
            socket.shutdown(std::net::Shutdown::Write)
        });
        let receive = s.spawn(move || {
            let mut buf = vec![];
            out.take(transport::LIMIT as u64 + 1)
                .read_to_end(&mut buf)
                .map(|_| buf)
        });
        let status = loop {
            if cancel() || Instant::now() >= deadline {
                let _ = kill_process_group(pid, Signal::KILL);
                let _ = child.wait();
                return Err("ACTION_CANCELLED_OR_TIMED_OUT");
            }
            if send.is_finished()
                && receive.is_finished()
                && let Some(status) = child.try_wait().map_err(|_| FAILED)?
            {
                break status.code();
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        send.join().map_err(|_| FAILED)?.map_err(|_| FAILED)?;
        Ok((
            receive.join().map_err(|_| FAILED)?.map_err(|_| FAILED)?,
            status,
        ))
    })?;
    if bytes.len() > transport::LIMIT {
        return Err("ACTION_OUTPUT_LIMIT");
    }
    let result: Value = serde_json::from_slice(&bytes).map_err(|_| FAILED)?;
    if action.ends_with("-write") {
        write::checked(action, args, status, result)
    } else if status == Some(0) && result["result"].is_string() {
        read::checked(data, args, result)
    } else {
        Err(FAILED)
    }
}
pub(crate) fn serve() -> Result<u8> {
    if env::var_os(TOKEN).is_some() {
        return Err(BAD);
    }
    let caller = native::supervisor()?;
    let mut stream = std::io::stdin().lock();
    let mut size = [0; 4];
    stream.read_exact(&mut size).map_err(|_| BAD)?;
    let size = u32::from_be_bytes(size) as usize;
    if size > tier::LIMIT as usize {
        return Err(BAD);
    }
    let mut bytes = vec![0; size];
    stream.read_exact(&mut bytes).map_err(|_| BAD)?;
    let payload: Value = serde_json::from_slice(&bytes).map_err(|_| BAD)?;
    let data = &payload["config"];
    let action = field(data, "action")?;
    if caller != action {
        return Err(BAD);
    }
    validate(data, action)?;
    let args: Vec<String> = serde_json::from_value(payload["args"].clone()).map_err(|_| BAD)?;
    let mut cert = vec![];
    stream
        .take(tier::LIMIT + 1)
        .read_to_end(&mut cert)
        .map_err(|_| BAD)?;
    if cert.len() as u64 > tier::LIMIT
        || cert.is_empty() == data["certificate_document"].is_string()
    {
        return Err(BAD);
    }
    let asc = action == "asc-read";
    let token = if asc {
        read::token()?
    } else {
        env::var("JIRA_PAT").map_err(|_| BAD)?
    };
    let pass = env::var("JIRA_CERT_PASSWORD").ok();
    let mut client = transport::Client {
        origin: if asc {
            "https://api.appstoreconnect.apple.com"
        } else {
            field(data, "origin")?
        },
        token: &token,
        certificate: if cert.is_empty() {
            None
        } else {
            Some((&cert, pass.as_deref().ok_or(BAD)?))
        },
        ca: data["server_ca"].as_str().map(Path::new),
        requests: 0,
        deadline: Instant::now() + WINDOW,
    };
    if action.ends_with("-write") {
        write::validate(action, &args)?;
    } else {
        read::path(data, &args)?;
    }
    let result = if action.ends_with("-write") {
        read::identify(data, |path| client.send("GET", path, None))?;
        write::apply(action, &args, |m, p, b| client.send(m, p, b))?
    } else {
        read::fetch(data, &args, |path| client.send("GET", path, None))?
    };
    let encoded = result.to_string();
    if encoded.len() >= transport::LIMIT
        || encoded.contains(&token)
        || pass.is_some_and(|p| !p.is_empty() && encoded.contains(&p))
    {
        return Err(FAILED);
    }
    println!("{encoded}");
    Ok(u8::from(result["result"] == "WRITE_INCOMPLETE"))
}
