use super::{Result, SETTLE, arg, body, id, orca, push, route, send_once};
use clap::ArgMatches;
use serde_json::{Value, json};
use slop_core::api::state;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::time::Duration;

pub(super) fn workspace(path: &str) -> Result<()> {
    if path.len() > 4096
        || path.chars().any(char::is_control)
        || !path.starts_with('/')
        || path[1..].split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        return Err("invalid workspace path");
    }
    Ok(())
}

fn inspect(args: &[&str]) -> Result<Value> {
    let (code, mut v) = orca(args, "", Duration::from_secs(15))?;
    if code != 0 || v["ok"] != true || v["result"]["truncated"] == true {
        return Err("unable to verify rostered worker terminals from Orca");
    }
    Ok(v["result"].take())
}

fn roster(file: &str, host: &str, ws: &str, to: &str) -> Result<()> {
    let data: Value = state::load(Path::new(file)).map_err(|_| "invalid watch roster")?;
    if !data["workers"]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v["host"] == host && v["workspace"] == ws))
    {
        return Err("workspace and host are not in the bot roster");
    }
    let mut args = vec!["terminal", "list"];
    if host != "local" {
        args.extend(["--environment", host])
    }
    let path = format!("path:{ws}");
    args.extend(["--worktree", &path, "--json"]);
    let result = inspect(&args)?;
    let terminals = result["terminals"]
        .as_array()
        .ok_or("invalid terminal list")?;
    let found = |handle: &str| {
        id(handle, "term_")
            && terminals
                .iter()
                .any(|v| v["worktreePath"] == ws && v["handle"] == handle)
    };
    if let Some(run) = to.strip_prefix("run:") {
        let details = inspect(&["orchestration", "run-show", "--id", run, "--full", "--json"])?;
        let record = &details["run"];
        if record["id"] == run
            && record.get("legacy").is_none_or(|v| v == 0)
            && record["coordinator_handle"].as_str().is_some_and(found)
        {
            return Ok(());
        }
    } else if found(to) {
        return Ok(());
    }
    Err("recipient --to does not belong to the rostered workspace")
}

const NOTE_LIMIT: usize = 8192;

struct Note<'a> {
    path: &'a Path,
    before: Option<String>,
    prefix: String,
}

fn read(path: &Path) -> Result<Option<String>> {
    use rustix::fs::OFlags;
    let bad = "invalid notes file";
    let f = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(bad),
    };
    let meta = f.metadata().map_err(|_| bad)?;
    if !meta.is_file() || meta.uid() != rustix::process::getuid().as_raw() {
        return Err(bad);
    }
    let mut text = String::new();
    f.take(NOTE_LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|_| bad)?;
    if text.len() > NOTE_LIMIT {
        return Err("notes file already exceeds 8192 bytes; trim stale lines first");
    }
    Ok(Some(text))
}

impl<'a> Note<'a> {
    fn load(m: &'a ArgMatches) -> Result<Option<Self>> {
        if arg(m, "note").is_some_and(|s| s.contains(['\n', '\r'])) {
            return Err("--note must be a single line");
        }
        let Some(file) = arg(m, "note-file") else {
            return Ok(None);
        };
        let key = arg(m, "note-key")
            .filter(|s| {
                (1..=80).contains(&s.len())
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.:/-".contains(&b))
            })
            .ok_or("valid --note-key is required with --note-file")?;
        let path = Path::new(file);
        Ok(Some(Self {
            path,
            before: read(path)?,
            prefix: format!("- [{key}] "),
        }))
    }
    fn update(&self, text: &str) -> Result<String> {
        if text.contains(['\n', '\r']) {
            return Err("--note must be a single line");
        }
        let entry = format!("{}{text}\n", self.prefix);
        let mut out = String::new();
        let mut seen = false;
        for line in self.before.as_deref().unwrap_or("").lines() {
            if line.starts_with(&self.prefix) {
                if !seen {
                    out.push_str(&entry)
                }
                seen = true;
            } else {
                out.push_str(line);
                out.push('\n')
            }
        }
        if !seen {
            out.push_str(&entry)
        }
        if out.len() > NOTE_LIMIT {
            return Err("notes file would exceed 8192 bytes; trim stale lines first");
        }
        Ok(out)
    }
    fn save(&self, text: &str) -> Result<()> {
        let error = "notes update failed after send";
        let parent = self.path.parent().unwrap_or(Path::new("."));
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|_| error)?;
        temp.write_all(text.as_bytes()).map_err(|_| error)?;
        if read(self.path)? != self.before {
            return Err("notes changed during send");
        }
        temp.persist(self.path).map_err(|_| error)?;
        Ok(())
    }
}

pub(super) fn run(command: &str, m: &ArgMatches) -> Result<Value> {
    let host = arg(m, "host").ok_or("missing --host")?;
    let to = arg(m, "to").ok_or("missing --to")?;
    let mut args = vec!["orchestration", "send"];
    if host != "local" {
        if !id(to, "term_") || route(&format!("{host}:{to}"))?.0 != Some(host) {
            return Err("invalid paired recipient");
        }
        args.extend(["--on", host])
    } else if !id(to, "term_") && !to.strip_prefix("run:").is_some_and(|s| id(s, "run_")) {
        return Err("invalid local recipient");
    }
    args.extend(["--to", to, "--type", "handoff"]);
    if let Some(ws) = arg(m, "workspace") {
        workspace(ws)?
    }
    if let Some(path) = arg(m, "roster") {
        roster(
            path,
            host,
            arg(m, "workspace").ok_or("--roster check requires --workspace")?,
            to,
        )?
    }
    let note = Note::load(m)?;
    if command == "bot-ask-board" {
        return ask(m, args, note);
    }
    let subject = arg(m, "subject").ok_or("missing --subject")?;
    let message = body(m)?;
    let update = note
        .as_ref()
        .map(|n| n.update(arg(m, "note").ok_or("--note must be a single line")?))
        .transpose()?;
    super::finish_args(m, subject, &mut args)?;
    let mut receipt = json!({"note_updated":false});
    let clear = command == "bot-clear-push";
    if clear {
        let (failure, checks) = push::check(m, host, subject, &message)?;
        if let Some(hint) = failure {
            return Ok(
                json!({"ok":false,"cleared":false,"sent":false,"checks":checks,"error":format!("Nothing sent. {hint}")}),
            );
        }
        receipt["checks"] = checks;
    }
    let mut sent = send_once(&args, arg(m, "retry-request"), &message, SETTLE);
    receipt["request_id"] = sent["send_request_id"].take();
    sent.as_object_mut().unwrap().remove("send_request_id");
    receipt
        .as_object_mut()
        .unwrap()
        .append(sent.as_object_mut().unwrap());
    receipt["ok"] = json!(receipt["sent"] == true);
    if clear {
        receipt["cleared"] = json!(receipt["sent"] == true);
    }
    if receipt["sent"] == true
        && let (Some(note), Some(text)) = (note, update)
    {
        match note.save(&text) {
            Ok(()) => receipt["note_updated"] = true.into(),
            Err(e) => {
                receipt["error"] = e.into();
                receipt["note_error"] = e.into();
                receipt["ok"] = false.into()
            }
        }
    }
    Ok(receipt)
}

fn ask<'a>(m: &'a ArgMatches, mut args: Vec<&'a str>, note: Option<Note>) -> Result<Value> {
    let run = arg(m, "run").ok_or("missing --run")?;
    if !matches!(route(run), Ok((None, _, true))) {
        return Err("expected a bot address");
    }
    let subject = arg(m, "worker-subject").ok_or("missing --worker-subject")?;
    let raw = super::read_body(None, arg(m, "question-json"))?;
    let q: Value = serde_json::from_str(&raw).map_err(|_| "invalid board question")?;
    let suffix = arg(m, "note")
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| q["title"].as_str().unwrap_or("").chars().take(80).collect());
    let mut receipt = crate::board::question(m, q)?;
    let n = &receipt["number"];
    let board = receipt["board"].as_str().ok_or("missing board")?;
    let url = receipt["url"].as_str().ok_or("missing url")?;
    let mut line = format!("Board #{n} ({board}) {url}");
    if !suffix.is_empty() {
        line.push_str(" | ");
        line.push_str(&suffix)
    }
    let message = format!("Posted on decision board as #{n} ({board}): {url}");
    args.extend(["--subject", subject, "--body-file", "-", "--json", "--full"]);
    let mut sent = send_once(&args, None, &message, SETTLE);
    receipt
        .as_object_mut()
        .unwrap()
        .append(sent.as_object_mut().unwrap());
    receipt["ok"] = json!(receipt["sent"] == true);
    receipt["note_updated"] = false.into();
    if let Some(note) = note {
        match note.update(&line).and_then(|text| note.save(&text)) {
            Ok(()) => receipt["note_updated"] = true.into(),
            Err(e) => {
                if receipt["ok"] == true {
                    receipt["error"] = e.into()
                }
                receipt["note_error"] = e.into();
                receipt["ok"] = false.into();
            }
        }
    }
    Ok(receipt)
}
