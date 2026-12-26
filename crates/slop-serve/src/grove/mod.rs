use crate::board::{Result, field, settings, web};
use http_body_util::{Either, Empty};
use hyper::{
    Request, Response,
    body::{Body, Bytes, Frame, Incoming},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use rustix::fs::{Mode, OFlags, openat};
use slop_core::Command;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::task::{Context, Poll};
use std::{convert::Infallible, path::Path, pin::Pin, sync::Arc, time::Duration};
use std::{fs::File, fs::Metadata, io, io::Read};
use tokio::time::timeout;

const FLAGS: &[(&str, usize)] = &[("config", 1), ("port", 1)];
pub const COMMANDS: &[Command] = &[
    Command {
        path: &["serve", "holodeck"],
        flags: FLAGS,
    },
    // Installed units call this name.
    Command {
        path: &["serve", "grove"],
        flags: FLAGS,
    },
];
const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; sandbox allow-scripts";
const MAX: u64 = 64 * 1024 * 1024;
const PIECE: u64 = 64 * 1024;
const IDLE: Duration = Duration::from_secs(10);

/// Sends one open file in pieces. A file that changes meanwhile ends the connection early, so no browser takes a mix for a page.
struct Page {
    file: File,
    checked: Metadata,
    left: u64,
    moved: Arc<AtomicBool>,
}

impl Page {
    // The read is short and local, so it stays on the server thread.
    fn piece(&mut self) -> io::Result<Bytes> {
        let mut bytes = vec![0; self.left.min(PIECE) as usize];
        self.file.read_exact(&mut bytes)?;
        let now = self.file.metadata()?;
        // Cleanup and a new version change the link count and ctime of a page that is still whole.
        if now.len() != self.checked.len() || now.modified()? != self.checked.modified()? {
            return Err(io::Error::other("page changed"));
        }
        self.left -= bytes.len() as u64;
        self.moved.store(true, Relaxed);
        Ok(bytes.into())
    }
}

impl Body for Page {
    type Data = Bytes;
    type Error = io::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        Poll::Ready((self.left > 0).then(|| self.piece().map(Frame::data)))
    }
    fn is_end_stream(&self) -> bool {
        self.left == 0
    }
}

struct Viewer {
    dir: File,
    origin: String,
    host: String,
}

impl Viewer {
    fn open(&self, req: &Request<Incoming>, moved: &Arc<AtomicBool>) -> Result<Page> {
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
        Ok(Page {
            file,
            left: if req.method() == "GET" { m.len() } else { 0 },
            checked: m,
            moved: moved.clone(),
        })
    }

    fn respond(
        &self,
        req: Request<Incoming>,
        moved: &Arc<AtomicBool>,
    ) -> Response<Either<Page, Empty<Bytes>>> {
        let (code, len, data) = match self.open(&req, moved) {
            Ok(page) => (200, page.checked.len(), Either::Left(page)),
            Err(_) => (404, 0, Either::Right(Empty::new())),
        };
        Response::builder()
            .status(code)
            .header("content-security-policy", POLICY)
            .header("cache-control", "no-store")
            .header("x-content-type-options", "nosniff")
            .header("referrer-policy", "no-referrer")
            .header("content-type", "text/html; charset=utf-8")
            .header("content-length", len)
            .body(data)
            .unwrap()
    }

    /// Ends when no piece moved for a whole wait. A slow browser keeps its connection.
    async fn connection(&self, stream: tokio::net::TcpStream) {
        let moved = Arc::new(AtomicBool::new(false));
        let service =
            service_fn(|req| std::future::ready(Ok::<_, Infallible>(self.respond(req, &moved))));
        let mut connection = std::pin::pin!(
            http1::Builder::new()
                .keep_alive(false)
                .max_buf_size(16384)
                .serve_connection(TokioIo::new(stream), service)
        );
        while timeout(IDLE, connection.as_mut()).await.is_err() && moved.swap(false, Relaxed) {}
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
            let socket = tokio::net::TcpSocket::new_v4()?;
            socket.set_reuseaddr(true)?;
            // Linux reports room only after a third has drained. In megabytes a slow browser looks stuck.
            socket.set_send_buffer_size(256 * 1024)?;
            socket.bind((std::net::Ipv4Addr::LOCALHOST, port).into())?;
            let listener = socket.listen(128)?;
            let limit = Arc::new(tokio::sync::Semaphore::new(64));
            loop {
                let permit = limit.clone().acquire_owned().await?;
                let (stream, _) = listener.accept().await?;
                let viewer = viewer.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    viewer.connection(stream).await;
                });
            }
        })
}
