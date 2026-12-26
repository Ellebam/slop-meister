pub(crate) mod actions;
mod answers;
pub(crate) mod dil;
mod opendil;
mod post;
mod store;
pub(crate) mod web;
use rustix::fs::OFlags;
use serde_json::{Value, json};
use slop_core::Command;
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    time::timeout,
};

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["serve", "board"],
        flags: &[("local", 0), ("config", 1)],
    },
    Command {
        path: &["serve", "board-request"],
        flags: &[("config", 1)],
    },
];
pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const POST: u64 = 6 * 1024 * 1024;
const REPLY: usize = 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(10);
pub(crate) const CONFIG: &str = "/etc/slopmeister/decision-board.json";

pub(crate) fn settings(path: &Path) -> Result<Value> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let m = file.metadata()?;
    if !m.is_file()
        || m.mode() & 0o022 != 0
        || (m.uid() != 0 && m.uid() != rustix::process::getuid().as_raw())
        || m.len() > 4096
    {
        return Err("unsafe settings".into());
    }
    Ok(serde_json::from_reader(file.take(4097))?)
}

pub(crate) fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing field".into())
}

fn uid(name: &str) -> Result<u32> {
    if let Ok(n) = name.parse() {
        return Ok(n);
    }
    for line in fs::read_to_string("/etc/passwd")?.lines() {
        let mut fields = line.split(':');
        if fields.next() == Some(name) {
            return Ok(fields.nth(1).ok_or("missing uid")?.parse()?);
        }
    }
    Err("unknown account".into())
}

mod relay;
pub(crate) use relay::call;
pub(crate) use relay::request;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt};
use tokio::net::TcpListener;

fn local(path: Option<&String>) -> Result<Value> {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").ok_or("home")?);
    let default = slop_core::api::paths::Paths::new(&home)?
        .config()
        .join("board.json");
    let file = path.map(Path::new).unwrap_or(&default);
    let cfg = if path.is_none() && !file.try_exists()? {
        json!({})
    } else {
        settings(file)?
    };
    if cfg
        .as_object()
        .ok_or("local settings")?
        .keys()
        .any(|k| !matches!(k.as_str(), "mode" | "port" | "actions" | "ikarus_origins"))
    {
        return Err("unexpected local setting".into());
    }
    let port = cfg
        .get("port")
        .unwrap_or(&json!(8447))
        .as_u64()
        .filter(|n| (1024..=65535).contains(n))
        .ok_or("port")?;
    let dir = std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".local/state"))
        .join("slopmeister/board");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    if dir.canonicalize()? != dir {
        eprintln!("Use a Board state directory without symbolic links. Check XDG_STATE_HOME.");
        return Err("linked state".into());
    }
    let m = dir.symlink_metadata()?;
    let me = rustix::process::getuid().as_raw();
    if !m.is_dir() || m.uid() != me || m.mode() & 0o777 != 0o700 {
        return Err("unsafe local state".into());
    }
    // The page of this board shows the same planet names as the Star Map. They come from the environment, because an older board refuses a new key in its settings file.
    let planets = crate::ikarus::planets()?;
    Ok(
        json!({"mode":"local","origin":format!("http://127.0.0.1:{port}"),"actions":cfg["actions"]==true,
        "ikarus_origins":cfg["ikarus_origins"],"store":dir.join("board.sqlite3"),"agent_socket":dir.join("agent.sock"),"agent_user":me.to_string(),"planets":planets}),
    )
}

pub(crate) fn start(path: Option<&String>, local_mode: bool) -> Result<()> {
    let config = if local_mode {
        local(path)?
    } else {
        let cfg = settings(Path::new(path.map_or(CONFIG, String::as_str)))?;
        for key in [
            "web_socket",
            "agent_socket",
            "operator",
            "origin",
            "store",
            "agent_user",
            "web_user",
        ] {
            field(&cfg, key)?;
        }
        if cfg.get("mode").is_some() || cfg["web_socket"] == cfg["agent_socket"] {
            return Err("invalid host settings".into());
        }
        cfg
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(serve(config))
}

fn socket(path: &str, mode: u32) -> Result<UnixListener> {
    if let Ok(m) = fs::symlink_metadata(path) {
        if !m.file_type().is_socket()
            || m.uid() != rustix::process::getuid().as_raw()
            || !std::os::unix::net::UnixStream::connect(path)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused)
        {
            return Err("occupied socket".into());
        }
        fs::remove_file(path)?;
    }
    // Start private even between bind and chmod. Only the remote agent socket opens wider.
    let previous = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o177));
    let listener = UnixListener::bind(path);
    rustix::process::umask(previous);
    let listener = listener?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(listener)
}

enum Web {
    Local(TcpListener),
    Remote(UnixListener, u32),
}
impl Web {
    async fn accept(&self, config: Arc<Value>, limit: Arc<tokio::sync::Semaphore>) -> Result<()> {
        let permit = limit.acquire_owned().await?;
        match self {
            Web::Local(listener) => {
                let (stream, _) = listener.accept().await?;
                tokio::spawn(async move {
                    let _permit = permit;
                    web::connection(stream, |req| web::handle(config.clone(), req)).await;
                });
            }
            Web::Remote(listener, proxy) => {
                let (stream, _) = listener.accept().await?;
                if !stream.peer_cred().is_ok_and(|c| c.uid() == *proxy) {
                    return Ok(());
                }
                tokio::spawn(async move {
                    let _permit = permit;
                    web::connection(stream, |req| web::handle(config.clone(), req)).await;
                });
            }
        }
        Ok(())
    }
}

async fn serve(config: Value) -> Result<()> {
    let local = config["mode"] == "local";
    let agent = uid(field(&config, "agent_user")?)?;
    let web = if local {
        let addr = field(&config, "origin")?
            .strip_prefix("http://")
            .ok_or("address")?;
        Web::Local(TcpListener::bind(addr).await?)
    } else {
        let proxy = uid(field(&config, "web_user")?)?;
        Web::Remote(socket(field(&config, "web_socket")?, 0o600)?, proxy)
    };
    let path = field(&config, "store")?;
    if !Path::new(path).try_exists()? {
        use rusqlite::OpenFlags as F;
        let previous = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o177));
        let db = rusqlite::Connection::open_with_flags(
            path,
            F::SQLITE_OPEN_READ_WRITE | F::SQLITE_OPEN_CREATE | F::SQLITE_OPEN_NOFOLLOW,
        );
        rustix::process::umask(previous);
        db?.execute_batch(include_str!("schema.sql"))?;
    }
    store::open(&config)?.prepare("SELECT details,notified FROM question LIMIT 0")?;
    let listener = socket(
        field(&config, "agent_socket")?,
        if local { 0o600 } else { 0o666 },
    )?;
    let config = Arc::new(config);
    let web_limit = Arc::new(tokio::sync::Semaphore::new(16));
    let agent_limit = Arc::new(tokio::sync::Semaphore::new(16));
    let stop = Arc::new(tokio::sync::Notify::new());
    loop {
        let (stream, permit) = tokio::select! {
            _ = stop.notified() => {
                fs::remove_file(field(&config,"agent_socket")?)?;
                return Ok(());
            }
            result = async {
                let permit = agent_limit.clone().acquire_owned().await?;
                let (stream, _) = listener.accept().await?;
                Result::Ok((stream, permit))
            } => result?,
            result = web.accept(config.clone(), web_limit.clone()) => {
                result?;
                continue;
            }
        };
        if !stream.peer_cred().is_ok_and(|c| c.uid() == agent) {
            continue;
        }
        let config = config.clone();
        let stop = stop.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = timeout(DEADLINE, handle(stream, config, stop)).await;
        });
    }
}

// Python's json.dumps inserts one space after each comma and colon.
fn separator_spaces(value: &Value) -> usize {
    match value {
        Value::Array(a) => {
            a.len().saturating_sub(1) + a.iter().map(separator_spaces).sum::<usize>()
        }
        Value::Object(o) => {
            o.len() + o.len().saturating_sub(1) + o.values().map(separator_spaces).sum::<usize>()
        }
        _ => 0,
    }
}

async fn handle(
    mut stream: UnixStream,
    config: Arc<Value>,
    stop: Arc<tokio::sync::Notify>,
) -> Result<()> {
    let mut line = Vec::new();
    BufReader::new((&mut stream).take(POST + 1))
        .read_until(b'\n', &mut line)
        .await?;
    if line.len() as u64 > POST || line.last() != Some(&b'\n') {
        return Err("invalid request".into());
    }
    let (reply, stopping) = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, bool)> {
        let mut request: Value = serde_json::from_slice(&line)?;
        let images = if request["op"] == "post" {
            request["question"]
                .as_object_mut()
                .and_then(|o| o.remove("images"))
        } else {
            None
        };
        let compact = serde_json::to_string(&request)?;
        if compact.len() + separator_spaces(&request) + 1 > 16 * 1024 {
            return Err("request limit".into());
        }
        if let Some(images) = images {
            request["question"]["images"] = images
        }
        let stopping = config["mode"] == "local" && request["op"] == "stop";
        let reply = if stopping {
            json!({"board":"local","stopped":true})
        } else {
            store::request(&config, request)?
        };
        let bytes = serde_json::to_vec(&reply)?;
        if bytes.len() >= REPLY {
            return Err("oversized reply".into());
        }
        Ok((bytes, stopping))
    })
    .await?
    .unwrap_or_else(|_| {
        (
            json!({"error":"board refused the request"})
                .to_string()
                .into_bytes(),
            false,
        )
    });
    stream.write_all(&reply).await?;
    stream.write_all(b"\n").await?;
    if stopping {
        stop.notify_one()
    }
    Ok(())
}
