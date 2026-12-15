use serde_json::{Value, json};
use std::io::{self, BufRead, Read};
use std::process::ExitCode;

const MIB: u64 = 1024 * 1024;
const MAX_FRAME: u64 = 2 * 64 * MIB;

pub fn dispatch() -> ExitCode {
    let mut line = Vec::new();
    let frame = io::stdin()
        .lock()
        .take(MAX_FRAME + 1)
        .read_until(b'\n', &mut line)
        .ok()
        .filter(|&n| n as u64 <= MAX_FRAME && line.last() == Some(&b'\n'))
        .and_then(|_| serde_json::from_slice::<Value>(&line).ok());
    let request = frame.as_ref().unwrap_or(&Value::Null);
    let id = request["request_id"]
        .as_str()
        .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    let (code, reason) = if id.is_none() || request["v"] != 1 || !request["payload"].is_object() {
        (1, "invalid_request")
    } else {
        match request["op"].as_str() {
            Some(
                "preflight" | "launch" | "slots" | "claims" | "worker_status" | "node" | "board"
                | "bloom",
            ) => {
                let max = match request["op"].as_str() {
                    Some("board") => 6 * MIB,
                    Some("bloom") => 64 * MIB,
                    _ => MIB,
                };
                if serde_json::to_vec(&request["payload"]).unwrap().len() as u64 > max {
                    (1, "payload_too_large")
                } else {
                    (78, "unavailable")
                }
            }
            _ => (1, "unknown_operation"),
        }
    };
    println!(
        "{}",
        json!({"v":1,"request_id":id,"ok":false,"exit_code":code,"error":reason})
    );
    ExitCode::from(code)
}
