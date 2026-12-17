use super::{Client, Endpoint, LOST, Result, TEXT, arg, transport};
use base64::prelude::*;
use clap::ArgMatches;
use serde_json::{Value, json};
use slop_core::api::boardwire::Question;
use std::io::Read;

fn image(path: &str) -> Result<String> {
    let bytes = transport::read(path.as_ref(), 1024 * 1024, false)?;
    if png(&bytes) || jpeg(&bytes) {
        return Ok(BASE64_STANDARD.encode(bytes));
    }
    Err("expected complete PNG or JPEG")
}

fn png(data: &[u8]) -> bool {
    let Some(mut tail) = data.strip_prefix(b"\x89PNG\r\n\x1a\n") else {
        return false;
    };
    let mut pixels = false;
    if tail.get(4..8) != Some(b"IHDR") {
        return false;
    }
    while tail.len() >= 12 {
        let end = 8 + u32::from_be_bytes(tail[..4].try_into().unwrap()) as usize;
        if end + 4 > tail.len() {
            return false;
        }
        let mut crc = flate2::Crc::new();
        crc.update(&tail[4..end]);
        if tail[end..end + 4] != crc.sum().to_be_bytes() {
            return false;
        }
        match &tail[4..8] {
            b"IDAT" => pixels = true,
            b"IEND" => return pixels && tail.len() == end + 4,
            _ => (),
        }
        tail = &tail[end + 4..];
    }
    false
}

fn jpeg(data: &[u8]) -> bool {
    let Some(mut tail) = data.strip_prefix(b"\xff\xd8") else {
        return false;
    };
    let mut frame = false;
    while let [255, marker, hi, lo, ..] = tail {
        let end = 2 + u16::from_be_bytes([*hi, *lo]) as usize;
        if *marker == 0xda {
            return frame && tail.len() > end + 2 && tail.ends_with(b"\xff\xd9");
        }
        frame |= matches!(marker, 0xc0..=0xc2);
        let Some(next) = tail.get(end..) else {
            return false;
        };
        tail = next;
    }
    false
}

pub(super) fn stdin(m: &ArgMatches) -> Result<Value> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(TEXT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read question")?;
    if bytes.len() as u64 > TEXT {
        return Err("board question too large");
    }
    let mut q: Value = serde_json::from_slice(&bytes).map_err(|_| "invalid board question")?;
    if let Some(paths) = m.get_many::<String>("image") {
        if paths.len() > 4 || !q.is_object() {
            return Err("invalid board images");
        }
        q["images"] = paths.map(|s| image(s)).collect::<Result<Vec<_>>>()?.into();
    }
    question(m, q)
}

pub(crate) fn question(m: &ArgMatches, mut q: Value) -> Result<Value> {
    if q["actions"].as_array().is_some_and(|a| a.len() >= 2) {
        q["approve_all"] = true.into()
    }
    serde_json::from_value::<Question>(q.clone()).map_err(|_| "invalid board question")?;
    let request = json!({"op":"post","question":q});
    Client::new(m)?.post(request, arg(m, "board").is_none())
}

fn comparable(mut value: Value) -> Result<Value> {
    let object = value.as_object_mut().ok_or(LOST)?;
    object.remove("number");
    object.remove("state");
    if value["plot"] == "" {
        value.as_object_mut().unwrap().remove("plot");
    }
    for key in ["context", "recommendation"] {
        if value.get(key).is_none() {
            value[key] = "".into()
        }
    }
    if value.get("options").is_none() {
        value["options"] = json!([])
    }
    if let Some(actions) = value["actions"].as_array_mut() {
        for action in actions {
            let fields = action.as_object_mut().ok_or(LOST)?;
            fields.remove("command");
            fields.entry("text").or_insert(json!(""));
        }
    }
    Ok(value)
}

impl Client<'_> {
    pub(super) fn reconcile(&self, req: &Value) -> Result<Value> {
        let list = self.ask(json!({"op":"list"})).map_err(|_| LOST)?;
        let mut expected = req["question"].clone();
        if let Some(plot) = req.get("plot") {
            expected["plot"] = plot.clone()
        }
        if expected["images"].as_array().is_some_and(|a| !a.is_empty()) {
            return Err(LOST);
        }
        let expected = comparable(expected)?;
        let mut found = None;
        for row in list["questions"].as_array().ok_or(LOST)? {
            if row["state"] != "removed"
                && comparable(row.clone())? == expected
                && found.replace(&row["number"]).is_some()
            {
                return Err(LOST);
            }
        }
        let number = found.ok_or(LOST)?;
        // The list has no URL. Only the same idempotent request can recover it.
        let receipt = self.ask(req.clone()).map_err(|_| LOST)?;
        if receipt["number"] != *number {
            return Err(LOST);
        }
        Ok(receipt)
    }

    pub(super) fn post(mut self, req: Value, fallback: bool) -> Result<Value> {
        if fallback && matches!(self.endpoint, Endpoint::Remote(..)) {
            match self.ask(json!({"op":"list"})) {
                Ok(_) => (),
                Err(transport::DOWN) => self.endpoint = Endpoint::Local,
                Err(e) => return Err(e),
            }
        }
        let mut result = match self.ask(req.clone()) {
            Err(transport::DOWN) if fallback && matches!(self.endpoint, Endpoint::Socket(_)) => {
                self.endpoint = Endpoint::Local;
                self.ask(req.clone())
            }
            other => other,
        };
        if let Err(LOST) = result {
            result = self.reconcile(&req)
        }
        let mut receipt = result?;
        receipt["board"] = self.endpoint.name().into();
        Ok(receipt)
    }
}
