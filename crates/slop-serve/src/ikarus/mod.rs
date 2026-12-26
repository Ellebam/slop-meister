mod config;
mod live;
mod web;
use crate::{
    board::Result,
    receive::{reason, snapshot::text, target},
};
use config::Config;
pub(crate) use config::planets;
use hyper::{body::Bytes, server::conn::http1, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use live::Live;
use serde_json::{Value, json};
use slop_core::Command;
use std::{
    cell::RefCell, collections::HashMap, convert::Infallible, env, io::Read, rc::Rc, sync::Arc,
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    task::spawn_local,
    time::{interval, timeout},
};
pub const COMMANDS: &[Command] = &[Command {
    path: &["serve", "ikarus"],
    flags: &[("port", 1)],
}];

type Channel = mpsc::Sender<Bytes>;
/// What one connection holds until it closes.
type Held = RefCell<Vec<OwnedSemaphorePermit>>;

/// Every place is taken for one connection, so the three numbers bound the open connections.
struct Places {
    /// A new connection, also one that sends nothing. One above it closes without an answer.
    open: Arc<Semaphore>,
    /// Answers that run at the same time. One above it waits.
    answers: Arc<Semaphore>,
    /// Ten pages and four senders, and streams that are still closing.
    streams: Arc<Semaphore>,
}

impl Places {
    const WAIT: Duration = Duration::from_secs(5);

    fn new() -> Self {
        let places = |n| Arc::new(Semaphore::new(n));
        Self {
            open: places(128),
            answers: places(20),
            streams: places(32),
        }
    }

    /// Called when the header is there, so a silent client never takes the place of an answer.
    /// A stream gives its first place back, because it stays open for long.
    async fn enter(&self, stream: bool, held: &Held) -> bool {
        let place = if stream {
            self.streams.clone().try_acquire_owned().ok()
        } else {
            let wait = timeout(Self::WAIT, self.answers.clone().acquire_owned());
            wait.await.ok().and_then(|place| place.ok())
        };
        let Some(place) = place else { return false };
        let mut held = held.borrow_mut();
        if stream {
            held.clear();
        }
        held.push(place);
        true
    }
}

#[derive(Default)]
struct Viewer {
    live: Live,
    senders: HashMap<String, Channel>,
    pages: Vec<Channel>,
    pending: HashMap<String, (String, oneshot::Sender<&'static str>)>,
}

/// A press that waits for its answer, or the status and the reason of a refusal.
type Press = std::result::Result<(String, oneshot::Receiver<&'static str>), (u16, &'static str)>;

fn frame(event: &str, data: &Value) -> Bytes {
    format!("event: {event}\ndata: {data}\n\n").into()
}

impl Viewer {
    fn sync(&mut self, cfg: &Config, ping: bool) {
        self.senders.retain(|_, tx| !tx.is_closed());
        self.pending
            .retain(|_, (node, reply)| self.senders.contains_key(node) && !reply.is_closed());
        self.pages.retain(|tx| !tx.is_closed());
        let changed = self.live.sync(cfg, !self.senders.is_empty());
        if changed || ping {
            let keep = Bytes::from_static(b"event: ping\ndata: {}\n\n");
            if ping {
                self.senders
                    .retain(|_, tx| tx.try_send(keep.clone()).is_ok())
            }
            if !self.pages.is_empty() {
                let next = if changed {
                    frame("state", &self.live.state)
                } else {
                    keep
                };
                self.pages.retain(|tx| tx.try_send(next.clone()).is_ok())
            }
        }
    }

    fn show(&mut self, cfg: &Config, id: &str) -> Press {
        let (node, term) = id.split_once(':').unwrap_or_default();
        if !cfg.nodes.iter().any(|n| n == node) {
            return Err((404, "offline"));
        }
        target(&cfg.dir, node, term).map_err(|reason| (404, reason))?;
        if self.pending.len() >= 8 {
            return Err((503, "busy"));
        }
        let (sender, channel) = self
            .senders
            .get_key_value(node)
            .or_else(|| self.senders.iter().next())
            .ok_or((503, "offline"))?;
        let mut bytes = [0u8; 16];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut bytes))
            .map_err(|_| (503, "failed"))?;
        let request: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let (tx, rx) = oneshot::channel();
        channel
            .try_send(frame(
                "show",
                &json!({"reqId":request,"host":node,"handle":term}),
            ))
            .map_err(|_| (503, "offline"))?;
        self.pending.insert(request.clone(), (sender.clone(), tx));
        Ok((request, rx))
    }
    fn result(&mut self, body: Value, sender: Option<&str>) {
        let key = text(&body["reqId"]);
        if let Some((node, _)) = self.pending.get(key)
            && sender.is_none_or(|s| s == node)
            && self.senders.contains_key(node)
            && let Some((_, tx)) = self.pending.remove(key)
        {
            let _ = tx.send(if body["ok"] == true {
                ""
            } else {
                reason(text(&body["reason"]))
            });
        }
    }
}

pub(crate) fn start(port: Option<&String>) -> Result<()> {
    let port = port
        .cloned()
        .or_else(|| env::var("IKARUS_PORT").ok())
        .unwrap_or_else(|| "8790".into())
        .parse::<u16>()?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    tokio::task::LocalSet::new().block_on(&rt, serve(port))
}

async fn serve(port: u16) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let cfg = Rc::new(Config::new(listener.local_addr()?.port())?);
    let viewer = Rc::new(RefCell::new(Viewer::default()));
    viewer.borrow_mut().sync(&cfg, false);
    println!("Ikarus viewer started on http://{}", cfg.local);
    let places = Rc::new(Places::new());
    let mut timer = interval(Duration::from_millis(500));
    let mut ticks = 0;
    loop {
        tokio::select! {
            _=timer.tick()=>{
                ticks=(ticks+1)%30;
                viewer.borrow_mut().sync(&cfg,ticks==0);
            },
            accepted=listener.accept()=>{
                let (stream,peer)=accepted?;
                let Ok(open)=places.open.clone().try_acquire_owned() else{continue};
                if !peer.ip().is_loopback(){continue}
                let cfg=cfg.clone();
                let viewer=viewer.clone();
                let places=places.clone();
                spawn_local(async move{
                    let held=Rc::new(Held::new(vec![open]));
                    let svc=service_fn(move|req|{
                        let cfg=cfg.clone();let viewer=viewer.clone();
                        let places=places.clone();let held=held.clone();
                        async move{Ok::<_,Infallible>(web::route(req,&cfg,&viewer,&places,&held).await)}
                    });
                    let _=timeout(Duration::from_secs(3600),http1::Builder::new().timer(TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(5)).max_buf_size(16384).keep_alive(false)
                        .serve_connection(TokioIo::new(stream),svc)).await;
                });
            }
        }
    }
}
