use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["slot", "up"],
        flags: &[("slot", 1)],
    },
    Command {
        path: &["slot", "down"],
        flags: &[("slot", 1), ("force", 0), ("host", 1)],
    },
    Command {
        path: &["slot", "status"],
        flags: &[("host", 1)],
    },
];

use crate::{
    clients,
    launch::{Options, pin},
    plots, repository,
    workspace::{absent, hash, unlinked},
};
use rustix::{
    fd::OwnedFd,
    io::{Errno, FdFlags, fcntl_setfd},
    net::{self, AddressFamily, SocketType},
};
use slop_core::api::{process, state};
use slop_spine::gate;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command as Process,
    time::{Duration, Instant},
};
use toml::Value;

type Row = BTreeMap<String, String>;
const FILE: &str = ".slot.env";
const PREPARED: &str = "prepared.json";
const COMPOSE_FIX: &str = "Inspect the slot with docker compose ps --all.";
// Matches slop_spine::ship::output's 90-second command budget (no fixed 60 s wait cap).
const COMPOSE_WAIT_TIMEOUT: Duration = Duration::from_secs(90);
// Per output stream. Many leftover one-off containers make `ps` long.
const COMPOSE_OUTPUT_LIMIT: usize = 1024 * 1024;
const COMPOSE_POLL_INTERVAL: Duration = Duration::from_millis(250);
fn max(t: &Value) -> i64 {
    t.get("max").and_then(Value::as_integer).unwrap_or(6)
}
fn ports(t: &Value, n: i64) -> BTreeMap<String, i64> {
    t["ports"]
        .as_table()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_integer().unwrap() + n))
        .collect()
}

fn number(text: &str) -> bool {
    text.parse::<u8>()
        .is_ok_and(|n| (1..=99).contains(&n) && text == n.to_string())
}

fn read(path: &Path) -> Result<BTreeMap<String, String>, String> {
    if absent(path) {
        return Err(format!("missing {FILE}"));
    }
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 65536)
        || path.canonicalize().ok().as_deref() != Some(path)
    {
        return Err("unsafe allocation".into());
    }
    let mut row = BTreeMap::new();
    for line in fs::read_to_string(path).map_err(|e| e.to_string())?.lines() {
        let (key, value) = line.split_once('=').ok_or("malformed allocation")?;
        if row.insert(key.to_string(), value.to_string()).is_some() {
            return Err("duplicate slot field".into());
        }
    }
    if !["SLOT_TARGET", "SLOT_NAME"]
        .iter()
        .all(|k| row.get(*k).is_some_and(|s| plots::name(s)))
        || !row.get("SLOT").is_some_and(|s| number(s))
    {
        return Err("invalid slot identity".into());
    }
    Ok(row)
}

fn live(repo: &Path) -> Result<Vec<BTreeMap<String, String>>, String> {
    let dir = repo.join(".worktrees");
    if dir.is_symlink() {
        return Err("unsafe worktrees directory".into());
    }
    let mut rows = Vec::new();
    if dir.try_exists().map_err(|e| e.to_string())? {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_symlink() {
                return Err("unsafe slot workspace".into());
            }
            if !kind.is_dir() {
                continue;
            }
            let ws = entry.path();
            let file = ws.join(FILE);
            if file.is_symlink() || file.try_exists().map_err(|e| e.to_string())? {
                let row = read(&file)?;
                if ws.file_name().unwrap() != row["SLOT_NAME"].as_str() {
                    return Err("wrong slot owner".into());
                }
                rows.push(row);
            }
        }
    }
    rows.sort_by(|a, b| a["SLOT_NAME"].cmp(&b["SLOT_NAME"]));
    Ok(rows)
}

fn label(row: &Row) -> String {
    format!(
        "{} slot {}: {}",
        row["SLOT_TARGET"], row["SLOT"], row["SLOT_NAME"]
    )
}

/// The command that releases a slot, also after a removal that stopped halfway.
pub(crate) fn command(repo: &Path, plot: &str, name: &str, n: &str, force: bool) -> String {
    let repo = clients::quote(&repository::sanitize(&repo.to_string_lossy()));
    let force = if force { " --force" } else { "" };
    format!("ikarus slot down {repo} {plot} {name} --slot {n}{force}")
}

/// Slots of this repository that only the state folder still holds, with their release command.
/// The state folder serves every repository, so a slot counts only when its worktree path is in use
/// here or a launch reference names it.
pub(crate) fn leftovers(repo: &Path, held: &[Row]) -> Result<Vec<(Row, String)>, String> {
    // Without an installed checkout or a first allocation there is no state folder to read.
    let Some(entries) = data_root().ok().and_then(|dir| fs::read_dir(dir).ok()) else {
        return Ok(vec![]);
    };
    let mut rows = Vec::new();
    for entry in entries {
        // Another repository can own an unreadable record. `slot up` names it when it blocks a number.
        let path = entry.map_err(|e| e.to_string())?.path();
        let Ok(row) = read(&path.join(FILE)) else {
            continue;
        };
        let (plot, n, name) = (&row["SLOT_TARGET"], &row["SLOT"], &row["SLOT_NAME"]);
        let ws = repo.join(".worktrees").join(name);
        if path.file_name().and_then(|v| v.to_str()) != Some(&format!("{plot}-slot{n}"))
            || held
                .iter()
                .any(|r| r["SLOT_TARGET"] == *plot && r["SLOT"] == *n && r["SLOT_NAME"] == *name)
            || absent(&ws) && !pin::launched(&ws, None)?
            || down::foreign(&row, &ws)?
        {
            continue;
        }
        // Without Git's link the release always needs `--force`, so that line also says what can be lost.
        let force = !absent(&ws) && unlinked(&ws);
        let line = format!(
            "{} leftover, {}release with: {}",
            label(&row),
            if force {
                "its folder lost Git's link and can hold unsaved work, inspect it first, then "
            } else {
                ""
            },
            command(repo, plot, name, n, force)
        );
        rows.push((row, line));
    }
    rows.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(rows)
}

/// Refuses while a slot of this workspace is left over. The launch reference is the last proof of its
/// owner, so it stays until the slot is free.
pub(crate) fn settled(repo: &Path, ws: &Path) -> Result<(), String> {
    let name = ws.file_name().and_then(|v| v.to_str());
    match leftovers(repo, &[])?
        .into_iter()
        .find(|(row, _)| Some(row["SLOT_NAME"].as_str()) == name)
    {
        Some((_, line)) => Err(line),
        None => Ok(()),
    }
}

/// Names each slot number that a new allocation cannot use.
fn taken(
    repo: &Path,
    plot: &str,
    wanted: Option<&str>,
    max: i64,
    dir: &Path,
    held: &[Row],
) -> Result<Vec<String>, String> {
    let left = leftovers(repo, held)?;
    let mut rows = Vec::new();
    for n in (1..=max).map(|n| n.to_string()) {
        if wanted.is_some_and(|w| w != n) {
            continue;
        }
        let data = dir.join(format!("{plot}-slot{n}"));
        let mine = |r: &Row| r["SLOT_TARGET"] == plot && r["SLOT"] == n;
        if let Some(row) = held.iter().find(|r| mine(r)) {
            rows.push(format!("{} live", label(row)));
        } else if let Some((_, line)) = left.iter().find(|(r, _)| mine(r)) {
            rows.push(line.clone());
        } else if !absent(&data) {
            rows.push(match read(&data.join(FILE)) {
                Ok(row) => format!("{} has no launch record in this checkout", label(&row)),
                Err(e) => format!("{plot} slot {n}: {e} in {}", data.display()),
            });
        }
    }
    Ok(rows)
}

pub(crate) fn status(args: &[&str], render: crate::api::Renderer) -> Result<String, String> {
    if let [repo] = args {
        // Launch references hold absolute paths.
        let repo = &Path::new(repo)
            .canonicalize()
            .map_err(|_| "invalid slot checkout")?;
        let held = live(repo)?;
        let mut rows: Vec<_> = held.iter().map(label).collect();
        rows.extend(leftovers(repo, &held)?.into_iter().map(|(_, line)| line));
        return Ok(rows.join("\n"));
    }
    if !args.is_empty() {
        return Err("expected at most one repository".into());
    }
    let mut out = Vec::new();
    let mut shared: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for (key, t) in plots::load(&plots::inspection_root(render)?)? {
        if !t.contains_key("target") {
            continue;
        }
        let Some(slots) = t.get("slots") else {
            out.push(format!("{key}: no repository"));
            continue;
        };
        if slots.get("none").is_some() {
            out.push(format!("{key}: none"));
            continue;
        }
        let suffix = slots
            .get("compose")
            .and_then(Value::as_str)
            .map(|s| format!(", compose {s}"))
            .unwrap_or_default();
        out.push(format!("{key}: {} slots{suffix}", max(slots)));
        for n in 1..=max(slots) {
            let mut line = format!("  slot {n}:");
            for (var, port) in ports(slots, n) {
                line.push_str(&format!(" {var}={port}"));
                shared
                    .entry(port)
                    .or_default()
                    .push(format!("{key} slot {n}"));
            }
            out.push(line);
        }
    }
    for (port, workers) in shared {
        if workers.len() > 1 {
            out.push(format!("shared {port} {}", workers.join(" ")));
        }
    }
    Ok(out.join("\n"))
}

fn data_root() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("SLOT_STATE_DIR").filter(|s| !s.is_empty()) {
        return Ok(dir.into());
    }
    let home = std::env::var_os("HOME").ok_or("missing home")?;
    let checkout = Path::new(&home).join(".slopmeister/checkout");
    Ok(checkout
        .canonicalize()
        .map_err(|_| "missing installed checkout")?
        .join("tmp/slots"))
}

fn write(path: &Path, env: &BTreeMap<String, String>) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| e.to_string())?;
    for (key, value) in env {
        writeln!(file, "{key}={value}").map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub struct Allocation {
    pub env: BTreeMap<String, String>,
    pub data: PathBuf,
}

fn bind_port(port: u16) -> rustix::io::Result<(OwnedFd, Option<OwnedFd>)> {
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6};

    // TcpListener enables address reuse. On macOS a wildcard bind can then
    // succeed over an existing loopback listener. Bind without reuse or listening.
    let socket = |family| -> rustix::io::Result<_> {
        let fd = net::socket(family, SocketType::STREAM, None)?;
        fcntl_setfd(&fd, FdFlags::CLOEXEC)?;
        Ok(fd)
    };
    let v4 = socket(AddressFamily::INET)?;
    net::bind(&v4, &SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port))?;
    let v6 = socket(AddressFamily::INET6).and_then(|fd| {
        net::sockopt::set_ipv6_v6only(&fd, true)?;
        net::bind(&fd, &SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, port, 0, 0))?;
        Ok(fd)
    });
    match v6 {
        Ok(fd) => Ok((v4, Some(fd))),
        Err(Errno::AFNOSUPPORT | Errno::PROTONOSUPPORT | Errno::ADDRNOTAVAIL) => Ok((v4, None)),
        Err(e) => Err(e),
    }
}

pub fn reserve(
    root: &Path,
    target: &str,
    name: &str,
    wanted: Option<&str>,
    decl: &toml::Table,
) -> Result<Allocation, String> {
    if !plots::name(name) || !name.starts_with(&format!("{target}-")) {
        return Err("invalid slot name".into());
    }
    let t = decl
        .get("slots")
        .filter(|v| v.get("none").is_none())
        .ok_or("no slot resources")?;
    let dir = data_root()?;
    let held = live(root)?;
    let mut candidates = (1..=max(t)).filter(|n| {
        wanted.is_none_or(|s| s == n.to_string())
            && !held
                .iter()
                .any(|r| r["SLOT_TARGET"] == target && r["SLOT"] == n.to_string())
            && dir
                .join(format!("{target}-slot{n}"))
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    });
    let mut blocked = Vec::new();
    // Hold both address families until the allocation is claimed.
    let mut sockets = Vec::new();
    let n = 'candidate: loop {
        let Some(n) = candidates.next() else {
            blocked.extend(taken(root, target, wanted, max(t), &dir, &held)?);
            return Err(if blocked.is_empty() {
                "slot out of range".into()
            } else {
                blocked.join(", ")
            });
        };
        for port in ports(t, n).into_values() {
            match bind_port(port as u16) {
                Ok(pair) => sockets.push(pair),
                Err(Errno::ADDRINUSE) if wanted.is_none() => {
                    blocked.push(format!("port {port} unavailable"));
                    sockets.clear();
                    continue 'candidate;
                }
                Err(_) => return Err(format!("port {port} unavailable")),
            }
        }
        break n;
    };
    let project = format!("{target}-slot{n}");
    let data = dir.join(&project);
    if !data.is_absolute()
        || data
            .to_str()
            .is_none_or(|s| s.chars().any(char::is_control))
    {
        return Err("invalid slot state path".into());
    }
    if let Some(relative) = t.get("compose").and_then(Value::as_str) {
        check_compose(root, relative)?;
        for kind in ["container", "network", "volume"] {
            let output = slop_spine::ship::output(Process::new("docker").args([
                kind,
                "ls",
                "--quiet",
                "--filter",
                &format!("label=com.docker.compose.project={project}"),
            ]))?;
            if !output.is_empty() {
                return Err("existing compose project".into());
            }
        }
    }
    let workspace = root.join(".worktrees").join(name);
    let env = environment(t, n, target, &workspace, &data);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| e.to_string())?;
    if dir.canonicalize().map_err(|e| e.to_string())? != dir {
        return Err("unsafe slot state directory".into());
    }
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&data)
        .map_err(|_| "slot already reserved")?;
    write(&data.join(FILE), &env)?;
    Ok(Allocation { env, data })
}

fn environment(
    t: &Value,
    n: i64,
    target: &str,
    workspace: &Path,
    data: &Path,
) -> BTreeMap<String, String> {
    let name = workspace.file_name().unwrap().to_string_lossy();
    let project = format!("{target}-slot{n}");
    let mut env = BTreeMap::from([
        ("SLOT".into(), n.to_string()),
        ("SLOT_TARGET".into(), target.into()),
        ("SLOT_NAME".into(), name.into()),
        ("SLOT_PROJECT".into(), project),
        ("SLOT_DATA".into(), data.display().to_string()),
    ]);
    for (k, v) in ports(t, n) {
        env.insert(k, v.to_string());
    }
    if let Some(relative) = t.get("compose").and_then(Value::as_str) {
        env.insert(
            "SLOT_COMPOSE".into(),
            workspace.join(relative).display().to_string(),
        );
    }
    env
}

pub(crate) fn recover(
    repo: Option<&Path>,
    ws: &Path,
    o: &Options,
    plot: &toml::Table,
    pending: bool,
) -> Result<(), String> {
    let repo = repo.ok_or("missing slot checkout")?;
    let slot = owned(repo, ws, &o.plot, o.get("slot"), false)?;
    let setup = slot.pending(repo, ws, o, plot)?;
    if setup.is_some() != pending {
        return Err("slot preparation changed during redispatch".into());
    }
    if let Some(t) = setup {
        slot.setup(ws, t)?;
    }
    Ok(())
}

// The allocation already covers ports and Compose. A higher slot limit is harmless.
fn setup_hash(t: &Value) -> String {
    hash(
        t.get("setup")
            .map(Value::to_string)
            .unwrap_or_default()
            .as_bytes(),
    )
}

impl Allocation {
    pub(crate) fn pending<'a>(
        &self,
        repo: &Path,
        ws: &Path,
        o: &Options,
        plot: &'a toml::Table,
    ) -> Result<Option<&'a Value>, String> {
        let t = plot
            .get("slots")
            .filter(|v| v.get("ports").is_some())
            .ok_or("missing slot resources")?;
        let n = self.env["SLOT"]
            .parse::<i64>()
            .map_err(|_| "invalid slot number")?;
        if n > max(t) || self.env != environment(t, n, &o.plot, ws, &self.data) {
            return Err("slot allocation differs from declaration".into());
        }
        let marker = self.data.join(PREPARED);
        match state::load::<(bool, String)>(&marker) {
            // Setup never repeats once complete, so its declaration no longer matters.
            Ok((true, _)) => return Ok(None),
            Ok((_, setup)) if setup != setup_hash(t) => {
                return Err("slot declaration changed, restore it before redispatch".into());
            }
            Ok((false, _)) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !marker.is_symlink() => {
                // Older slots have no record. Never repeat a possibly destructive hook implicitly.
                if t.get("setup").is_none() && t.get("compose").is_none() {
                    return Ok(None);
                }
                if !o.slot {
                    return Err(format!(
                        "slot preparation unknown. To repeat setup, use ikarus slot up {} {} {} --redispatch with the same kickoff and options",
                        clients::quote(&repo.to_string_lossy()),
                        o.plot,
                        o.name
                    ));
                }
            }
            Err(e) => return Err(format!("invalid slot preparation record: {e}")),
        }
        Ok(Some(t))
    }
}

fn check_compose(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = root
        .join(relative)
        .canonicalize()
        .map_err(|_| "missing compose file")?;
    if !path.starts_with(root) || !path.is_file() {
        return Err("unsafe compose file".into());
    }
    Ok(path)
}

#[derive(Debug, PartialEq, Eq)]
enum ComposeStatus {
    Ready,
    Pending(String),
    Failed(String),
}

fn sanitize_service(name: &str) -> &str {
    if !name.is_empty()
        && name.len() <= 80
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        name
    } else {
        "unknown"
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ComposeService {
    name: String,
    zero_replicas: bool,
}

fn parse_compose_services(raw: &str) -> Result<Vec<ComposeService>, String> {
    let doc: serde_json::Value = serde_json::from_str(raw).map_err(|_| COMPOSE_FIX.to_string())?;
    let Some(map) = doc.get("services").and_then(serde_json::Value::as_object) else {
        return Err(format!("No Compose services. {COMPOSE_FIX}"));
    };
    if map.is_empty() {
        return Err(format!("No Compose services. {COMPOSE_FIX}"));
    }
    Ok(map
        .iter()
        .map(|(name, cfg)| {
            let deploy_zero = cfg
                .get("deploy")
                .and_then(|d| d.get("replicas"))
                .and_then(serde_json::Value::as_u64)
                == Some(0);
            let scale_zero = cfg.get("scale").and_then(serde_json::Value::as_u64) == Some(0);
            ComposeService {
                name: name.clone(),
                zero_replicas: deploy_zero || scale_zero,
            }
        })
        .collect())
}

fn parse_compose_ps(raw: &str) -> Result<Vec<serde_json::Value>, String> {
    let mut states = Vec::new();
    for row in serde_json::Deserializer::from_str(raw).into_iter::<serde_json::Value>() {
        match row.map_err(|_| COMPOSE_FIX.to_string())? {
            serde_json::Value::Array(items) => states.extend(items),
            item => states.push(item),
        }
    }
    Ok(states)
}

fn is_oneoff(state: &serde_json::Value) -> bool {
    match &state["Labels"] {
        serde_json::Value::String(labels) => {
            let mut saw_true = false;
            for pair in labels.split(',') {
                let trimmed = pair.trim();
                // Fail closed: any explicit oneoff=False means this container belongs to `compose up`.
                if trimmed.eq_ignore_ascii_case("com.docker.compose.oneoff=false") {
                    return false;
                }
                if trimmed.eq_ignore_ascii_case("com.docker.compose.oneoff=true") {
                    saw_true = true;
                }
            }
            saw_true
        }
        serde_json::Value::Object(map) => map.get("com.docker.compose.oneoff").is_some_and(|v| {
            v.as_bool() == Some(true) || v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("true"))
        }),
        _ => false,
    }
}

fn classify_compose(services: &[ComposeService], states: &[serde_json::Value]) -> ComposeStatus {
    let mut pending: Option<String> = None;
    for service in services {
        if service.zero_replicas {
            continue;
        }
        let id = sanitize_service(&service.name);
        let mut saw_any = false;
        for v in states
            .iter()
            .filter(|v| v["Service"] == service.name.as_str() && !is_oneoff(v))
        {
            saw_any = true;
            match v["State"].as_str() {
                Some("running") => match &v["Health"] {
                    serde_json::Value::Null => {}
                    serde_json::Value::String(h) if h.is_empty() || h == "healthy" => {}
                    serde_json::Value::String(h) if h == "starting" => {
                        pending.get_or_insert_with(|| id.to_string());
                    }
                    _ => {
                        return ComposeStatus::Failed(format!(
                            "Compose service {id} unhealthy. {COMPOSE_FIX}"
                        ));
                    }
                },
                Some("exited") => match v["ExitCode"].as_i64() {
                    Some(0) => {}
                    Some(code) => {
                        return ComposeStatus::Failed(format!(
                            "Compose service {id} exited {code}. {COMPOSE_FIX}"
                        ));
                    }
                    None => {
                        return ComposeStatus::Failed(format!(
                            "Compose service {id} exited without code 0. {COMPOSE_FIX}"
                        ));
                    }
                },
                Some("dead") => {
                    return ComposeStatus::Failed(format!(
                        "Compose service {id} dead. {COMPOSE_FIX}"
                    ));
                }
                Some("created" | "restarting" | "paused" | "removing") => {
                    pending.get_or_insert_with(|| id.to_string());
                }
                _ => {
                    return ComposeStatus::Failed(format!(
                        "Compose service {id} missing or unhealthy. {COMPOSE_FIX}"
                    ));
                }
            }
        }
        if !saw_any {
            pending.get_or_insert_with(|| id.to_string());
        }
    }
    match pending {
        Some(id) => ComposeStatus::Pending(id),
        None => ComposeStatus::Ready,
    }
}

fn compose_run(
    env: &Path,
    file: &Path,
    project: &str,
    tail: &[&str],
    deadline: Instant,
    call_cap: Duration,
) -> Result<String, String> {
    let docker =
        gate::program("docker").ok_or_else(|| "tool docker missing. Check PATH.".to_string())?;
    let timeout = deadline
        .saturating_duration_since(Instant::now())
        .min(call_cap);
    let timed_out = || format!("docker compose {} timed out. {COMPOSE_FIX}", tail[0]);
    if timeout.is_zero() {
        return Err(timed_out());
    }
    let mut cmd = Process::new(docker);
    cmd.args(["compose", "--env-file"])
        .arg(env)
        .arg("-f")
        .arg(file)
        .args(["-p", project])
        .args(tail);
    let out = process::run(&mut cmd, timeout, COMPOSE_OUTPUT_LIMIT)
        .map_err(|_| format!("docker compose {} failed. {COMPOSE_FIX}", tail[0]))?;
    if out.code == 124 {
        return Err(timed_out());
    }
    if out.code != 0 {
        return Err(format!("docker compose {} failed. {COMPOSE_FIX}", tail[0]));
    }
    String::from_utf8(out.stdout).map_err(|_| COMPOSE_FIX.to_string())
}

fn wait_compose_with<F>(
    services: &[ComposeService],
    deadline: Instant,
    interval: Duration,
    mut fetch_ps: F,
) -> Result<(), String>
where
    F: FnMut(Instant) -> Result<String, String>,
{
    if services.is_empty() {
        return Err(format!("No Compose services. {COMPOSE_FIX}"));
    }
    loop {
        let rows = fetch_ps(deadline)?;
        let states = parse_compose_ps(&rows)?;
        match classify_compose(services, &states) {
            ComposeStatus::Ready => return Ok(()),
            ComposeStatus::Failed(err) => return Err(err),
            ComposeStatus::Pending(id) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(format!(
                        "Compose service {id} not ready before timeout. {COMPOSE_FIX}"
                    ));
                }
                std::thread::sleep(interval.min(remaining));
                if Instant::now() >= deadline {
                    return Err(format!(
                        "Compose service {id} not ready before timeout. {COMPOSE_FIX}"
                    ));
                }
            }
        }
    }
}

impl Allocation {
    pub fn bind(&self, workspace: &Path, t: &Value) -> Result<(), String> {
        if workspace.file_name().and_then(|v| v.to_str()) != Some(self.env["SLOT_NAME"].as_str()) {
            return Err("slot owner mismatch".into());
        }
        write(&workspace.join(FILE), &self.env)?;
        state::save(&self.data.join(PREPARED), &(false, setup_hash(t)))
            .map_err(|e| format!("cannot record pending slot setup: {e}"))
    }

    pub fn setup(&self, workspace: &Path, t: &Value) -> Result<(), String> {
        let marker = self.data.join(PREPARED);
        let declaration = setup_hash(t);
        state::save(&marker, &(false, &declaration))
            .map_err(|e| format!("cannot record pending slot setup: {e}"))?;
        if let Some(relative) = t.get("compose").and_then(Value::as_str) {
            let path = check_compose(workspace, relative)?;
            let env = self.data.join(FILE);
            let project = &self.env["SLOT_PROJECT"];
            let deadline = Instant::now() + COMPOSE_WAIT_TIMEOUT;
            compose_run(
                &env,
                &path,
                project,
                &["up", "-d"],
                deadline,
                COMPOSE_WAIT_TIMEOUT,
            )?;
            let services = parse_compose_services(&compose_run(
                &env,
                &path,
                project,
                &["config", "--format", "json"],
                deadline,
                Duration::from_secs(5),
            )?)?;
            wait_compose_with(&services, deadline, COMPOSE_POLL_INTERVAL, |limit| {
                compose_run(
                    &env,
                    &path,
                    project,
                    &["ps", "--all", "--format", "json"],
                    limit,
                    Duration::from_secs(5),
                )
            })?;
        }
        if let Some(args) = t.get("setup").and_then(Value::as_array) {
            let mut words = args.iter().map(|v| v.as_str().unwrap());
            let tool = words.next().unwrap();
            let mut cmd = Process::new(tool);
            cmd.args(words)
                .env_remove("SLOPMEISTER_SLOT_PHASE")
                .envs(&self.env)
                .current_dir(workspace);
            let result =
                slop_core::api::process::run(&mut cmd, Duration::from_secs(900), 1024 * 1024)
                    .map_err(|e| format!("slot setup {tool} failed: {e}"))?;
            if result.code != 0 {
                let log = self.data.join("setup.log");
                let failure = format!("slot setup exited {} ({tool})", result.code);
                let mut output = result.stderr;
                output.extend(result.stdout);
                clients::write(&log, &String::from_utf8_lossy(&output), 0o600)
                    .map_err(|e| format!("{failure}, cannot save setup log: {e}"))?;
                return Err(format!("{failure}, see {}", log.display()));
            }
        }
        state::save(&marker, &(true, declaration))
            .map_err(|e| format!("cannot record completed slot setup: {e}"))
    }
}

#[test]
fn slot_port_excludes_loopback_on_both_families() {
    use std::net::{SocketAddr, TcpListener};
    for (ip, family) in [
        ("127.0.0.1", AddressFamily::INET),
        ("::1", AddressFamily::INET6),
    ] {
        let listener = match TcpListener::bind((ip, 0)) {
            Err(_) if ip == "::1" => continue,
            result => result.unwrap(),
        };
        let mut addr = listener.local_addr().unwrap();
        assert_eq!(
            bind_port(addr.port()).unwrap_err(),
            Errno::ADDRINUSE,
            "{addr}"
        );
        drop(listener);

        // A released port can be taken immediately. Port zero picks one per family.
        let (v4, v6) = bind_port(0).unwrap();
        let held = if addr.is_ipv4() { v4 } else { v6.unwrap() };
        if addr.is_ipv6() {
            assert!(net::sockopt::ipv6_v6only(&held).unwrap());
        }
        assert!(!net::sockopt::socket_reuseaddr(&held).unwrap());
        assert!(!net::sockopt::socket_reuseport(&held).unwrap());
        let bound = SocketAddr::try_from(net::getsockname(&held).unwrap()).unwrap();
        addr.set_port(bound.port());
        let probe = net::socket(family, SocketType::STREAM, None).unwrap();
        assert_eq!(net::bind(&probe, &addr), Err(Errno::ADDRINUSE), "{addr}");
        drop(held);
        addr.set_port(0);
        net::bind(&probe, &addr).unwrap();
    }
}

#[test]
fn allocation_is_sorted_and_duplicate_writes_preserve_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().canonicalize().unwrap().join(FILE);
    let env = BTreeMap::from([
        ("SLOT".into(), "2".into()),
        ("SLOT_TARGET".into(), "demo".into()),
        ("SLOT_NAME".into(), "demo-test".into()),
    ]);
    write(&file, &env).unwrap();
    assert!(write(&file, &BTreeMap::new()).is_err());
    assert_eq!(read(&file).unwrap(), env);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "SLOT=2\nSLOT_NAME=demo-test\nSLOT_TARGET=demo\n"
    );
}

#[test]
fn live_skips_non_directories_and_rejects_symlinks() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    let worktrees = repo.join(".worktrees");
    let valid = worktrees.join("demo-one");
    fs::create_dir_all(&valid).unwrap();
    let env = BTreeMap::from([
        ("SLOT".into(), "1".into()),
        ("SLOT_TARGET".into(), "demo".into()),
        ("SLOT_NAME".into(), "demo-one".into()),
    ]);
    write(&valid.join(FILE), &env).unwrap();
    fs::write(worktrees.join(".DS_Store"), "stray").unwrap();

    assert_eq!(live(&repo).unwrap(), vec![env]);

    let target = repo.join("external");
    fs::create_dir_all(&target).unwrap();
    let linked_env = BTreeMap::from([
        ("SLOT".into(), "2".into()),
        ("SLOT_TARGET".into(), "demo".into()),
        ("SLOT_NAME".into(), "demo-link".into()),
    ]);
    write(&target.join(FILE), &linked_env).unwrap();
    symlink(&target, worktrees.join("demo-link")).unwrap();

    assert_eq!(live(&repo).unwrap_err(), "unsafe slot workspace");
}

#[test]
fn compose_wait_accepts_one_shot_zero_and_rejects_failures() {
    let service = |name: &str| ComposeService {
        name: name.into(),
        zero_replicas: false,
    };
    let services = parse_compose_services(
        r#"{"services":{"db":{},"init":{},"opt_deploy":{"deploy":{"replicas":0}},"opt_scale":{"scale":0}}}"#,
    )
    .unwrap();
    assert_eq!(
        services,
        vec![
            ComposeService {
                name: "db".into(),
                zero_replicas: false,
            },
            ComposeService {
                name: "init".into(),
                zero_replicas: false,
            },
            ComposeService {
                name: "opt_deploy".into(),
                zero_replicas: true,
            },
            ComposeService {
                name: "opt_scale".into(),
                zero_replicas: true,
            },
        ]
    );
    assert!(parse_compose_services(r#"{"services":{}}"#).is_err());
    assert!(parse_compose_services("not json").is_err());

    // Starting -> healthy while one-shot service has already exited 0, zero-replica services have no
    // containers, and a failed manual `docker compose run` one-off container is left behind.
    let mut polls = 0;
    wait_compose_with(
        &services,
        Instant::now() + Duration::from_secs(2),
        Duration::from_millis(1),
        |_| {
            polls += 1;
            if polls == 1 {
                Ok(concat!(
                    r#"{"Service":"db","State":"running","Health":"starting","Labels":"com.docker.compose.oneoff=False"}"#,
                    "\n",
                    r#"{"Service":"init","State":"exited","ExitCode":0,"Labels":"com.docker.compose.oneoff=False"}"#,
                    "\n",
                    r#"{"Service":"db","State":"exited","ExitCode":1,"Labels":"com.docker.compose.project=s1,com.docker.compose.oneoff=True"}"#,
                )
                .into())
            } else {
                Ok(concat!(
                    r#"{"Service":"db","State":"running","Health":"healthy","Labels":"com.docker.compose.oneoff=False"}"#,
                    "\n",
                    r#"{"Service":"init","State":"exited","ExitCode":0,"Labels":"com.docker.compose.oneoff=False"}"#,
                    "\n",
                    r#"{"Service":"db","State":"exited","ExitCode":1,"Labels":"com.docker.compose.project=s1,com.docker.compose.oneoff=True"}"#,
                )
                .into())
            }
        },
    )
    .unwrap();
    assert_eq!(polls, 2);

    // One-off `compose run` container alone does not satisfy a replicated service,
    // whether Labels is a comma-separated string with other commas or a JSON object.
    assert_eq!(
        classify_compose(
            &[service("db")],
            &parse_compose_ps(
                concat!(
                    r#"[{"Service":"db","State":"exited","ExitCode":0,"Labels":"description=a, b,com.docker.compose.oneoff=True"},"#,
                    r#"{"Service":"db","State":"exited","ExitCode":1,"Labels":{"com.docker.compose.oneoff":true}}]"#,
                ),
            )
            .unwrap(),
        ),
        ComposeStatus::Pending("db".into())
    );

    // Replicated service with explicit replicas: 1 and no container stays pending, while zero-replica passes.
    let mixed = parse_compose_services(
        r#"{"services":{"required":{"deploy":{"replicas":1}},"disabled":{"deploy":{"replicas":0}}}}"#,
    )
    .unwrap();
    assert_eq!(
        classify_compose(&mixed, &[]),
        ComposeStatus::Pending("required".into())
    );

    // Failed `up` replica with explicit oneoff=False is never hidden even if another label value contains `,com.docker.compose.oneoff=True`.
    assert_eq!(
        classify_compose(
            &[service("worker")],
            &parse_compose_ps(concat!(
                r#"[{"Service":"worker","State":"running","Health":"healthy","Labels":"com.docker.compose.oneoff=False"},"#,
                r#"{"Service":"worker","State":"exited","ExitCode":2,"Labels":"description=x,com.docker.compose.oneoff=True,com.docker.compose.oneoff=False"}]"#,
            ))
            .unwrap(),
        ),
        ComposeStatus::Failed(format!("Compose service worker exited 2. {COMPOSE_FIX}"))
    );

    // One-shot exited 1 fails immediately even if db is still starting.
    let mut exit1_polls = 0;
    let err = wait_compose_with(
        &services,
        Instant::now() + Duration::from_secs(5),
        Duration::from_millis(10),
        |_| {
            exit1_polls += 1;
            Ok(r#"[{"Service":"db","State":"running","Health":"starting"},{"Service":"init","State":"exited","ExitCode":1,"Labels":"com.docker.compose.oneoff=False"}]"#.into())
        },
    )
    .unwrap_err();
    assert_eq!(exit1_polls, 1);
    assert!(err.contains("Compose service init exited 1."), "{err}");

    // Exited without integer ExitCode fails immediately.
    let err = wait_compose_with(
        &services,
        Instant::now() + Duration::from_secs(5),
        Duration::from_millis(10),
        |_| {
            Ok(
                r#"[{"Service":"db","State":"running","Health":"healthy"},{"Service":"init","State":"exited"}]"#
                    .into(),
            )
        },
    )
    .unwrap_err();
    assert!(err.contains("exited without code 0"), "{err}");

    // Unhealthy service fails immediately.
    let mut unhealthy_polls = 0;
    let err = wait_compose_with(
        &services,
        Instant::now() + Duration::from_secs(5),
        Duration::from_millis(10),
        |_| {
            unhealthy_polls += 1;
            Ok(r#"[{"Service":"db","State":"running","Health":"unhealthy"},{"Service":"init","State":"exited","ExitCode":0}]"#.into())
        },
    )
    .unwrap_err();
    assert_eq!(unhealthy_polls, 1);
    assert!(err.contains("Compose service db unhealthy."), "{err}");

    // Dead container fails immediately.
    let err = wait_compose_with(
        &services,
        Instant::now() + Duration::from_secs(5),
        Duration::from_millis(10),
        |_| {
            Ok(r#"[{"Service":"db","State":"dead"},{"Service":"init","State":"exited","ExitCode":0}]"#.into())
        },
    )
    .unwrap_err();
    assert!(err.contains("Compose service db dead."), "{err}");

    // Multi-container service fails if any replica failed.
    let err = wait_compose_with(
        &[service("worker")],
        Instant::now() + Duration::from_secs(5),
        Duration::from_millis(10),
        |_| {
            Ok(r#"[{"Service":"worker","State":"running","Health":"healthy"},{"Service":"worker","State":"exited","ExitCode":2}]"#.into())
        },
    )
    .unwrap_err();
    assert!(err.contains("Compose service worker exited 2."), "{err}");

    // Missing container times out cleanly with sanitized service name.
    let err = wait_compose_with(
        &[service("bad\x1bname")],
        Instant::now() + Duration::from_millis(20),
        Duration::from_millis(5),
        |_| Ok("[]".into()),
    )
    .unwrap_err();
    assert!(
        err.contains("Compose service unknown not ready before timeout."),
        "{err}"
    );

    // Persistently starting service times out cleanly.
    let err = wait_compose_with(
        &[service("db")],
        Instant::now() + Duration::from_millis(20),
        Duration::from_millis(5),
        |_| Ok(r#"[{"Service":"db","State":"running","Health":"starting"}]"#.into()),
    )
    .unwrap_err();
    assert!(
        err.contains("Compose service db not ready before timeout."),
        "{err}"
    );
}
mod down;
pub(crate) use down::{execute, holds, owned, run};

// Charge only verification time. Allocation, setup and opening the client have their own limits.
#[derive(Default)]
pub(crate) struct Readiness {
    elapsed: Duration,
    pub context: String,
}

impl Readiness {
    pub fn ms(&self) -> u128 {
        self.elapsed.as_micros().div_ceil(1000)
    }

    pub fn error(&self, reason: impl std::fmt::Display) -> String {
        format!("readiness ({} ms) {}{reason}", self.ms(), self.context)
    }

    pub fn check<T>(&mut self, f: impl FnOnce(Instant) -> Result<T, String>) -> Result<T, String> {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(5).saturating_sub(self.elapsed);
        let result = f(deadline);
        self.elapsed += start.elapsed();
        result.map_err(|reason| self.error(reason))
    }
}

fn entries<'a>(plot: &'a toml::Table, key: &str) -> impl Iterator<Item = &'a str> {
    plot["target"]
        .get("readiness")
        .and_then(|v| v.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn probe(
    deadline: Instant,
    tool: &str,
    args: &[&str],
    fix: &str,
) -> Result<process::Output, String> {
    let path = gate::program(tool).ok_or_else(|| format!("tool {tool} missing. Check PATH."))?;
    let timeout = deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_secs(2));
    let timed_out = || format!("{tool} {} timed out. {fix}", args[0]);
    if timeout.is_zero() {
        return Err(timed_out());
    }
    let out = process::run(Process::new(path).args(args), timeout, 65536)
        .map_err(|_| format!("{tool} {} failed. {fix}", args[0]))?;
    if out.code == 124 {
        return Err(timed_out());
    }
    Ok(out)
}

pub(crate) fn host(plot: &toml::Table, slot: bool, deadline: Instant) -> Result<(), String> {
    let slots = plot.get("slots").filter(|_| slot);
    let compose = slots.and_then(|t| t.get("compose")).map(|_| "docker");
    let setup = slots
        .and_then(|t| t.get("setup"))
        .and_then(|v| v[0].as_str())
        .filter(|s| !s.contains('/'));
    for tool in compose.into_iter().chain(setup) {
        if gate::program(tool).is_none() {
            return Err(format!("slot tool {tool} missing. Check PATH."));
        }
    }
    for item in entries(plot, "tools").filter(|s| !s.starts_with("./")) {
        if let Some((tool, want)) = item.split_once('@') {
            let fix = format!("Select {item} on PATH.");
            let out = probe(deadline, tool, &["--version"], &fix)?;
            let found = gate::version(&out.stdout).unwrap_or_default();
            let found = found.trim_start_matches('v');
            if out.code != 0 || !(found == want || found.starts_with(&format!("{want}."))) {
                return Err(format!("runtime {item} unavailable. {fix}"));
            }
        } else if item == "gnu-tar" {
            let fix = "Select GNU tar on PATH.";
            let out = probe(deadline, "tar", &["--version"], fix)?;
            if out.code != 0 || !out.stdout.starts_with(b"tar (GNU tar)") {
                return Err(fix.into());
            }
        } else if gate::program(item).is_none() {
            return Err(format!("tool {item} missing. Check PATH."));
        }
    }
    for id in entries(plot, "logins") {
        let fix = format!("Check {id} auth login on this host.");
        let out = probe(deadline, id, &["auth", "status"], &fix)?;
        if !gate::service_login(id, &out) {
            return Err(format!("login {id} failed. {fix}"));
        }
    }
    Ok(())
}

pub(crate) fn outputs(
    plot: &toml::Table,
    ws: &Path,
    slot: Option<&Allocation>,
    prepared: bool,
    deadline: Instant,
) -> Result<(), String> {
    use rustix::fs::{Access, access};
    let tools = entries(plot, "tools")
        .filter_map(|s| s.strip_prefix("./"))
        .map(|s| (s, Access::EXEC_OK));
    for (name, mode) in entries(plot, "files")
        .map(|s| (s, Access::READ_OK))
        .chain(tools)
    {
        let path = ws.join(name);
        if path.canonicalize().ok().as_ref() != Some(&path)
            || !path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
            || access(&path, mode).is_err()
        {
            return Err(if prepared && plot["slots"].get("setup").is_some() {
                format!(
                    "Systemic planet setup failure. Setup output {name} missing or unsafe. Repair the planet setup or its vault checklist."
                )
            } else {
                format!(
                    "setup output {name} missing or unsafe. Repair {name} from the planet setup."
                )
            });
        }
    }
    let Some(slot) = slot else {
        return if let Some(key) = entries(plot, "listeners").next() {
            Err(format!("listener {key} needs a slot. Use slot up."))
        } else {
            Ok(())
        };
    };
    let t = plot
        .get("slots")
        .filter(|t| t.get("ports").is_some())
        .ok_or("missing slots.ports. Restore the planet declaration.")?;
    let n = slot.env["SLOT"].parse::<i64>().unwrap();
    let expected = ports(t, n);
    for (key, port) in &expected {
        if n > max(t) || slot.env.get(key) != Some(&port.to_string()) {
            return Err(format!(
                ".slot.env {key} mismatch. Check the slot declaration."
            ));
        }
    }
    if let Some(relative) = t.get("compose").and_then(Value::as_str) {
        let file = ws.join(relative);
        let canonical = check_compose(ws, relative).ok();
        if slot.env.get("SLOT_COMPOSE").map(Path::new) != Some(&file) || canonical.is_none() {
            return Err(format!(
                "Compose file {relative} mismatch. Restore the slot manifest."
            ));
        }
        let canonical = canonical.unwrap();
        let env = slot.data.join(FILE);
        let project = &slot.env["SLOT_PROJECT"];
        let services = parse_compose_services(&compose_run(
            &env,
            &canonical,
            project,
            &["config", "--format", "json"],
            deadline,
            Duration::from_secs(2),
        )?)?;
        let rows = compose_run(
            &env,
            &canonical,
            project,
            &["ps", "--all", "--format", "json"],
            deadline,
            Duration::from_secs(2),
        )?;
        let states = parse_compose_ps(&rows)?;
        match classify_compose(&services, &states) {
            ComposeStatus::Ready => {}
            ComposeStatus::Failed(err) => return Err(err),
            ComposeStatus::Pending(id) => {
                return Err(format!(
                    "Compose service {id} missing or unhealthy. {COMPOSE_FIX}"
                ));
            }
        }
    } else if slot.env.contains_key("SLOT_COMPOSE") {
        return Err("unexpected Compose allocation. Check the slot declaration.".into());
    }
    for key in entries(plot, "listeners") {
        let port = expected[key] as u16;
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(100));
        std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), timeout).map_err(
            |_| format!("listener {key} port {port} unavailable. Check the slot service."),
        )?;
    }
    Ok(())
}
