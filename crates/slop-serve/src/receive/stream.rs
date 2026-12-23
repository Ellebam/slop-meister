use super::{
    LIMIT, publish, reason,
    snapshot::{project, text},
    target,
};
use crate::board::Result;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    sync::mpsc::{SyncSender, sync_channel},
    thread,
    time::{Duration, Instant},
};

const FRAME: Duration = Duration::from_secs(10);
const IDLE: Duration = Duration::from_secs(60);
enum Message {
    Input(Vec<u8>),
    Show(Value),
    End,
}

fn connect(addr: SocketAddr) -> Result<TcpStream> {
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    s.set_read_timeout(Some(Duration::from_secs(40)))?;
    Ok(s)
}

/// `reason` is empty when the session opened.
fn report(addr: SocketAddr, name: &str, id: &str, reason: &str) -> Result<()> {
    let mut s = connect(addr)?;
    let body = json!({"reqId":id,"ok":reason.is_empty(),"reason":reason}).to_string();
    write!(
        s,
        "POST /api/sender-result HTTP/1.0\r\nHost: {addr}\r\nX-Ikarus-Sender: {name}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.read_exact(&mut [0u8; 1])?;
    Ok(())
}

fn commands(addr: SocketAddr, name: &str, tx: &SyncSender<Message>) -> Result<()> {
    let mut s = connect(addr)?;
    // HTTP/1.0 keeps the event stream unchunked on both viewers.
    write!(
        s,
        "GET /api/sender-commands?sender={name} HTTP/1.0\r\nHost: {addr}\r\n\r\n"
    )?;
    let mut input = BufReader::new(s);
    let mut line = String::new();
    let mut show = false;
    let mut headers = true;
    let mut first = true;
    loop {
        line.clear();
        let size = input.by_ref().take(16385).read_line(&mut line)?;
        if size == 0 || size > 16384 {
            return Err("command stream closed".into());
        }
        let row = line.trim();
        if first && row.split_whitespace().nth(1) != Some("200") {
            return Err("viewer refused".into());
        }
        first = false;
        if headers {
            headers = !row.is_empty();
            continue;
        }
        if show && let Some(data) = row.strip_prefix("data:") {
            tx.send(Message::Show(serde_json::from_str(data)?))?;
        }
        show = row == "event: show";
    }
}

pub(crate) fn request_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

pub(super) fn run(dir: &Path, name: &str, stream: bool) -> Result<()> {
    let url = env::var("IKARUS_VIEWER_URL").unwrap_or_else(|_| "http://127.0.0.1:8790".into());
    let addr = url
        .trim_end_matches('/')
        .strip_prefix("http://")
        .and_then(|s| s.parse::<SocketAddr>().ok())
        .filter(|s| s.ip() == std::net::Ipv4Addr::LOCALHOST && s.port() != 0);
    let (tx, rx) = sync_channel(4);
    let input = tx.clone();
    thread::spawn(move || {
        let mut buf = [0; 8192];
        let mut stdin = io::stdin().lock();
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 {
                let _ = input.send(Message::End);
                return;
            }
            if input.send(Message::Input(buf[..n].to_vec())).is_err() {
                return;
            }
        }
    });
    let (output, lines) = sync_channel::<String>(1);
    let (sent, ack) = sync_channel(1);
    thread::spawn(move || {
        for line in lines {
            if writeln!(io::stdout(), "{line}").is_err() || sent.send(()).is_err() {
                break;
            }
        }
    });
    let send = |line| -> Result<()> {
        output.send(line)?;
        ack.recv_timeout(FRAME)?;
        Ok(())
    };
    let mut previous = Value::Null;
    let mut pending = HashMap::new();
    let mut started = false;
    let mut frame = Vec::new();
    let mut deadline = Instant::now() + if stream { IDLE } else { FRAME };
    loop {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return Err("deadline".into());
        };
        let message = rx.recv_timeout(left)?;
        pending.retain(|_, until| *until > Instant::now());
        match message {
            Message::End => {
                if !stream {
                    let snapshot = project(&serde_json::from_slice(&frame)?, name, &Value::Null)?;
                    publish(dir, name, &snapshot)?;
                    send("Snapshot accepted unreleased".into())?;
                } else if !frame.is_empty() {
                    return Err("incomplete frame".into());
                }
                return Ok(());
            }
            Message::Show(data) => {
                let Some(addr) = addr else { continue };
                let id = text(&data["reqId"]);
                let node = text(&data["host"]);
                let term = text(&data["handle"]);
                if !request_id(id) || pending.contains_key(id) {
                    continue;
                }
                let refused = target(dir, node, term).err();
                if let Some(reason) = refused.or((pending.len() >= 8).then_some("busy")) {
                    let _ = report(addr, name, id, reason);
                    continue;
                }
                pending.insert(id.to_owned(), Instant::now() + FRAME);
                send(format!("Show {id} {node} {term}"))?;
            }
            Message::Input(bytes) => {
                for part in bytes.split_inclusive(|b| stream && *b == b'\n') {
                    let done = stream && part.ends_with(b"\n");
                    if stream && frame.is_empty() {
                        deadline = Instant::now() + FRAME
                    }
                    frame.extend_from_slice(&part[..part.len() - usize::from(done)]);
                    if frame.len() > LIMIT {
                        return Err("size".into());
                    }
                    if !done {
                        continue;
                    }
                    deadline = Instant::now() + IDLE;
                    if frame.is_empty() {
                        continue;
                    }
                    if let Some(result) = frame.strip_prefix(b"ShowResult ") {
                        let (id, answer) = std::str::from_utf8(result)?
                            .split_once(' ')
                            .ok_or("result")?;
                        // An older sender gives no reason.
                        let why = match answer.split_once(' ') {
                            None if answer == "ok" => "",
                            None if answer == "fail" => "failed",
                            Some(("fail", why)) => reason(why),
                            _ => return Err("result".into()),
                        };
                        if !request_id(id) {
                            return Err("result".into());
                        }
                        if pending.remove(id).is_some()
                            && let Some(addr) = addr
                        {
                            let _ = report(addr, name, id, why);
                        }
                    } else {
                        let input: Value = serde_json::from_slice(&frame)?;
                        let snapshot = project(&input, name, &previous)?;
                        publish(dir, name, &snapshot)?;
                        send(format!(
                            "Snapshot accepted unreleased {}",
                            snapshot["sequence"]
                        ))?;
                        previous = snapshot;
                        if !started
                            && input["showReady"] == true
                            && let Some(addr) = addr
                        {
                            started = true;
                            let name = name.to_owned();
                            let tx = tx.clone();
                            thread::spawn(move || {
                                loop {
                                    let _ = commands(addr, &name, &tx);
                                    thread::sleep(Duration::from_secs(2))
                                }
                            });
                        }
                    }
                    frame.clear();
                }
            }
        }
    }
}
