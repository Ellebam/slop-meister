use crate::board::{
    Result, field, settings,
    web::{self, Reply},
};
use http_body_util::Full;
use hyper::{
    Request, Response,
    body::{Bytes, Incoming},
};
use rustix::fs::{Mode, OFlags, openat};
use slop_core::Command;
use std::{fs::File, io::Read, os::unix::fs::MetadataExt, path::Path, sync::Arc};

pub const COMMANDS: &[Command] = &[Command {
    path: &["serve", "grove"],
    flags: &[("config", 1), ("port", 1)],
}];
const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; sandbox allow-scripts";
const MAX: u64 = 64 * 1024 * 1024;

struct Viewer {
    dir: File,
    origin: String,
    host: String,
}

impl Viewer {
    fn read(&self, req: &Request<Incoming>) -> Result<(usize, Bytes)> {
        let name = req.uri().path().strip_prefix('/').ok_or("path")?;
        if !matches!(req.method().as_str(), "GET" | "HEAD")
            || req.uri().query().is_some()
            || web::single(req.headers(), "host")? != Some(&self.host)
            || web::single(req.headers(), "origin")?.is_some_and(|s| s != self.origin)
            || name.len() != 37
            || !name.ends_with(".html")
            || !name.as_bytes()[..32]
                .iter()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        {
            return Err("route".into());
        }
        let file: File = openat(
            &self.dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into();
        let m = file.metadata()?;
        if !m.is_file()
            || m.nlink() != 1
            || m.mode() & 0o777 != 0o640
            || m.len() > MAX
            || m.gid() != self.dir.metadata()?.gid()
        {
            return Err("private".into());
        }
        let mut bytes = Vec::new();
        if req.method() == "GET" {
            file.take(MAX + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 != m.len() {
                return Err("page changed".into());
            }
        }
        Ok((m.len() as usize, bytes.into()))
    }

    fn respond(&self, req: Request<Incoming>) -> Reply {
        let (code, len, data) = match self.read(&req) {
            Ok((n, b)) => (200, n, b),
            Err(_) => (404, 0, Bytes::new()),
        };
        Response::builder()
            .status(code)
            .header("content-security-policy", POLICY)
            .header("cache-control", "no-store")
            .header("x-content-type-options", "nosniff")
            .header("referrer-policy", "no-referrer")
            .header("content-type", "text/html; charset=utf-8")
            .header("content-length", len)
            .body(Full::new(data))
            .unwrap()
    }
}

pub(crate) fn start(path: Option<&String>, port: Option<&String>) -> Result<()> {
    let config = settings(Path::new(
        path.map_or("/etc/slopmeister/grove.json", String::as_str),
    ))?;
    let origin = field(&config, "base_url")?.trim_end_matches('/').to_owned();
    let host = origin.strip_prefix("https://").ok_or("origin")?.to_owned();
    let dir = rustix::fs::open(
        field(&config, "directory")?,
        OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?
    .into();
    let port = port.map_or("8769", String::as_str).parse::<u16>()?;
    let viewer = Arc::new(Viewer { dir, host, origin });
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async move {
            let listener =
                tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
            let limit = Arc::new(tokio::sync::Semaphore::new(4));
            loop {
                let permit = limit.clone().acquire_owned().await?;
                let (stream, _) = listener.accept().await?;
                let viewer = viewer.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    web::connection(stream, |req| {
                        let viewer = viewer.clone();
                        async move {
                            tokio::task::spawn_blocking(move || viewer.respond(req))
                                .await
                                .expect("viewer thread")
                        }
                    })
                    .await;
                });
            }
        })
}
