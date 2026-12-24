use super::{Result, actions, field};
use base64::prelude::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use slop_core::api::{boardwire::Question, hex, validate};
use std::io::Read;

pub(super) fn text(s: &str, limit: usize, required: bool) -> Result<&str> {
    if s.chars().count() > limit || s.contains('\0') || (required && s.trim().is_empty()) {
        return Err("invalid text".into());
    }
    Ok(s.trim())
}

fn picture(data: &[u8]) -> Result<&'static str> {
    if let Some(mut tail) = data.strip_prefix(b"\x89PNG\r\n\x1a\n") {
        let mut first = true;
        let mut pixels = false;
        while tail.len() >= 12 {
            let end = u32::from_be_bytes(tail[..4].try_into()?) as usize + 8;
            if end + 4 > tail.len() {
                break;
            }
            let mut crc = flate2::Crc::new();
            crc.update(&tail[4..end]);
            if crc.sum().to_be_bytes() != tail[end..end + 4] {
                break;
            }
            let kind = &tail[4..8];
            if first && kind != b"IHDR" {
                break;
            }
            first = false;
            pixels |= kind == b"IDAT";
            tail = &tail[end + 4..];
            if kind == b"IEND" && pixels && tail.is_empty() {
                return Ok("image/png");
            }
        }
    }
    if let Some(mut tail) = data.strip_prefix(b"\xff\xd8") {
        let mut frame = false;
        while tail.len() >= 4 && tail[0] == 255 {
            let end = 2 + u16::from_be_bytes(tail[2..4].try_into()?) as usize;
            if end > tail.len() {
                break;
            }
            if tail[1] == 0xda {
                if frame && end + 2 < tail.len() && tail.ends_with(b"\xff\xd9") {
                    return Ok("image/jpeg");
                }
                break;
            }
            frame |= matches!(tail[1], 0xc0..=0xc2);
            tail = &tail[end..];
        }
    }
    Err("invalid image".into())
}

fn input(spec: &Value, count: usize) -> Result<()> {
    let n = spec.as_object().ok_or("input")?.len();
    match field(spec, "type")? {
        "multiple" | "rank" if n == 1 && count >= 2 => Ok(()),
        "number" | "range" if count == 0 && n == 3 => {
            let low = spec["min"].as_i64().ok_or("min")?;
            let high = spec["max"].as_i64().ok_or("max")?;
            if low >= -1_000_000 && high <= 1_000_000 && low < high && high - low <= 100 {
                return Ok(());
            }
            Err("invalid slider".into())
        }
        _ => Err("invalid input".into()),
    }
}

fn table(mut spec: Value) -> Result<Value> {
    let cols = spec["headers"].as_array().ok_or("headers")?.len();
    let rows = spec["rows"].as_array().ok_or("rows")?.len();
    if spec.as_object().unwrap().len() != 2 || !(1..=4).contains(&cols) || !(1..=6).contains(&rows)
    {
        return Err("invalid table".into());
    }
    for i in 0..=rows {
        let row = if i == 0 {
            &mut spec["headers"]
        } else {
            &mut spec["rows"][i - 1]
        };
        for cell in row
            .as_array_mut()
            .filter(|r| r.len() == cols)
            .ok_or("row")?
        {
            *cell = json!(text(cell.as_str().ok_or("cell")?, 200, i == 0)?);
        }
    }
    Ok(spec)
}

fn details(q: &mut Question, plot: &str) -> Result<Value> {
    let mut d = json!({});
    if !plot.is_empty() {
        if !validate::is_slug(plot, usize::MAX) {
            return Err("invalid planet".into());
        }
        d["plot"] = json!(plot)
    }
    if let Some(spec) = q.input.take() {
        d["input"] = Value::Object(spec);
        input(&d["input"], q.options.len())?;
    }
    if let Some(t) = q.table.take() {
        d["table"] = table(Value::Object(t))?
    }
    if let Some(list) = q.actions.take() {
        if !q.options.is_empty() || d.get("input").is_some() || !(1..=3).contains(&list.len()) {
            return Err("invalid actions".into());
        }
        let mut checked = vec![];
        for item in list {
            checked.push(actions::normalize(Value::Object(item))?)
        }
        // A review question goes away by itself, so it never carries another decision.
        if checked.len() > 1 && checked.iter().any(|a| a["kind"] == "review") {
            return Err("invalid actions".into());
        }
        d["actions"] = Value::Array(checked);
    }
    if let Some(flag) = q.approve_all {
        let list = d["actions"].as_array().ok_or("actions")?;
        if !flag || list.len() < 2 || list.iter().enumerate().any(|(i, a)| list[..i].contains(a)) {
            return Err("approve_all".into());
        }
        d["approve_all"] = json!(true)
    }
    Ok(d)
}

fn digest(bytes: &[u8]) -> String {
    hex::sha256(bytes)
}
// Python uses sorted compact JSON with ensure_ascii=True for its retry key.
fn key(content: Value) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    for unit in content.to_string().encode_utf16() {
        if unit < 127 {
            s.push(unit as u8 as char)
        } else {
            write!(s, "\\u{unit:04x}").unwrap()
        }
    }
    digest(s.as_bytes())
}

pub(super) fn insert(
    db: &Connection,
    run: &str,
    env: &str,
    mut q: Question,
    plot: &str,
) -> Result<i64> {
    if q.options.len() > 6 || q.images.len() > 4 {
        return Err("limit".into());
    }
    let mut d = details(&mut q, plot)?;
    let title = text(&q.title, 200, true)?;
    let context = text(&q.context, 4000, false)?;
    super::dil::check(context, &d, q.options.len(), q.images.len())?;
    let recommendation = text(&q.recommendation, 1000, false)?;
    let choices = q
        .options
        .iter()
        .map(|s| text(s, 300, true))
        .collect::<Result<Vec<_>>>()?;
    let mut parts = json!([run,env,{"title":title,"context":context,"recommendation":recommendation,"options":choices},d]);
    let mut images = vec![];
    let mut hashes = vec![];
    for image in q.images {
        let bytes = BASE64_STANDARD.decode(image)?;
        if bytes.len() > 1024 * 1024 {
            return Err("image limit".into());
        }
        hashes.push(digest(&bytes));
        images.push((picture(&bytes)?, bytes))
    }
    if !hashes.is_empty() {
        parts.as_array_mut().unwrap().push(json!(hashes))
    }
    let digest = key(parts);
    if let Some(id) = db.query_row(
        "SELECT number FROM question WHERE run=? AND environment=? AND json_extract(details,'$.key')=?",
        params![run, env, digest],
        |r| r.get(0),
    ).optional()? {
        return Ok(id);
    }
    if db.query_row(
        "SELECT count(*) FROM question WHERE answer IS NULL",
        [],
        |r| r.get::<_, i64>(0),
    )? >= 50
    {
        return Err("full".into());
    }
    d["key"] = json!(digest);
    let mut token = [0; 24];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut token)?;
    db.execute("INSERT INTO question(run,environment,title,context,recommendation,options,token,posted,details) VALUES(?,?,?,?,?,?,?,unixepoch(),?)",
       params![run,env,title,context,recommendation,serde_json::to_string(&choices)?,BASE64_URL_SAFE_NO_PAD.encode(token),d.to_string()])?;
    let id = db.last_insert_rowid();
    for (i, (kind, bytes)) in images.into_iter().enumerate() {
        db.execute(
            "INSERT INTO image VALUES(?,?,?,?)",
            params![id, i as i64 + 1, kind, bytes],
        )?;
    }
    Ok(id)
}
