use super::{CONFIG, POST, REPLY, Result, field, settings};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub(crate) fn call(config: &Value, request: &Value) -> Result<Value> {
    let mut bytes = serde_json::to_vec(request)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > POST {
        return Err("request limit".into());
    }
    let Ok(mut stream) = UnixStream::connect(field(config, "agent_socket")?) else {
        return Ok(json!({"error":"the decision board is unavailable","unreachable":true}));
    };
    let deadline = Some(Duration::from_secs(15));
    stream.set_read_timeout(deadline)?;
    stream.set_write_timeout(deadline)?;
    stream.write_all(&bytes)?;
    let mut line = vec![];
    BufReader::new(stream.take(REPLY as u64)).read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Err("incomplete".into());
    }
    let reply: Value = serde_json::from_slice(&line)?;
    if !reply.is_object() {
        return Err("invalid reply".into());
    }
    Ok(reply)
}

pub(crate) fn request(args: &clap::ArgMatches) -> Result<()> {
    let config = settings(
        args.get_one::<String>("config")
            .map_or(CONFIG, String::as_str)
            .as_ref(),
    )?;
    let mut line = vec![];
    std::io::stdin()
        .lock()
        .take(POST + 1)
        .read_until(b'\n', &mut line)?;
    if line.len() as u64 > POST {
        return Err("limit".into());
    }
    let reply = serde_json::from_slice(&line)
        .ok()
        .and_then(|r| call(&config, &r).ok())
        .unwrap_or_else(|| json!({"error":"the board did not answer"}));
    println!("{reply}");
    Ok(())
}
