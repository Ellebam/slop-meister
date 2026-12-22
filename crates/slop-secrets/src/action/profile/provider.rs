use super::{BAD, FAILED, Result, field, tier, transport, validate};
use crate::action::{native, read, write};
use rustix::process::{Pid, Signal, kill_process_group};
use serde_json::{Value, json};
use std::{
    env,
    io::{Read, Write},
    os::{
        fd::OwnedFd,
        unix::{fs::MetadataExt, net::UnixStream, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::LazyLock,
    time::{Duration, Instant, SystemTime},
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
const STDERR_CLASSIFY_LIMIT: u64 = 4096;

const ALLOWED_READ_ERRORS: &[&str] = &[
    "ACTION_FAILED: provider input framing failed",
    "ACTION_FAILED: response contained secret material",
    "ACTION_FAILED: supervisor argv mismatch",
    "ACTION_FAILED: supervisor binary mismatch",
    "ACTION_FAILED: supervisor peer socket check failed",
    "ACTION_FAILED: supervisor peer socket check failed: invalid peer pid",
    "ACTION_FAILED: supervisor peer socket check failed: not a socket",
    "ACTION_FAILED: supervisor peer socket check failed: peer disconnected",
    "ACTION_FAILED: supervisor peer socket check failed: permission denied",
    "ACTION_FAILED: supervisor process lookup failed",
    "ACTION_OUTPUT_LIMIT",
    "ACTION_TIMEOUT",
    "ARGUMENTS_NOT_SUPPORTED",
    "CERTIFICATE_INVALID",
    "CONFIG_INVALID",
    "CONFIG_INVALID: backlog_jql is not configured in profile",
    "CONFIG_INVALID: client certificate mismatch",
    "CONFIG_INVALID: invalid 1Password reference",
    "CONFIG_INVALID: invalid account_id or vault_id",
    "CONFIG_INVALID: invalid app_id",
    "CONFIG_INVALID: invalid origin URL",
    "CONFIG_INVALID: invalid server_ca",
    "CONFIG_INVALID: invalid vault_name or certificate_document",
    "CONFIG_INVALID: missing or invalid profile field",
    "CONFIG_INVALID: missing resolved credential",
    "CONFIG_INVALID: profile is not a JSON object",
    "CONFIG_INVALID: profile keys do not match action schema",
    "CONFIG_INVALID: provider payload invalid",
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

// Classify 1Password CLI stderr into fixed cause classes without ever surfacing stderr bytes.
fn classify_op_stderr(stderr: &[u8], fallback: &'static str) -> &'static str {
    let text = String::from_utf8_lossy(&stderr[..stderr.len().min(STDERR_CLASSIFY_LIMIT as usize)])
        .to_ascii_lowercase();
    if text.contains("rate limit") || text.contains("too many requests") || text.contains("429") {
        "ACTION_FAILED: 1Password CLI rate limited"
    } else if text.contains("unauthorized")
        || text.contains("401")
        || text.contains("invalid token")
        || text.contains("service account token")
        || text.contains("authentication")
        || text.contains("sign in")
        || text.contains("signed in")
    {
        "ACTION_FAILED: 1Password authentication refused"
    } else if text.contains("403")
        || text.contains("forbidden")
        || text.contains("permission denied")
        || text.contains("not authorized")
        || text.contains("access denied")
        || text.contains("doesn't have permission")
        || text.contains("read-only file system")
    {
        "ACTION_FAILED: 1Password access denied"
    } else if text.contains("isn't a valid")
        || text.contains("could not be found")
        || text.contains("not found")
        || text.contains("no item")
        || text.contains("no vault")
        || text.contains("does not exist")
    {
        "ACTION_FAILED: 1Password item or vault not found"
    } else if text.contains("timed out")
        || text.contains("timeout")
        || text.contains("dial tcp")
        || text.contains("no such host")
        || text.contains("connection refused")
        || text.contains("network")
        || text.contains("tls")
    {
        "ACTION_FAILED: 1Password network failure"
    } else {
        fallback
    }
}

fn account_with_op(op_bin: &Path, data: &Value) -> Result<Command> {
    let bytes = tier::private(Path::new(field(data, "token_file")?))?;
    let token = std::str::from_utf8(&bytes)
        .map_err(|_| "CONFIG_INVALID: token_file is not UTF-8")?
        .strip_prefix("OP_SERVICE_ACCOUNT_TOKEN=")
        .and_then(|v| v.strip_suffix('\n'))
        .ok_or("CONFIG_INVALID: token_file must contain OP_SERVICE_ACCOUNT_TOKEN=<token>\\n")?;
    if !SERVICE_TOKEN.is_match(token) || bytes.len() > 16384 {
        return Err("CONFIG_INVALID: invalid service account token format");
    }
    let mut op = Command::new(op_bin);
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

fn verify_with_op(op_bin: &Path, data: &Value, deadline: Instant) -> Result<Command> {
    let mut command = account_with_op(op_bin, data)?;
    let call = |argv: &[&str], err: &'static str| {
        let mut op = Command::new(op_bin);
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
            return Err(classify_op_stderr(&out.stderr, err));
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

/// `files` is the private folder for the images of a feedback read.
pub(crate) fn execute(
    data: &Value,
    args: &[String],
    files: Option<&Path>,
    cancel: &dyn Fn() -> bool,
) -> Result<Value> {
    execute_with_op(Path::new(OP), data, args, files, cancel)
}

fn execute_with_op(
    op_bin: &Path,
    data: &Value,
    args: &[String],
    files: Option<&Path>,
    cancel: &dyn Fn() -> bool,
) -> Result<Value> {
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
    let mut op = verify_with_op(op_bin, data, deadline)?;
    let mut cert = vec![];
    if let Some(doc) = data["certificate_document"].as_str() {
        let mut fetch = Command::new(op_bin);
        fetch
            .env_clear()
            .envs(op.get_envs().filter_map(|(k, v)| v.map(|v| (k, v))))
            .args(["document", "get", doc, "--vault", field(data, "vault_id")?]);
        let out =
            slop_core::api::process::run(&mut fetch, Duration::from_secs(30), tier::LIMIT as usize)
                .map_err(|_| "ACTION_FAILED: client certificate fetch failed")?;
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
    let (mut socket, input) =
        UnixStream::pair().map_err(|_| "ACTION_FAILED: provider socket unavailable")?;
    let payload = serde_json::to_vec(
        &json!({"config":data,"args":args,"files":files,"ends_ms":ends_ms(deadline)}),
    )
    .map_err(|_| BAD)?;
    if payload.len() > tier::LIMIT as usize || cancel() {
        return Err("ACTION_FAILED: provider payload too large");
    }
    op.arg(exe)
        .args(["action", "--provider"])
        .stdin(Stdio::from(OwnedFd::from(input)))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = op
        .spawn()
        .map_err(|_| "ACTION_FAILED: 1Password CLI could not start")?;
    drop(op);
    let pid = Pid::from_child(&child);
    let out = child
        .stdout
        .take()
        .ok_or("ACTION_FAILED: provider stdout unavailable")?;
    let err_pipe = child
        .stderr
        .take()
        .ok_or("ACTION_FAILED: provider stderr unavailable")?;
    let (bytes, err_bytes, send_ok, status) = std::thread::scope(|s| {
        // Keep the parent end of the socket pair open until child exit so Darwin LOCAL_PEERPID
        // still succeeds after shutdown(Write) even when `op run` delays spawning the provider.
        let socket_ref = &mut socket;
        let send = s.spawn(move || -> std::io::Result<()> {
            socket_ref.write_all(&(payload.len() as u32).to_be_bytes())?;
            socket_ref.write_all(&payload)?;
            socket_ref.write_all(&cert)?;
            socket_ref.shutdown(std::net::Shutdown::Write)
        });
        let receive = s.spawn(move || {
            let mut buf = vec![];
            out.take(transport::LIMIT as u64 + 1)
                .read_to_end(&mut buf)
                .map(|_| buf)
        });
        let receive_err = s.spawn(move || {
            let mut buf = vec![];
            let mut err_pipe = err_pipe;
            let _ = err_pipe
                .by_ref()
                .take(STDERR_CLASSIFY_LIMIT)
                .read_to_end(&mut buf);
            let _ = std::io::copy(&mut err_pipe, &mut std::io::sink());
            buf
        });
        let status = loop {
            if cancel() || Instant::now() >= deadline {
                let _ = kill_process_group(pid, Signal::KILL);
                let _ = child.wait();
                return Err("ACTION_CANCELLED_OR_TIMED_OUT");
            }
            if send.is_finished()
                && receive.is_finished()
                && receive_err.is_finished()
                && let Some(status) = child
                    .try_wait()
                    .map_err(|_| "ACTION_FAILED: provider wait failed")?
            {
                break status.code();
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let send_ok = matches!(send.join(), Ok(Ok(())));
        let stdout = receive
            .join()
            .map_err(|_| "ACTION_FAILED: provider output read failed")?
            .map_err(|_| "ACTION_FAILED: provider output read failed")?;
        let stderr = receive_err.join().unwrap_or_default();
        Ok((stdout, stderr, send_ok, status))
    })?;
    if bytes.len() > transport::LIMIT {
        return Err("ACTION_OUTPUT_LIMIT");
    }
    if action.ends_with("-write") {
        if !send_ok {
            return Err(FAILED);
        }
        let result: Value = serde_json::from_slice(&bytes).map_err(|_| FAILED)?;
        if status != Some(0)
            && result
                .as_object()
                .is_some_and(|o| o.len() == 1 && o.contains_key("error"))
        {
            return Err(FAILED);
        }
        return write::checked(action, args, status, result);
    }
    let parsed = serde_json::from_slice::<Value>(&bytes);
    if let Ok(result) = &parsed
        && status != Some(0)
        && let Some(obj) = result.as_object()
        && obj.len() == 1
        && let Some(code) = obj
            .get("error")
            .and_then(Value::as_str)
            .and_then(allowed_read_error)
    {
        return Err(code);
    }
    if !send_ok {
        return Err(classify_op_stderr(
            &err_bytes,
            "ACTION_FAILED: 1Password CLI run failed before provider read input",
        ));
    }
    let result = match parsed {
        Ok(v) => v,
        Err(_) if bytes.is_empty() => {
            return Err(classify_op_stderr(
                &err_bytes,
                "ACTION_FAILED: 1Password CLI run failed before provider started",
            ));
        }
        Err(_) => return Err("ACTION_FAILED: provider output was not valid JSON"),
    };
    if status == Some(0) && result["result"].is_string() {
        read::checked(data, args, result)
    } else if status == Some(0) {
        Err("ACTION_FAILED: provider response missing result")
    } else {
        Err("ACTION_FAILED: provider exited with unrecognized error")
    }
}

fn unix_ms() -> u64 {
    SystemTime::UNIX_EPOCH
        .elapsed()
        .map_or(0, |time| time.as_millis() as u64)
}

// 1Password can start the provider late, so both sides need the same end and not the same length.
fn ends_ms(deadline: Instant) -> u64 {
    let left = deadline.saturating_duration_since(Instant::now());
    unix_ms() + left.as_millis() as u64
}

fn time_left(ends_ms: u64) -> Duration {
    Duration::from_millis(ends_ms.saturating_sub(unix_ms())).min(WINDOW)
}

struct Envelope {
    caller: String,
    data: Value,
    args: Vec<String>,
    files: Option<PathBuf>,
    left: Duration,
    cert: Vec<u8>,
}

fn private_folder(path: &Path) -> bool {
    path.is_absolute()
        && path.symlink_metadata().is_ok_and(|m| {
            m.is_dir()
                && m.uid() == rustix::process::getuid().as_raw()
                && m.mode() & 0o7777 == 0o700
        })
}

fn serve_read(input: &Envelope) -> Result<(String, u8)> {
    let Envelope {
        data, args, cert, ..
    } = input;
    let asc = input.caller == "asc-read";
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
        deadline: Instant::now() + input.left,
    };
    read::path(data, args)?;
    let feedback = asc && args[0] == "--feedback";
    if input.files.is_some() != feedback || !input.files.iter().all(|p| private_folder(p)) {
        return Err("CONFIG_INVALID: provider payload invalid");
    }
    let mut result = read::fetch(data, args, |path| client.send("GET", path, None))?;
    if let Some(dir) = &input.files {
        read::save_screenshots(&mut result["data"], dir, |url, limit| {
            client.image(url, limit)
        })?;
    }
    let encoded = result.to_string();
    if encoded.len() >= transport::LIMIT {
        return Err("ACTION_OUTPUT_LIMIT");
    }
    if encoded.contains(&token) || pass.is_some_and(|p| !p.is_empty() && encoded.contains(&p)) {
        return Err("ACTION_FAILED: response contained secret material");
    }
    Ok((encoded, 0))
}

fn serve_envelope() -> Result<Envelope> {
    if env::var_os(TOKEN).is_some() {
        return Err("CONFIG_INVALID: service token leaked into provider");
    }
    let caller = native::supervisor()?;
    let mut stream = std::io::stdin().lock();
    let mut size = [0; 4];
    stream
        .read_exact(&mut size)
        .map_err(|_| "ACTION_FAILED: provider input framing failed")?;
    let size = u32::from_be_bytes(size) as usize;
    if size > tier::LIMIT as usize {
        return Err("CONFIG_INVALID: provider payload invalid");
    }
    let mut bytes = vec![0; size];
    stream
        .read_exact(&mut bytes)
        .map_err(|_| "ACTION_FAILED: provider input framing failed")?;
    let payload: Value =
        serde_json::from_slice(&bytes).map_err(|_| "CONFIG_INVALID: provider payload invalid")?;
    let data = payload["config"].clone();
    let action = field(&data, "action")?;
    if caller != action {
        return Err("CONFIG_INVALID: supervisor action mismatch");
    }
    validate(&data, action)?;
    let args: Vec<String> = serde_json::from_value(payload["args"].clone())
        .map_err(|_| "CONFIG_INVALID: provider payload invalid")?;
    let files: Option<PathBuf> = serde_json::from_value(payload["files"].clone())
        .map_err(|_| "CONFIG_INVALID: provider payload invalid")?;
    let left = payload["ends_ms"]
        .as_u64()
        .map(time_left)
        .ok_or("CONFIG_INVALID: provider payload invalid")?;
    let mut cert = vec![];
    stream
        .take(tier::LIMIT + 1)
        .read_to_end(&mut cert)
        .map_err(|_| "ACTION_FAILED: provider input framing failed")?;
    if cert.len() as u64 > tier::LIMIT
        || cert.is_empty() == data["certificate_document"].is_string()
    {
        return Err("CONFIG_INVALID: client certificate mismatch");
    }
    Ok(Envelope {
        caller,
        data,
        args,
        files,
        left,
        cert,
    })
}

pub(crate) fn serve() -> Result<u8> {
    let input = match serve_envelope() {
        Ok(env) => env,
        Err(error) => {
            if let Some(code) = allowed_read_error(error) {
                println!("{}", json!({"error": code}));
            }
            return Ok(1);
        }
    };
    if !input.caller.ends_with("-write") {
        return match serve_read(&input) {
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
    let Envelope {
        caller,
        data,
        args,
        cert,
        ..
    } = input;
    let token = env::var("JIRA_PAT").map_err(|_| "CONFIG_INVALID: missing resolved credential")?;
    let pass = env::var("JIRA_CERT_PASSWORD").ok();
    let mut client = transport::Client {
        origin: field(&data, "origin")?,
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
    write::validate(&caller, &args)?;
    read::identify(&data, |path| client.send("GET", path, None))?;
    let result = write::apply(&caller, &args, |m, p, b| client.send(m, p, b))?;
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
    for code in [
        "ACTION_OUTPUT_LIMIT",
        "IDENTITY_MISMATCH",
        "RELATED_LIMIT",
        "SELECTOR_UNAVAILABLE",
        "ACTION_FAILED: supervisor peer socket check failed",
        "ACTION_FAILED: supervisor peer socket check failed: invalid peer pid",
        "ACTION_FAILED: supervisor peer socket check failed: not a socket",
        "ACTION_FAILED: supervisor peer socket check failed: peer disconnected",
        "ACTION_FAILED: supervisor peer socket check failed: permission denied",
        "ACTION_FAILED: supervisor process lookup failed",
        "ACTION_FAILED: supervisor binary mismatch",
        "ACTION_FAILED: supervisor argv mismatch",
        "ACTION_FAILED: response contained secret material",
    ] {
        assert_eq!(allowed_read_error(code), Some(code));
    }
    assert_eq!(allowed_read_error("leaked-secret-value"), None);
    assert_eq!(allowed_read_error(""), None);
}

#[test]
fn op_stderr_classifier_returns_only_fixed_cause_classes() {
    let fallback = "ACTION_FAILED: 1Password CLI run failed before provider started";
    for (raw, expected) in [
        (
            b"HTTP 429 Too Many Requests token=ops_secret" as &[u8],
            "ACTION_FAILED: 1Password CLI rate limited",
        ),
        (
            b"[ERROR] 401 unauthorized service account token=ops_secret",
            "ACTION_FAILED: 1Password authentication refused",
        ),
        (
            b"[ERROR] 403 permission denied for vault ops_secret",
            "ACTION_FAILED: 1Password access denied",
        ),
        (
            b"[ERROR] \"Item\" isn't a valid item in vault Example",
            "ACTION_FAILED: 1Password item or vault not found",
        ),
        (
            b"dial tcp 1.2.3.4:443: i/o timeout",
            "ACTION_FAILED: 1Password network failure",
        ),
        (b"unrecognized error ops_secret https://x/y", fallback),
    ] {
        let got = classify_op_stderr(raw, fallback);
        assert_eq!(got, expected);
        assert!(!got.contains("ops_secret"));
    }
}

#[test]
fn execute_classifies_provider_failures_and_passes_valid_reads() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let private = root.join("private");
    fs::create_dir(&private).unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
    let token_file = private.join("token");
    fs::write(&token_file, b"OP_SERVICE_ACCOUNT_TOKEN=ops_synthetic\n").unwrap();
    fs::set_permissions(&token_file, fs::Permissions::from_mode(0o600)).unwrap();
    let op_bin = root.join("op");
    let data = json!({
        "plot": "demo",
        "action": "jira-read",
        "account_id": "a".repeat(26),
        "vault_id": "b".repeat(26),
        "vault_name": "Example",
        "token_file": token_file,
        "origin": "https://demo.invalid",
        "expected_user": "reader",
        "pat_ref": "op://Example/Item/field",
        "backlog_jql": "project = DEMO ORDER BY key ASC",
    });
    let args = ["--issue", "DEMO-1"].map(String::from);

    let write_stub = |run_branch: &str| {
        fs::write(
            &op_bin,
            format!(
                r#"#!/bin/sh
set -eu
case "$1" in
user) echo '{{"type":"SERVICE_ACCOUNT","state":"ACTIVE","id":"aaaaaaaaaaaaaaaaaaaaaaaaaa"}}';;
vault) echo '[{{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbb","name":"Example"}}]' ;;
run) {run_branch};;
*) exit 7;;
esac
"#
            ),
        )
        .unwrap();
        fs::set_permissions(&op_bin, fs::Permissions::from_mode(0o700)).unwrap();
    };

    for (branch, expected) in [
        (
            r#"echo '[ERROR] 429 rate limit exceeded ops_secret_leak' >&2; exit 1"#,
            "ACTION_FAILED: 1Password CLI rate limited",
        ),
        (
            r#"echo '[ERROR] 403 permission denied ops_secret_leak' >&2; exit 1"#,
            "ACTION_FAILED: 1Password access denied",
        ),
        (
            r#"echo '[ERROR] field "JIRA_PAT" does not exist ops_secret_leak' >&2; exit 1"#,
            "ACTION_FAILED: 1Password item or vault not found",
        ),
        (
            // Exit without reading stdin to simulate a pre-read provider error and BrokenPipe.
            r#"echo '{"error":"ACTION_FAILED: supervisor peer socket check failed"}'; exit 1"#,
            "ACTION_FAILED: supervisor peer socket check failed",
        ),
    ] {
        write_stub(branch);
        let err = execute_with_op(&op_bin, &data, &args, None, &|| false).unwrap_err();
        assert_eq!(err, expected);
        assert!(!err.contains("ops_secret_leak"));
    }

    // Valid provider output after draining framed stdin passes through checked read validation.
    write_stub(
        r#"cat >/dev/null; echo '{"result":"JIRA_CONTEXT_PASS","operation":"issue","data":{"key":"DEMO-1","fields":{}}}'"#,
    );
    let ok = execute_with_op(&op_bin, &data, &args, None, &|| false).unwrap();
    assert_eq!(ok["result"], "JIRA_CONTEXT_PASS");

    // Write actions still return ACTION_FAILED (not INVALID_RECEIPT) on envelope JSON errors.
    let mut write_data = data.clone();
    write_data["action"] = json!("jira-write");
    let write_args = ["--create", "DEMO", "--fields", r#"{"summary":"x"}"#].map(String::from);
    write_stub(
        r#"cat >/dev/null; echo '{"error":"ACTION_FAILED: supervisor peer socket check failed"}'; exit 1"#,
    );
    assert_eq!(
        execute_with_op(&op_bin, &write_data, &write_args, None, &|| false).unwrap_err(),
        "ACTION_FAILED"
    );
}

#[test]
fn late_provider_ends_with_its_supervisor() {
    let ends = ends_ms(Instant::now() + Duration::from_secs(100));
    std::thread::sleep(Duration::from_millis(200));
    let left = time_left(ends);
    assert!(left <= Duration::from_millis(99_850) && left > Duration::from_secs(60));
    assert_eq!(time_left(0), Duration::ZERO);
    assert_eq!(time_left(u64::MAX), WINDOW);
}

#[test]
#[ignore]
fn peer_socket_probe_helper() {
    let expected: i32 = env::var("SLOP_TEST_EXPECT_PID")
        .expect("SLOP_TEST_EXPECT_PID")
        .parse()
        .expect("numeric pid");
    assert_eq!(native::peer_pid(), Ok(expected));
}

#[test]
fn peer_socket_stays_connected_after_parent_write_and_shutdown() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let private = root.join("private");
    fs::create_dir(&private).unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
    let token_file = private.join("token");
    fs::write(&token_file, b"OP_SERVICE_ACCOUNT_TOKEN=ops_synthetic\n").unwrap();
    fs::set_permissions(&token_file, fs::Permissions::from_mode(0o600)).unwrap();
    let op_bin = root.join("op");
    let test_bin = env::current_exe().unwrap();
    let parent_pid = std::process::id();
    // Delay before probing fd 0 so the parent's send thread finishes write_all + shutdown(Write)
    // first. On macOS this fails with ENOTCONN if execute() drops the parent socket early.
    fs::write(
        &op_bin,
        format!(
            r#"#!/bin/sh
set -eu
case "$1" in
user) echo '{{"type":"SERVICE_ACCOUNT","state":"ACTIVE","id":"aaaaaaaaaaaaaaaaaaaaaaaaaa"}}';;
vault) echo '[{{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbb","name":"Example"}}]' ;;
run)
  sleep 0.2
  SLOP_TEST_EXPECT_PID={parent_pid} "{}" --exact action::profile::provider::peer_socket_probe_helper --ignored >/dev/null
  cat >/dev/null
  echo '{{"result":"JIRA_CONTEXT_PASS","operation":"issue","data":{{"key":"DEMO-1","fields":{{}}}}}}'
  ;;
*) exit 7;;
esac
"#,
            test_bin.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&op_bin, fs::Permissions::from_mode(0o700)).unwrap();
    let data = json!({
        "plot": "demo",
        "action": "jira-read",
        "account_id": "a".repeat(26),
        "vault_id": "b".repeat(26),
        "vault_name": "Example",
        "token_file": token_file,
        "origin": "https://demo.invalid",
        "expected_user": "reader",
        "pat_ref": "op://Example/Item/field",
        "backlog_jql": "project = DEMO ORDER BY key ASC",
    });
    let args = ["--issue", "DEMO-1"].map(String::from);
    let ok = execute_with_op(&op_bin, &data, &args, None, &|| false).unwrap();
    assert_eq!(ok["result"], "JIRA_CONTEXT_PASS");
}
