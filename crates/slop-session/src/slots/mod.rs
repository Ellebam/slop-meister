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

use crate::{clients, launch::Options, plots, workspace::hash};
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

const FILE: &str = ".slot.env";
const PREPARED: &str = "prepared.json";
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

fn read(path: &Path) -> Result<BTreeMap<String, String>, String> {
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
        || !row.get("SLOT").is_some_and(|s| {
            s.parse::<u8>()
                .is_ok_and(|n| (1..=99).contains(&n) && s == &n.to_string())
        })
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
            let ws = entry.map_err(|e| e.to_string())?.path();
            let file = ws.join(FILE);
            if ws.is_symlink() {
                return Err("unsafe slot workspace".into());
            }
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

pub(crate) fn status(args: &[&str], render: crate::api::Renderer) -> Result<String, String> {
    if let [repo] = args {
        return Ok(live(Path::new(repo))?
            .iter()
            .map(|r| {
                format!(
                    "{} slot {}: {}",
                    r["SLOT_TARGET"], r["SLOT"], r["SLOT_NAME"]
                )
            })
            .collect::<Vec<_>>()
            .join("\n"));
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
            return Err(if blocked.is_empty() {
                "slot out of range, live or holds residue".into()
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
    let slot = owned(repo, ws, &o.plot, o.get("slot"))?;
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
            Ok((_, setup)) if setup != setup_hash(t) => {
                return Err("slot declaration changed, restore it before redispatch".into());
            }
            Ok((true, _)) => return Ok(None),
            Ok((false, _)) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !marker.is_symlink() => {
                // Older slots have no record. Never repeat a possibly destructive hook implicitly.
                if t.get("setup").is_none() && t.get("compose").is_none() {
                    return Ok(None);
                }
                if !o.slot {
                    return Err(format!(
                        "slot preparation unknown. To repeat setup, use slop slot up {} {} {} --redispatch with the same kickoff and options",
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

impl Allocation {
    pub fn prepare(&self, workspace: &Path, t: &Value) -> Result<(), String> {
        if workspace.file_name().and_then(|v| v.to_str()) != Some(self.env["SLOT_NAME"].as_str()) {
            return Err("slot owner mismatch".into());
        }
        write(&workspace.join(FILE), &self.env)?;
        self.setup(workspace, t)
    }

    fn setup(&self, workspace: &Path, t: &Value) -> Result<(), String> {
        let marker = self.data.join(PREPARED);
        let declaration = setup_hash(t);
        state::save(&marker, &(false, &declaration))
            .map_err(|e| format!("cannot record pending slot setup: {e}"))?;
        if let Some(relative) = t.get("compose").and_then(Value::as_str) {
            let path = check_compose(workspace, relative)?;
            slop_spine::ship::output(
                Process::new("docker")
                    .args(["compose", "--env-file"])
                    .arg(self.data.join(FILE))
                    .arg("-f")
                    .arg(path)
                    .args([
                        "-p",
                        &self.env["SLOT_PROJECT"],
                        "up",
                        "-d",
                        "--wait",
                        "--wait-timeout",
                        "60",
                    ]),
            )?;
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
    let file = dir.path().join(FILE);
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
mod down;
pub(crate) use down::{execute, owned, run};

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
                    "Systemic plot setup failure. Setup output {name} missing or unsafe. Repair the plot setup or its vault checklist."
                )
            } else {
                format!("setup output {name} missing or unsafe. Repair {name} from the plot setup.")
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
        .ok_or("missing slots.ports. Restore the plot declaration.")?;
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
        if slot.env.get("SLOT_COMPOSE").map(Path::new) != Some(&file)
            || check_compose(ws, relative).is_err()
        {
            return Err(format!(
                "Compose file {relative} mismatch. Restore the slot manifest."
            ));
        }
        let fix = "Inspect the slot with docker compose ps --all.";
        let env = slot.data.join(FILE);
        let args = vec![
            "compose",
            "--env-file",
            env.to_str().ok_or(fix)?,
            "-f",
            file.to_str().ok_or(fix)?,
            "-p",
            &slot.env["SLOT_PROJECT"],
        ];
        let run = |tail: &[&str]| {
            let mut command = args.clone();
            command.extend_from_slice(tail);
            let out = probe(deadline, "docker", &command, fix)?;
            if out.code != 0 {
                return Err(format!("docker compose {} failed. {fix}", tail[0]));
            }
            String::from_utf8(out.stdout).map_err(|_| fix.to_string())
        };
        let services = run(&["config", "--services"])?;
        let rows = run(&["ps", "--all", "--format", "json"])?;
        let mut states = Vec::new();
        for row in serde_json::Deserializer::from_str(&rows).into_iter::<serde_json::Value>() {
            match row.map_err(|_| fix)? {
                serde_json::Value::Array(items) => states.extend(items),
                item => states.push(item),
            }
        }
        if services.trim().is_empty() {
            return Err(format!("No Compose services. {fix}"));
        }
        for name in services.lines() {
            let mut matches = states.iter().filter(|v| v["Service"] == name).peekable();
            if matches.peek().is_none()
                || !matches.all(|v| {
                    v["State"] == "running"
                        && matches!(v["Health"].as_str(), Some("" | "healthy") | None)
                        || v["State"] == "exited" && v["ExitCode"] == 0
                })
            {
                let id = if name.len() <= 80
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
                {
                    name
                } else {
                    "unknown"
                };
                return Err(format!("Compose service {id} missing or unhealthy. {fix}"));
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
