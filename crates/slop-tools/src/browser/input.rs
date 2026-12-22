use super::*;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::process::Stdio;
use std::sync::LazyLock;

static HOST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[a-zA-Z0-9][a-zA-Z0-9.-]*|\[[a-fA-F0-9:]+\])(?::[0-9]{1,5})?$").unwrap()
});
static TABS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^### Open tabs\n(?:- .*\n?)*").unwrap());
static TOKENS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[^\s<>"']+"#).unwrap());
const FIELD: &str = "BROWSER_FIELD_REFUSED";
const STEP: &str = "BROWSER_STEP_REFUSED";
const UNRESOLVED: &str = "BROWSER_CREDENTIAL_UNRESOLVED";

pub(super) fn address(raw: &str) -> Result<(&str, &str)> {
    if raw
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '#' | '\\'))
    {
        return Err(URL);
    }
    let base = raw.split('?').next().unwrap();
    let rest = base.strip_prefix("https://").ok_or(URL)?;
    let host = rest.split('/').next().ok_or(URL)?;
    if !HOST.is_match(host) {
        return Err(URL);
    }
    let (origin, path) = base.split_at(8 + host.len());
    Ok((origin, if path.is_empty() { "/" } else { path }))
}

pub(super) fn redact(out: &str) -> String {
    TOKENS
        .replace_all(&TABS.replace_all(out, ""), |caps: &regex::Captures<'_>| {
            let token = &caps[0];
            let tail = token.find(['?', '#']).filter(|i| {
                token[*i..].contains('=') || token.starts_with('/') || token[..*i].contains("://")
            });
            match tail {
                Some(i) => format!(
                    "{}?hidden{}",
                    &token[..i],
                    &token[token.trim_end_matches([')', ']']).len()..]
                ),
                None => token.to_owned(),
            }
        })
        .into_owned()
}

fn step(raw: &str, fill: bool, code: Option<&str>, sensitive: &mut Vec<Value>) -> Result<Value> {
    let data: Value = serde_json::from_str(raw).map_err(|_| STEP)?;
    let map = data.as_object().ok_or(STEP)?;
    if map
        .keys()
        .any(|k| !matches!(k.as_str(), "url" | "frame" | "fields" | "submit"))
    {
        return Err(STEP);
    }
    let (origin, path) = address(data["url"].as_str().ok_or(STEP)?)?;
    let submit = data["submit"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 1024)
        .ok_or(STEP)?;
    let mut result = json!({"origin":origin,"path":path,"submit":submit});
    if let Some(frame) = map.get("frame") {
        let (origin, path) = address(frame.as_str().ok_or(STEP)?)?;
        result["frame"] = json!({"origin":origin,"path":path});
    }
    let pairs = data["fields"]
        .as_array()
        .filter(|a| (1..=2).contains(&a.len()))
        .ok_or(FIELD)?;
    let mut fields = vec![];
    for pair in pairs {
        if pair.as_array().is_none_or(|a| a.len() != 2) {
            return Err(FIELD);
        }
        let var = pair[1].as_str().ok_or(FIELD)?;
        let types = match var {
            "BROWSER_LOGIN_USERNAME" => json!(["text", "email"]),
            "BROWSER_LOGIN_PASSWORD" => json!(["password"]),
            "BROWSER_LOGIN_OTP" => json!(["text", "tel", "number", "password"]),
            _ => return Err(FIELD),
        };
        let otp = var == "BROWSER_LOGIN_OTP";
        let names = match &pair[0] {
            Value::String(_) => std::slice::from_ref(&pair[0]),
            Value::Array(a) if otp && matches!(a.len(), 2 | 3 | 4 | 6 | 8) => a.as_slice(),
            _ => return Err(FIELD),
        };
        let value = if !fill {
            String::new()
        } else if otp && let Some(s) = code {
            s.to_owned()
        } else {
            env::var(var).map_err(|_| UNRESOLVED)?
        };
        if fill && (value.is_empty() || value.starts_with("op://") || value.len() > 16384) {
            return Err(UNRESOLVED);
        }
        if fill
            && otp
            && (!matches!(value.len(), 6 | 8) || !value.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err("BROWSER_OTP_REFUSED");
        }
        if !value.len().is_multiple_of(names.len()) {
            return Err(FIELD);
        }
        let width = value.len() / names.len();
        for (i, name) in names.iter().enumerate() {
            let limit = if names.len() == 1 { 1024 } else { 128 };
            if name
                .as_str()
                .is_none_or(|s| s.is_empty() || s.len() > limit)
            {
                return Err(FIELD);
            }
            if var != "BROWSER_LOGIN_USERNAME" {
                sensitive.push(name.clone())
            }
            fields
                .push(json!({"selector":name,"types":types,"value":&value[i*width..(i+1)*width]}));
        }
    }
    result["fields"] = Value::Array(fields);
    Ok(result)
}

impl Browser {
    pub(crate) fn steps(&mut self, raw: &[&str], fill: bool, code: Option<&str>) -> Result<Value> {
        if self.orca() {
            return Err("BROWSER_PLAYWRIGHT_REQUIRED");
        }
        if !(1..=4).contains(&raw.len()) {
            return Err(STEP);
        }
        let mut selectors = vec![];
        let mut steps = raw
            .iter()
            .map(|s| step(s, fill, code, &mut selectors))
            .collect::<Result<Vec<_>>>()?;
        if fill {
            self.owner["credential_fields"] = Value::Array(selectors);
            self.save()?;
        } else {
            steps.truncate(1)
        }
        let response =
            self.request(json!({"action":if fill{"fill"}else{"check"},"steps":steps}))?;
        if !matches!(
            response["result"].as_str(),
            Some("BROWSER_BLOCKED" | "BROWSER_LOGIN_SUBMITTED" | "BROWSER_FILL_READY")
        ) {
            return Err(BLOCKED);
        }
        Ok(response)
    }

    pub(super) fn request(&self, mut payload: Value) -> Result<Value> {
        let runtime = self.runtime()?;
        let sockets = runtime.join("sockets/browser");
        let found = match fs::read_dir(sockets) {
            Ok(entries) => entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|s| s == "sock") && answers(p))
                .collect::<Vec<_>>(),
            Err(e) if e.kind() == ErrorKind::NotFound => vec![],
            Err(_) => return Err(BLOCKED),
        };
        let socket = match found.as_slice() {
            [] => return Err(LOST),
            [socket] => socket,
            _ => return Err(BLOCKED),
        };
        payload["socket"] = json!(socket);
        payload["own"] = self.owner["own"].clone();
        payload["library"] = json!(playwright::library()?);
        let work = tempfile::tempdir_in(&self.root).map_err(|e| refuse(&self.root, e))?;
        for (name, src) in [
            (
                "input.cjs",
                include_str!("../../../../assets/browser/input.cjs"),
            ),
            (
                "posts.cjs",
                include_str!("../../../../assets/browser/posts.cjs"),
            ),
        ] {
            fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(work.path().join(name))
                .and_then(|mut f| f.write_all(src.as_bytes()))
                .map_err(|e| refuse(work.path(), e))?;
        }
        let mut cmd = playwright::node(&self.root)?;
        cmd.arg(work.path().join("input.cjs"));
        let raw = serde_json::to_vec(&payload).map_err(|_| STEP)?;
        if raw.len() > 262144 {
            return Err(STEP);
        }
        let bytes = exchange(&mut cmd, &raw, Duration::from_secs(60)).map_err(|_| BLOCKED)?;
        serde_json::from_slice(&bytes).map_err(|_| BLOCKED)
    }
}

// A killed keeper leaves its socket file. Any other error, or no answer in time, counts as live.
fn answers(socket: &Path) -> bool {
    let (send, receive) = std::sync::mpsc::channel();
    let socket = socket.to_owned();
    // A full queue blocks the connect, and this thread ends with the command.
    std::thread::spawn(move || send.send(UnixStream::connect(socket)));
    let gone = [ErrorKind::ConnectionRefused, ErrorKind::NotFound];
    !matches!(receive.recv_timeout(Duration::from_secs(2)), Ok(Err(e)) if gone.contains(&e.kind()))
}

pub(crate) fn exchange(cmd: &mut Cmd, raw: &[u8], timeout: Duration) -> std::io::Result<Vec<u8>> {
    use rustix::process::{Pid, Signal, kill_process_group};
    use std::{os::fd::OwnedFd, os::unix::process::CommandExt, time::Instant};
    let (mut client, server) = UnixStream::pair()?;
    let (mut reader, writer) = UnixStream::pair()?;
    let deadline = Instant::now() + timeout;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|t| !t.is_zero())
            .ok_or(std::io::Error::from(ErrorKind::TimedOut))
    };
    let mut child = cmd
        .process_group(0)
        .stdin(OwnedFd::from(server))
        .stdout(OwnedFd::from(writer))
        .stderr(Stdio::null())
        .spawn()?;
    cmd.stdin(Stdio::null()).stdout(Stdio::null());
    let result = (|| -> std::io::Result<Vec<u8>> {
        let mut pending = raw;
        while !pending.is_empty() {
            client.set_write_timeout(Some(remaining()?))?;
            let n = client.write(pending)?;
            if n == 0 {
                return Err(ErrorKind::WriteZero.into());
            }
            pending = &pending[n..];
        }
        client.shutdown(std::net::Shutdown::Write)?;
        let mut bytes = vec![];
        let mut buf = [0; 8192];
        loop {
            reader.set_read_timeout(Some(remaining()?))?;
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if bytes.len() + n > 262144 {
                return Err(ErrorKind::FileTooLarge.into());
            }
            bytes.extend_from_slice(&buf[..n]);
        }
        while child.try_wait()?.is_none() {
            std::thread::sleep(remaining()?.min(Duration::from_millis(5)));
        }
        Ok(bytes)
    })();
    if result.is_err() {
        let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
    }
    let status = child.wait()?;
    if result.is_ok() && !status.success() {
        return Err(ErrorKind::InvalidData.into());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_origins_with_no_userinfo_are_accepted() {
        for url in [
            "http://localhost/",
            "https://a@b/",
            "https://a\\b/",
            "https://b\n/",
            "https://a/#fragment",
        ] {
            assert!(address(url).is_err());
        }
        assert_eq!(
            address("https://example.test/a?b=c"),
            Ok(("https://example.test", "/a"))
        );
        assert_eq!(redact("[link](rel?param=value)"), "[link](rel?hidden)");
        assert_eq!(
            redact("### Open tabs\n- hidden\nhttps://example.test/?q=test /path#anchor"),
            "https://example.test/?hidden /path?hidden"
        );
    }
    #[test]
    fn split_codes_require_equal_parts_and_numeric_input() {
        let raw = r##"{"url":"https://example.test/","fields":[[["#a","#b","#c"],"BROWSER_LOGIN_OTP"]],"submit":"button"}"##;
        let mut selectors = vec![];
        let result = step(raw, true, Some("000000"), &mut selectors).unwrap();
        assert_eq!(selectors.len(), 3);
        assert!(
            result["fields"]
                .as_array()
                .unwrap()
                .iter()
                .all(|field| field["value"].as_str().unwrap().len() == 2)
        );
        for invalid in ["00000000", "invalid", "１２３", "op://test"] {
            assert!(step(raw, true, Some(invalid), &mut vec![]).is_err());
        }
    }
    #[test]
    fn deadline_covers_child_that_has_closed_stdout() {
        let mut cmd = Cmd::new("sh");
        cmd.args(["-c", "exec 1>&-; sleep 10"]);
        assert!(exchange(&mut cmd, b"", Duration::from_millis(100)).is_err());
    }
}
