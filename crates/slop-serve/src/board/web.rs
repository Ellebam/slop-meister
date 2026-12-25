use super::{DEADLINE, Result, actions, answers, field, store};
use base64::prelude::*;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    HeaderMap, Request, Response,
    body::{Bytes, Incoming},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{convert::Infallible, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::timeout,
};

pub(crate) type Reply = Response<Full<Bytes>>;
pub(crate) async fn connection<S, F, Fut>(stream: S, handler: F)
where
    S: AsyncRead + AsyncWrite + Unpin + 'static,
    F: Fn(Request<Incoming>) -> Fut,
    Fut: std::future::Future<Output = Reply>,
{
    let service = service_fn(|req| {
        let response = handler(req);
        async move { Ok::<_, Infallible>(response.await) }
    });
    let _ = timeout(
        DEADLINE,
        http1::Builder::new()
            .keep_alive(false)
            .max_buf_size(16384)
            .serve_connection(TokioIo::new(stream), service),
    )
    .await;
}

pub(crate) fn single<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>> {
    let mut values = headers.get_all(name).iter();
    let value = values.next().map(|v| v.to_str()).transpose()?;
    if values.next().is_some() {
        return Err("duplicate header".into());
    }
    Ok(value)
}

fn device(config: &Value, headers: &HeaderMap) -> Option<String> {
    let addr = single(headers, "x-forwarded-for")
        .ok()??
        .parse::<std::net::IpAddr>()
        .ok()?;
    let mut stream = std::os::unix::net::UnixStream::connect(
        config["tailscale_socket"]
            .as_str()
            .unwrap_or("/var/run/tailscale/tailscaled.sock"),
    )
    .ok()?;
    use std::io::{Read, Write};
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    write!(stream,"GET /localapi/v0/whois?addr={addr} HTTP/1.0\r\nHost: local-tailscaled.sock\r\nConnection: close\r\n\r\n").ok()?;
    let mut reply = String::new();
    stream.take(262145).read_to_string(&mut reply).ok()?;
    let (head, body) = reply.split_once("\r\n\r\n")?;
    if head.split_whitespace().nth(1) != Some("200") || reply.len() > 262144 {
        return None;
    }
    let data: Value = serde_json::from_str(body).ok()?;
    let node = &data["Node"];
    let range = format!("{addr}/{}", if addr.is_ipv4() { 32 } else { 128 });
    node["Addresses"]
        .as_array()?
        .iter()
        .any(|a| a == &range)
        .then_some(())?;
    Some(field(node, "StableID").ok()?.into())
}

fn identity(
    config: &Value,
    headers: &HeaderMap,
    post: bool,
    api: bool,
) -> Result<Option<&'static str>> {
    let own = field(config, "origin")?;
    let local = config["mode"] == "local";
    let host = own.split_once("://").ok_or("origin")?.1;
    let actual = single(headers, "host")?.ok_or("host")?;
    if (actual != host && (local || actual != "localhost"))
        || headers.contains_key("tailscale-funnel-request")
    {
        return Err("host".into());
    }
    let origin = single(headers, "origin")?;
    if let Some(s) = origin {
        if s == "null"
            || !((local && s == own)
                || config["ikarus_origins"]
                    .as_str()
                    .unwrap_or("")
                    .split_whitespace()
                    .any(|v| v == s))
        {
            return Err("origin".into());
        }
    } else if post || (!local && api) {
        return Err("missing origin".into());
    }
    if local {
        return Ok(Some("local"));
    }
    let login = single(headers, "tailscale-user-login")?;
    let mac = field(config, "operator_device_id").ok();
    let phone = field(config, "operator_phone_device_id").ok();
    let id = device(config, headers);
    match login {
        Some(login) if login.eq_ignore_ascii_case(field(config, "operator")?) => (),
        None if mac.is_some() && mac == id.as_deref() => (),
        _ => return Err("operator".into()),
    }
    Ok(if id.is_none() || mac == phone {
        None
    } else if mac == id.as_deref() {
        Some("mac")
    } else if phone == id.as_deref() {
        Some("phone")
    } else {
        None
    })
}

fn response(status: u16, data: Value) -> Reply {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .header("cache-control", "no-store")
        .header("vary", "Origin")
        .header("x-content-type-options", "nosniff")
        .body(Full::new(Bytes::from(data.to_string())))
        .unwrap()
}

fn get_root(config: &Value) -> Result<Reply> {
    let mut r = Response::builder()
        .header("cache-control", "no-store")
        .header("x-content-type-options", "nosniff")
        .header("referrer-policy", "no-referrer");
    let body = if config["mode"] == "local" {
        let asset = |name| {
            crate::WEB
                .iter()
                .find(|a| a.name == name)
                .map(|a| a.raw)
                .ok_or("asset")
        };
        r = r
            .header("content-type", "text/html; charset=utf-8")
            .header("content-security-policy", asset("board/policy.txt")?);
        Bytes::from_static(asset("board/index.html")?)
    } else {
        r = r
            .header("content-type", "text/plain; charset=utf-8")
            .header(
                "content-security-policy",
                "default-src 'none'; frame-ancestors 'none'",
            );
        let mut origins = config["ikarus_origins"]
            .as_str()
            .unwrap_or("")
            .split_whitespace();
        let first = origins.clone().next();
        match origins.find(|url| url.contains("://ikarus.")).or(first) {
            Some(url) => Bytes::from(format!("Answer questions in the Star Map: {url}/\n")),
            None => Bytes::from_static(b"Answer questions in the Star Map.\n"),
        }
    };
    Ok(r.body(Full::new(body))?)
}

fn route(config: &Value, parts: hyper::http::request::Parts, body: Bytes) -> Result<Reply> {
    let path = parts.uri.path();
    let post = parts.method == "POST";
    let h = &parts.headers;
    let source = identity(config, h, post, path != "/")?;
    if parts.uri.query().is_some() || (!post && parts.method != "GET") {
        return Ok(response(404, json!({})));
    }
    if !post && path == "/" {
        return get_root(config);
    }
    if !post
        && config["mode"] == "local"
        && let Some((kind, bytes)) = super::dil::asset(path)
    {
        let mut r = Response::builder()
            .header("content-type", kind)
            .header("cache-control", "no-cache")
            .header("x-content-type-options", "nosniff");
        if path == "/dil/frame.html" {
            r = r.header("content-security-policy", super::dil::FRAME_POLICY);
        } else if path == super::dil::RENDERER {
            r = r.header("content-encoding", "gzip");
        }
        return Ok(r.body(Full::new(Bytes::from_static(bytes)))?);
    }
    let mut db = store::open(config)?;
    let (code, data) = if !post && path == "/api/questions" {
        let mut page = json!({"device":source.unwrap_or("none"),"questions":store::opened(&db)?});
        if !config["planets"].is_null() {
            page["planets"] = config["planets"].clone();
        }
        (200, page)
    } else if !post && actions::valid(path, "/api/image/[1-9][0-9]{0,8}/[1-9]") {
        let (id, pos) = path[11..].split_once('/').ok_or("image")?;
        let (id, pos) = (id.parse::<i64>()?, pos.parse::<i64>()?);
        match db.query_row("SELECT type,data FROM image JOIN question USING(number) WHERE number=? AND position=? AND answer IS NULL",[id,pos],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Vec<u8>>(1)?))){
            Ok((kind,data))=>(200,json!({"type":kind,"data":BASE64_STANDARD.encode(data),"number":id,"position":pos})),
            Err(_)=>(404,json!({"error":"missing image"}))
        }
    } else if post && actions::valid(path, "/api/(answer|remove)/[1-9][0-9]{0,8}") {
        let id = path.rsplit('/').next().unwrap().parse()?;
        let remove = path.starts_with("/api/remove/");
        let mut apply = || -> Result<Value> {
            if single(h, "content-type")?.unwrap_or("").split(';').next()
                != Some("application/x-www-form-urlencoded")
                || single(h, "content-length")?
                    .ok_or("length")?
                    .parse::<usize>()?
                    != body.len()
            {
                return Err("form".into());
            }
            let fields: answers::Fields = serde_urlencoded::from_bytes(&body)?;
            if fields.len() > 8
                || (config["actions"] == false && fields.iter().any(|(k, _)| k == "action"))
            {
                return Err("fields".into());
            }
            if remove
                && h.contains_key("tailscale-user-login")
                && field(config, "operator_phone_device_id").is_ok()
                && source != Some("phone")
            {
                return Err("device".into());
            }
            store::submit(&mut db, id, remove, &fields, source)
        };
        match apply() {
            Ok(v) => (200, v),
            Err(_) => (400, json!({"error":"invalid answer","number":id})),
        }
    } else {
        (404, json!({}))
    };
    let mut r = response(code, data);
    if let Some(origin) = h.get("origin") {
        r.headers_mut()
            .insert("access-control-allow-origin", origin.clone());
    }
    Ok(r)
}

pub(super) async fn handle(config: Arc<Value>, req: Request<Incoming>) -> Reply {
    let (parts, body) = req.into_parts();
    let Ok(data) = Limited::new(body, 16384).collect().await else {
        return response(413, json!({}));
    };
    tokio::task::spawn_blocking(move || route(&config, parts, data.to_bytes()))
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_else(|| response(403, json!({"error":"board refused request"})))
}
