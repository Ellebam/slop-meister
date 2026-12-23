#[cfg(test)]
mod tests;
use serde_json::{Value, json};
use slop_core::api::{
    envelope::{Operation, PREFLIGHT_SECONDS, Request},
    process::Output,
};
use std::{
    fs,
    io::{self, Read, Seek, Write},
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

// A launch refused before any task-state write carries its reason after this prefix.
const PARTIAL: &str = "uncertain_mutation: ";
const REFUSED: &str = "launch_refused: ";

const OPTIONS: [&str; 15] = [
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
];

fn check_route(path: &Path) -> Result<(), String> {
    const MAX_LINKS: usize = 40;
    if !path.is_absolute() {
        return Err("unsafe SSH route".into());
    }
    // A canonical path alone skips directories that can replace an intermediate link.
    let mut pending: Vec<_> = path.iter().rev().map(ToOwned::to_owned).collect();
    let mut current = std::path::PathBuf::new();
    let mut links = 0;
    while let Some(part) = pending.pop() {
        current.push(part);
        let m = current
            .symlink_metadata()
            .map_err(|_| "missing SSH route")?;
        if m.uid() != 0 && m.uid() != rustix::process::getuid().as_raw() {
            return Err("unsafe SSH route".into());
        }
        if m.is_symlink() {
            links += 1;
            if links > MAX_LINKS {
                return Err("too many SSH route links".into());
            }
            let target = current.read_link().map_err(|_| "missing SSH route")?;
            current.pop();
            pending.extend(target.iter().rev().map(ToOwned::to_owned));
            continue;
        }
        if (m.mode() & 0o022 != 0 && !(m.is_dir() && m.uid() == 0 && m.mode() & 0o1000 != 0))
            || (pending.is_empty() && (!m.is_file() || m.len() > 65536))
        {
            return Err("unsafe SSH route".into());
        }
    }
    Ok(())
}

pub(crate) fn route(home: &Path, host: &str) -> Result<Command, String> {
    if !crate::plots::name(host) || host.len() > 32 {
        return Err("invalid host alias".into());
    }
    let path = home.join(".ssh/slopmeister-remote.conf");
    check_route(&path)?;
    let mut declared = false;
    let mut defaults = false;
    for line in fs::read_to_string(&path)
        .map_err(|_| "invalid SSH route")?
        .lines()
    {
        let row = line.split('#').next().unwrap().trim();
        if row
            .split(['=', ' ', '\t'])
            .next()
            .unwrap()
            .eq_ignore_ascii_case("include")
        {
            return Err("SSH route includes another file".into());
        }
        let mut fields = row.split(['=', ' ', '\t']).filter(|s| !s.is_empty());
        if fields
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("host"))
        {
            let alias = fields.next().ok_or("missing SSH host")?;
            if defaults || fields.next().is_some() || (alias == host && declared) {
                return Err("need one explicit SSH alias per block".into());
            }
            if alias == "*" {
                defaults = true;
                continue;
            }
            if !crate::plots::name(alias) {
                return Err("invalid SSH alias".into());
            }
            declared |= alias == host;
        }
    }
    if !declared {
        return Err("undeclared SSH alias".into());
    }
    let mut cmd = Command::new("ssh");
    cmd.arg("-F").arg(path);
    for option in OPTIONS {
        cmd.args(["-o", option]);
    }
    cmd.args(["-o", "ServerAliveCountMax=2", "--", host]);
    Ok(cmd)
}

// A seekable anonymous input avoids blocking on a full pipe while the peer writes.
pub fn input(
    cmd: &mut Command,
    bytes: &[u8],
    timeout: Duration,
    limit: usize,
) -> io::Result<Output> {
    use rustix::{
        fs::{OFlags, fcntl_setfl},
        process::{Pid, Signal, kill_process_group},
    };
    let mut file = tempfile::tempfile()?;
    file.write_all(bytes)?;
    file.rewind()?;
    let mut child = cmd
        .process_group(0)
        .stdin(file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let mut result = Output {
        code: 124,
        stdout: vec![],
        stderr: vec![],
    };
    let start = Instant::now();
    let status = (|| -> io::Result<_> {
        fcntl_setfl(&out, OFlags::NONBLOCK)?;
        fcntl_setfl(&err, OFlags::NONBLOCK)?;
        let mut buf = [0; 8192];
        loop {
            let mut closed = 0;
            let mut progress = false;
            for (pipe, data) in [
                (&mut out as &mut dyn Read, &mut result.stdout),
                (&mut err, &mut result.stderr),
            ] {
                match pipe.read(&mut buf) {
                    Ok(0) => closed += 1,
                    Ok(n) if n > limit - data.len() => {
                        return Err(io::ErrorKind::FileTooLarge.into());
                    }
                    Ok(n) => {
                        data.extend_from_slice(&buf[..n]);
                        progress = true;
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) => {}
                    Err(e) => return Err(e),
                }
            }
            if closed == 2
                && let Some(status) = child.try_wait()?
            {
                return Ok(status);
            }
            if start.elapsed() >= timeout {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if !progress {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    })();
    if status.is_err() {
        if kill_process_group(Pid::from_child(&child), Signal::KILL).is_err() {
            let _ = child.kill();
        }
        child.wait()?;
    }
    result.code = status?.code().unwrap_or(1);
    Ok(result)
}

pub fn request(
    host: &str,
    operation: Operation,
    payload: Value,
    mutating: bool,
) -> Result<Value, String> {
    let home = std::env::var_os("HOME").ok_or("missing HOME")?;
    exchange(
        route(Path::new(&home), host)?.arg(".local/bin/slop remote-stdio"),
        operation,
        payload,
        mutating,
    )
}

fn exchange(
    cmd: &mut Command,
    op: Operation,
    payload: Value,
    mutating: bool,
) -> Result<Value, String> {
    let mut nonce = [0u8; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut nonce))
        .map_err(|_| "request id unavailable")?;
    let id = format!("{:032x}", u128::from_be_bytes(nonce));
    let bytes = format!(
        "{}\n",
        json!({"v":1,"request_id":id,"op":op,"payload":payload})
    );
    Request::read(bytes.as_bytes()).map_err(|_| "invalid remote request")?;
    let timeout = if op == Operation::Preflight {
        PREFLIGHT_SECONDS
    } else {
        300
    };
    let lost = if mutating {
        "uncertain_mutation"
    } else {
        "remote unreachable"
    };
    let out = input(
        cmd,
        bytes.as_bytes(),
        Duration::from_secs(timeout),
        op.limit() * 2,
    )
    .map_err(|_| lost)?;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Response {
        v: u8,
        request_id: String,
        ok: bool,
        exit_code: u8,
        // A null result is malformed, so it cannot pass as an absent one.
        #[serde(default, deserialize_with = "present")]
        result: Option<Value>,
        error: Option<String>,
    }
    fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
        match <Value as serde::Deserialize>::deserialize(d)? {
            Value::Null => Err(serde::de::Error::custom("null result")),
            v => Ok(Some(v)),
        }
    }
    if out.stdout.last() != Some(&b'\n') {
        return Err(lost.into());
    }
    let r: Response = serde_json::from_slice(&out.stdout).map_err(|_| lost)?;
    if r.v != 1
        || r.request_id != id
        || out.code != i32::from(r.exit_code)
        || r.ok != (r.exit_code == 0)
    {
        return Err(lost.into());
    }
    let launch =
        op == Operation::Launch || (op == Operation::Slots && payload.get("options").is_some());
    match (r.exit_code, r.result, r.error.as_deref()) {
        (0, Some(value), None) if value.to_string().len() <= op.limit() => Ok(value),
        (78, None, Some("unavailable")) if op == Operation::Launch => Err(
            "remote launch unavailable: check enabled features and required client tools".into(),
        ),
        (78, None, Some("unavailable")) => Err("remote unavailable".into()),
        (69, None, Some(_)) if op == Operation::Preflight => Err("remote unreachable".into()),
        (1, None, Some("workspace_exists")) if launch => {
            Err("remote launch refused: inspect the existing workspace before redispatch".into())
        }
        (1, None, Some("issue_already_claimed")) if launch => Err(format!(
            "remote launch refused: {}",
            crate::claims::ALREADY_CLAIMED
        )),
        // Escaping keeps remote text from driving or spoofing the local terminal.
        (1, None, Some(reason))
            if launch && (reason.starts_with(REFUSED) || reason.starts_with(PARTIAL)) =>
        {
            Err(format!(
                "{}{}",
                if reason.starts_with(PARTIAL) {
                    ""
                } else {
                    "remote launch refused: "
                },
                crate::repository::sanitize(reason.strip_prefix(REFUSED).unwrap_or(reason))
            ))
        }
        (
            1,
            None,
            Some(reason @ ("invalid_request" | "payload_too_large" | "unknown_operation")),
        ) => Err(format!("remote request refused: {reason}")),
        _ => Err(lost.into()),
    }
}

pub(crate) mod server;

/// Both hosts then start the same fresh tool, whatever default an older release has.
fn fix_fresh_tool(options: &mut crate::launch::Options) {
    if !options.has("tool") && !options.reuse() {
        let tool = crate::launch::DEFAULT_TOOL.into();
        options.flags.insert("tool".into(), vec![tool]);
    }
}

/// A reuse without --tool runs the workspace's saved tool, which only the remote host knows.
fn confirms_tool(options: &crate::launch::Options, tool: &Value) -> bool {
    match options.get("tool") {
        Some(expected) => tool == expected,
        None => tool.as_str().is_some_and(crate::launch::supported),
    }
}

pub(crate) fn launch(mut options: crate::launch::Options) -> crate::api::ResultData {
    use crate::{launch::watch, workspace};
    use slop_core::api::hosts;
    let host = options.flags.remove("host").unwrap().remove(0);
    fix_fresh_tool(&mut options);
    let mut manager = None;
    let mut owner = None;
    let mut named = None;
    let mut transfer = false;
    if let Some(run) = options.get("managed-by") {
        let local = workspace::home().map_err(|e| (1, e))?.config();
        let own = hosts::own(&local.join("host")).map_err(|_| (1, "missing sender host".into()))?;
        if own == host {
            return Err((2, "remote host equals local host".into()));
        }
        let run = watch::local_form(run, &own);
        let found = match watch::owner(run) {
            Err(_) if options.has("redispatch") => watch::caller(),
            found => found,
        }
        .map_err(|e| (1, e))?;
        let caller = found["run"].as_str().unwrap_or(run);
        manager = Some(format!("{own}:{caller}"));
        transfer = caller != run;
        named = Some(if caller == run {
            run.to_owned()
        } else {
            watch::registered(run).map_err(|e| (1, e))?;
            // The worker's host needs the host of the new manager.
            match run.starts_with("bot:") {
                true => format!("{own}:{run}"),
                false => run.to_owned(),
            }
        });
        owner = Some(found);
    }
    let _guard =
        crate::node::guard(&options.plot, options.get("managed-by")).map_err(|e| (1, e))?;
    let remote_binary = options.flags.remove("remote-binary");
    let binary = remote_binary
        .as_ref()
        .map_or(".local/bin/slop", |paths| paths[0].as_str());
    let home = std::env::var_os("HOME").ok_or((1, "missing HOME".into()))?;
    let mut peer = route(Path::new(&home), &host).map_err(|e| (69, e))?;
    peer.arg(format!("{binary} remote-stdio"));
    let status = exchange(&mut peer, Operation::Preflight, json!({"host":host}), false)
        .map_err(|e| (if e == "remote unavailable" { 78 } else { 69 }, e))?;
    if status["host"] != host || status["ready"] != true {
        return Err((69, "invalid remote identity".into()));
    }
    let input = options.remote_input().map_err(|e| (2, e))?;
    let op = if options.slot {
        Operation::Slots
    } else {
        Operation::Launch
    };
    let mut sent = options.clone();
    if let Some(named) = named {
        sent.flags.insert("managed-by".into(), vec![named]);
    }
    let frame = json!({"host":host,"options":sent,"input":input,"manager":manager});
    let result = exchange(&mut peer, op, frame, !options.has("preflight")).map_err(|e| {
        if let Some(owner) = owner
            .as_ref()
            .filter(|_| transfer && e.starts_with(PARTIAL))
        {
            watch::keep(owner, &host, &options.name, options.tool());
        }
        if e.starts_with(PARTIAL)
            && let Some((body, phase)) = crate::clients::strip_retry_marker(&e)
        {
            let clean = body.split("; retry:").next().unwrap_or(body);
            let retry = crate::clients::retry_command(
                &options,
                None,
                phase,
                Some(&host),
                remote_binary.as_ref().map(|paths| paths[0].as_str()),
            );
            return (1, format!("{clean}; retry: {retry}"));
        }
        (1, e)
    })?;
    if !options.has("preflight") && !options.has("reload") {
        let path = result["workspace"]
            .as_str()
            .map(Path::new)
            .filter(|p| p.is_absolute() && p.file_name() == Some(options.name.as_ref()))
            .ok_or((1, "uncertain_mutation".into()))?;
        if result["confirmed"] != true
            || result["task"] != options.name
            || !confirms_tool(&options, &result["tool"])
        {
            return Err((1, "uncertain_mutation".into()));
        }
        if let Some(owner) = owner {
            watch::enroll(
                &owner,
                &host,
                path,
                result["orca_session"]
                    .as_str()
                    .ok_or((1, "missing remote session".into()))?,
            )
            .map_err(|e| {
                let retry = crate::clients::retry_command(
                    &options,
                    None,
                    crate::clients::RetryPhase::Confirm,
                    Some(&host),
                    remote_binary.as_ref().map(|paths| paths[0].as_str()),
                );
                (
                    1,
                    format!("worker launched, watch failed: {e}; retry: {retry}"),
                )
            })?;
        }
    }
    Ok((0, result))
}
