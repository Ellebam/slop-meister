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

const ALLOWED_READ_ERRORS: &[&str] = &[
    "ACTION_OUTPUT_LIMIT",
    "ACTION_TIMEOUT",
    "ARGUMENTS_NOT_SUPPORTED",
    "CERTIFICATE_INVALID",
    "CONFIG_INVALID",
    "CONFIG_INVALID: backlog_jql is not configured in profile",
    "CONFIG_INVALID: client certificate mismatch",
    "CONFIG_INVALID: invalid 1Password reference",
    "CONFIG_INVALID: invalid app_id",
    "CONFIG_INVALID: invalid account_id or vault_id",
    "CONFIG_INVALID: invalid origin URL",
    "CONFIG_INVALID: invalid server_ca",
    "CONFIG_INVALID: invalid vault_name or certificate_document",
    "CONFIG_INVALID: missing or invalid profile field",
    "CONFIG_INVALID: missing resolved credential",
    "CONFIG_INVALID: profile is not a JSON object",
    "CONFIG_INVALID: profile keys do not match action schema",
    "CONFIG_INVALID: service token leaked into provider",
    "CONFIG_INVALID: supervisor action mismatch",
    "CONFIG_INVALID: token_file must be an absolute path",
    "CREDENTIAL_INPUT_INVALID",
    "HTTP_STATUS_REFUSED",
    "IDENTITY_MISMATCH",
    "NATIVE_APPROVAL_REQUIRED",
    "NETWORK_OR_TLS_FAILED",
    "RELATED_LIMIT",
    "RESPONSE_INVALID",
    "RESPONSE_TOO_LARGE",
    "SEARCH_LIMIT",
    "SELECTOR_UNAVAILABLE",
];

fn allowed_read_error(code: &str) -> Option<&'static str> {
    ALLOWED_READ_ERRORS.iter().copied().find(|&c| c == code)
}

fn account(data: &Value) -> Result<Command> {
    let bytes = tier::private(Path::new(field(data, "token_file")?))?;
    let token = std::str::from_utf8(&bytes)
        .map_err(|_| "CONFIG_INVALID: token_file is not UTF-8")?
        .strip_prefix("OP_SERVICE_ACCOUNT_TOKEN=")
        .and_then(|v| v.strip_suffix('\n'))
        .ok_or("CONFIG_INVALID: token_file must contain OP_SERVICE_ACCOUNT_TOKEN=<token>\\n")?;
    if !SERVICE_TOKEN.is_match(token) || bytes.len() > 16384 {
        return Err("CONFIG_INVALID: invalid service account token format");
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
    let call = |argv: &[&str], err: &'static str| {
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
        .map_err(|_| err)?;
        if out.code != 0 {
            return Err(err);
        }
        Ok(out.stdout)
    };
    let user: Value = serde_json::from_slice(&call(
        &["user", "get", "--me", "--format", "json"],
        "ACTION_FAILED: 1Password CLI failed during user verification",
    )?)
    .map_err(|_| "CONFIG_INVALID: invalid 1Password user response")?;
    if user["type"] != "SERVICE_ACCOUNT"
        || user["state"] != "ACTIVE"
        || !field(&user, "id")?.eq_ignore_ascii_case(field(data, "account_id")?)
    {
        return Err("SERVICE_ACCOUNT_IDENTITY_MISMATCH");
    }
    let vaults: Vec<Value> = serde_json::from_slice(&call(
        &["vault", "list", "--format", "json"],
        "ACTION_FAILED: 1Password CLI failed during vault verification",
    )?)
    .map_err(|_| "CONFIG_INVALID: invalid 1Password vault response")?;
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
    } else if status != Some(0)
        && let Some(obj) = result.as_object()
        && obj.len() == 1
        && let Some(code) = obj
            .get("error")
            .and_then(Value::as_str)
            .and_then(allowed_read_error)
    {
        Err(code)
    } else {
        Err(FAILED)
    }
}

fn serve_read(caller: &str, data: &Value, args: &[String], cert: &[u8]) -> Result<(String, u8)> {
    let asc = caller == "asc-read";
    let token = if asc {
        read::token()?
    } else {
        env::var("JIRA_PAT").map_err(|_| "CONFIG_INVALID: missing resolved credential")?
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
            Some((
                cert,
                pass.as_deref()
                    .ok_or("CONFIG_INVALID: missing resolved credential")?,
            ))
        },
        ca: data["server_ca"].as_str().map(Path::new),
        requests: 0,
        deadline: Instant::now() + WINDOW,
    };
    read::path(data, args)?;
    let result = read::fetch(data, args, |path| client.send("GET", path, None))?;
    let encoded = result.to_string();
    if encoded.len() >= transport::LIMIT {
        return Err("ACTION_OUTPUT_LIMIT");
    }
    if encoded.contains(&token) || pass.is_some_and(|p| !p.is_empty() && encoded.contains(&p)) {
        return Err(FAILED);
    }
    Ok((encoded, 0))
}

pub(crate) fn serve() -> Result<u8> {
    if env::var_os(TOKEN).is_some() {
        return Err("CONFIG_INVALID: service token leaked into provider");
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
        return Err("CONFIG_INVALID: supervisor action mismatch");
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
        return Err("CONFIG_INVALID: client certificate mismatch");
    }
    if !action.ends_with("-write") {
        return match serve_read(&caller, data, &args, &cert) {
            Ok((encoded, code)) => {
                println!("{encoded}");
                Ok(code)
            }
            Err(error) => {
                if let Some(code) = allowed_read_error(error) {
                    println!("{}", json!({"error": code}));
                }
                Ok(1)
            }
        };
    }
    let token = env::var("JIRA_PAT").map_err(|_| "CONFIG_INVALID: missing resolved credential")?;
    let pass = env::var("JIRA_CERT_PASSWORD").ok();
    let mut client = transport::Client {
        origin: field(data, "origin")?,
        token: &token,
        certificate: if cert.is_empty() {
            None
        } else {
            Some((
                &cert,
                pass.as_deref()
                    .ok_or("CONFIG_INVALID: missing resolved credential")?,
            ))
        },
        ca: data["server_ca"].as_str().map(Path::new),
        requests: 0,
        deadline: Instant::now() + WINDOW,
    };
    write::validate(action, &args)?;
    read::identify(data, |path| client.send("GET", path, None))?;
    let result = write::apply(action, &args, |m, p, b| client.send(m, p, b))?;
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

#[test]
fn read_error_allow_list_admits_known_codes_and_rejects_arbitrary_text() {
    assert_eq!(
        allowed_read_error("ACTION_OUTPUT_LIMIT"),
        Some("ACTION_OUTPUT_LIMIT")
    );
    assert_eq!(
        allowed_read_error("IDENTITY_MISMATCH"),
        Some("IDENTITY_MISMATCH")
    );
    assert_eq!(allowed_read_error("RELATED_LIMIT"), Some("RELATED_LIMIT"));
    assert_eq!(
        allowed_read_error("SELECTOR_UNAVAILABLE"),
        Some("SELECTOR_UNAVAILABLE")
    );
    assert_eq!(allowed_read_error("leaked-secret-value"), None);
    assert_eq!(allowed_read_error(""), None);
}
