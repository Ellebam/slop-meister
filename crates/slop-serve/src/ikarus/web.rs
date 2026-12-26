use super::{Config, Held, Places, Viewer, frame};
use crate::{WEB, receive::snapshot::text};
use base64::prelude::*;
use http_body_util::{BodyExt, Either, Full, Limited};
use hyper::{
    Request, Response,
    body::{Body, Bytes, Frame, Incoming},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    convert::Infallible,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};

pub(super) struct Events(mpsc::Receiver<Bytes>);
impl Body for Events {
    type Data = Bytes;
    type Error = Infallible;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        self.0
            .poll_recv(cx)
            .map(|v| v.map(|bytes| Ok(Frame::data(bytes))))
    }
}
type Reply = Response<Either<Full<Bytes>, Events>>;
fn reply(status: u16, kind: &str, body: impl Into<Bytes>) -> Reply {
    Response::builder()
        .status(status)
        .header("content-type", kind)
        .body(Either::Left(Full::new(body.into())))
        .unwrap()
}
fn data(status: u16, value: &Value) -> Reply {
    reply(status, "application/json", value.to_string())
}
fn fail(status: u16) -> Reply {
    refuse(status, "failed")
}
fn refuse(status: u16, reason: &str) -> Reply {
    data(status, &json!({"ok":false,"reason":reason}))
}
fn immutable(res: &mut Reply) {
    res.headers_mut().insert(
        "cache-control",
        "public, max-age=31536000, immutable".parse().unwrap(),
    );
}

pub(super) async fn route(
    req: Request<Incoming>,
    cfg: &Config,
    viewer: &RefCell<Viewer>,
    places: &Places,
    held: &Held,
) -> Reply {
    let stream = matches!(req.uri().path(), "/api/events" | "/api/sender-commands");
    let mut res = if places.enter(stream, held).await {
        handle(req, cfg, viewer).await
    } else {
        refuse(503, "busy")
    };
    let h = res.headers_mut();
    h.entry("cache-control")
        .or_insert("no-store".parse().unwrap());
    h.insert("referrer-policy", "no-referrer".parse().unwrap());
    h.insert("x-content-type-options", "nosniff".parse().unwrap());
    h.entry("cross-origin-resource-policy")
        .or_insert("same-origin".parse().unwrap());
    h.entry("content-security-policy")
        .or_insert_with(|| cfg.policy.parse().unwrap());
    res
}

async fn handle(req: Request<Incoming>, cfg: &Config, viewer: &RefCell<Viewer>) -> Reply {
    let path = req.uri().path();
    let control = matches!(path, "/api/sender-commands" | "/api/sender-result");
    if !cfg.allows(&req, control).unwrap_or(false) {
        return fail(403);
    }
    if req.method() == "GET"
        && req.uri().query().is_none()
        && let Some((kind, bytes)) = crate::board::dil::asset(path)
    {
        let mut res = reply(200, kind, Bytes::from_static(bytes));
        if path == crate::board::dil::RENDERER {
            res.headers_mut()
                .insert("content-encoding", "gzip".parse().unwrap());
            res.headers_mut().insert(
                "cross-origin-resource-policy",
                "cross-origin".parse().unwrap(),
            );
        } else if path == "/dil/frame.html" {
            res.headers_mut().insert(
                "content-security-policy",
                crate::board::dil::FRAME_POLICY.parse().unwrap(),
            );
        }
        res.headers_mut()
            .insert("cache-control", "no-cache".parse().unwrap());
        return res;
    }
    let params: Vec<(String, String)> =
        serde_urlencoded::from_str(req.uri().query().unwrap_or("")).unwrap_or_default();
    let param = |name: &str| {
        params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    if req.method() == "POST" && matches!(path, "/api/show" | "/api/sender-result") {
        let Ok(sender) = crate::board::web::single(req.headers(), "x-ikarus-sender") else {
            return fail(400);
        };
        let sender = sender.map(str::to_owned);
        let body = Limited::new(req.into_body(), if control { 256 } else { 512 });
        let Ok(Ok(bytes)) = timeout(Duration::from_secs(5), body.collect()).await else {
            return fail(400);
        };
        let Ok(value) = serde_json::from_slice::<Value>(&bytes.to_bytes()) else {
            return fail(400);
        };
        if control {
            viewer
                .borrow_mut()
                .result(value, sender.as_deref().or(param("sender")));
            return reply(204, "application/json", Bytes::new());
        }
        let (id, rx) = match viewer.borrow_mut().show(cfg, text(&value["id"])) {
            Ok(request) => request,
            Err((code, reason)) => return refuse(code, reason),
        };
        // The stream of the sender can end before its answer.
        let reason = match timeout(Duration::from_secs(8), rx).await {
            Ok(answer) => answer.unwrap_or("offline"),
            Err(_) => "timeout",
        };
        viewer.borrow_mut().pending.remove(&id);
        if reason.is_empty() {
            return data(200, &json!({"ok":true}));
        }
        return refuse(200, reason);
    }
    if req.method() != "GET" {
        return fail(405);
    }
    let mut v = viewer.borrow_mut();
    match path {
        "/api/config" => data(200, &cfg.client),
        "/api/version" => data(200, &cfg.version),
        "/api/state" => data(200, &v.live.current()),
        "/api/icon" => {
            let Some((png, rev)) = v.live.icon(param("id").unwrap_or("")) else {
                return fail(404);
            };
            let Ok(bytes) = BASE64_STANDARD.decode(png) else {
                return fail(404);
            };
            let mut res = reply(200, "image/png", bytes);
            if Some(rev) == param("v") {
                immutable(&mut res)
            }
            res
        }
        "/api/events" | "/api/sender-commands" => {
            let (tx, rx) = mpsc::channel(2);
            if control {
                let Some(node) = param("sender") else {
                    return fail(400);
                };
                if !cfg.nodes[..cfg.nodes.len() - 1].iter().any(|n| n == node) {
                    return fail(403);
                }
                v.senders.retain(|_, tx| !tx.is_closed());
                if v.senders.len() >= 4 || v.senders.contains_key(node) {
                    return fail(503);
                }
                let _ = tx.try_send(frame("ping", &json!({})));
                v.senders.insert(node.into(), tx);
                v.sync(cfg, false);
            } else {
                v.pages.retain(|tx| !tx.is_closed());
                // A new page always gets a stream. The oldest one closes, and its page waits for a tap.
                if v.pages.len() >= 10 {
                    let _ = v.pages.remove(0).try_send(frame("full", &json!({})));
                }
                let _ = tx.try_send(frame("state", &v.live.current()));
                v.pages.push(tx);
            }
            Response::builder()
                .header("content-type", "text/event-stream")
                .header("x-accel-buffering", "no")
                .body(Either::Right(Events(rx)))
                .unwrap()
        }
        "/" => reply(200, "text/html; charset=utf-8", cfg.index.clone()),
        _ => {
            let name = path
                .strip_prefix(&cfg.prefix)
                .unwrap_or_else(|| path.trim_start_matches('/'));
            let kind = if name.ends_with(".mjs") {
                "text/javascript; charset=utf-8"
            } else if name.ends_with(".css") {
                "text/css; charset=utf-8"
            } else {
                return fail(404);
            };
            let Some(asset) = WEB
                .iter()
                .find(|a| a.name.strip_prefix("ikarus/") == Some(name))
            else {
                return fail(404);
            };
            let gzip = req
                .headers()
                .get("accept-encoding")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|s| s.split(',').any(|v| v.trim() == "gzip"));
            let mut res = reply(
                200,
                kind,
                Bytes::from_static(if gzip { asset.gzip } else { asset.raw }),
            );
            res.headers_mut()
                .insert("vary", "Accept-Encoding".parse().unwrap());
            if gzip {
                res.headers_mut()
                    .insert("content-encoding", "gzip".parse().unwrap());
            }
            if path.starts_with(&cfg.prefix) {
                immutable(&mut res)
            }
            res
        }
    }
}
