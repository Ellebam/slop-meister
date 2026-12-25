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
const MAIL: &str = "BROWSER_LOGIN_MAIL_CODE";
const MAIL_WAIT: Duration = Duration::from_secs(600);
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
            "BROWSER_LOGIN_OTP" | MAIL => json!(["text", "tel", "number", "password"]),
            _ => return Err(FIELD),
        };
        let mail = var == MAIL;
        if mail {
            if pairs.len() != 1 {
                return Err(FIELD);
            }
            result["mail"] = json!(true);
        }
        let otp = mail || var == "BROWSER_LOGIN_OTP";
        let names = match &pair[0] {
            Value::String(_) => std::slice::from_ref(&pair[0]),
            Value::Array(a) if otp && matches!(a.len(), 2 | 3 | 4 | 6 | 8) => a.as_slice(),
            _ => return Err(FIELD),
        };
        let fill = fill && !mail;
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
        self.idle()?;
        if !(1..=4).contains(&raw.len()) {
            return Err(STEP);
        }
        let mut selectors = vec![];
        let mut steps = raw
            .iter()
            .map(|s| step(s, fill, code, &mut selectors))
            .collect::<Result<Vec<_>>>()?;
        if steps.iter().filter(|s| s["mail"] == true).count() > 1 {
            return Err(STEP);
        }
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
        let found = fs::read_dir(sockets)
            .map_err(|_| BLOCKED)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|s| s == "sock") && answers(p))
            .collect::<Vec<_>>();
        let [socket] = found.as_slice() else {
            return Err(LOST);
        };
        payload["socket"] = json!(socket);
        payload["own"] = self.owner["own"].clone();
        payload["library"] = json!(playwright::library()?);
        let work = tempfile::tempdir_in(&self.root).map_err(|e| refuse(&self.root, e))?;
        let mut limit = Duration::from_secs(60);
        let mail = payload["action"] == "fill"
            && (payload["steps"].as_array()).is_some_and(|a| a.iter().any(|s| s["mail"] == true));
        if mail {
            // The mark keeps other page commands out from here until the folder goes.
            fs::write(work.path().join("mail"), "").map_err(|e| refuse(work.path(), e))?;
            payload["code"] = json!({"folder":work.path(),"wait":MAIL_WAIT.as_millis() as u64,"parent":std::process::id()});
            limit = limit * 2 + MAIL_WAIT;
        }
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
        let bytes = exchange(&mut cmd, &raw, limit)
            .inspect_err(|e| eprintln!("Page helper: {e}"))
            .map_err(|_| BLOCKED)?;
        serde_json::from_slice(&bytes).map_err(|_| BLOCKED)
    }

    /// The folder of an open fill that takes a mailed code, also of one that was killed.
    pub(super) fn mailing(&self) -> Result<Vec<PathBuf>> {
        let entries = fs::read_dir(&self.root).map_err(|e| refuse(&self.root, e))?;
        let paths = entries.filter_map(|e| Some(e.ok()?.path()));
        Ok(paths.filter(|p| p.join("mail").exists()).collect())
    }

    /// Another page command could save the code in a snapshot, and another fill could take it.
    pub(super) fn idle(&self) -> Result<()> {
        if self.mailing()?.is_empty() {
            return Ok(());
        }
        Err("BROWSER_CODE_WAITING: a fill is open")
    }

    /// Hands a mailed code from standard input to this state's waiting fill. Empty input only asks.
    pub(super) fn code(&self) -> Result<Value> {
        let late = "BROWSER_CODE_NOT_WAITING";
        for folder in self.mailing()? {
            // Connected before the input is read, so the input can reach only this wait.
            let Ok(mut stream) = UnixStream::connect(folder.join("code.sock")) else {
                continue;
            };
            let mut text = vec![];
            let stdin = std::io::stdin().lock();
            stdin.take(1024).read_to_end(&mut text).map_err(|_| late)?;
            let mut reply = String::new();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            return stream
                .write_all(&text)
                .and_then(|()| stream.shutdown(std::net::Shutdown::Write))
                .and_then(|()| stream.read_to_string(&mut reply))
                .ok()
                .and_then(|_| serde_json::from_str(&reply).ok())
                .ok_or(BLOCKED);
        }
        Err(late)
    }
}

// A killed keeper leaves its socket file. Any other error counts as live.
fn answers(socket: &Path) -> bool {
    let gone = [ErrorKind::ConnectionRefused, ErrorKind::NotFound];
    !matches!(UnixStream::connect(socket), Err(e) if gone.contains(&e.kind()))
}

pub(crate) fn exchange(cmd: &mut Cmd, raw: &[u8], timeout: Duration) -> std::io::Result<Vec<u8>> {
    use rustix::event::{PollFd, PollFlags};
    use rustix::process::{Pid, Signal, kill_process_group};
    use slop_core::process::poll_fds;
    use std::{io::Error, os::fd::OwnedFd, os::unix::process::CommandExt, time::Instant};
    let (mut client, server) = UnixStream::pair()?;
    let (mut reader, writer) = UnixStream::pair()?;
    // macOS refuses a time limit on a socket whose other side has closed, so only the wait has one.
    client.set_nonblocking(true)?;
    reader.set_nonblocking(true)?;
    let start = Instant::now();
    let late = || Error::new(ErrorKind::TimedOut, "no complete answer in time");
    let ready = |fd: PollFd<'_>| match poll_fds(&mut [fd], start, timeout)? {
        true => Ok(()),
        false => Err(late()),
    };
    let mut child = cmd
        .process_group(0)
        .stdin(OwnedFd::from(server))
        .stdout(OwnedFd::from(writer))
        .stderr(Stdio::null())
        .spawn()?;
    cmd.stdin(Stdio::null()).stdout(Stdio::null());
    let mut ended = false;
    let result = (|| -> std::io::Result<Vec<u8>> {
        let mut pending = raw;
        while !pending.is_empty() {
            ready(PollFd::new(&client, PollFlags::OUT))?;
            match client.write(pending) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => pending = &pending[n..],
                // Not one byte was taken, so none goes out twice.
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e)
                    if matches!(e.kind(), ErrorKind::BrokenPipe | ErrorKind::ConnectionReset) =>
                {
                    // A helper that failed early ends right after this, and its exit says why.
                    let until = timeout.min(start.elapsed() + Duration::from_secs(1));
                    while !ended && start.elapsed() < until {
                        std::thread::sleep(Duration::from_millis(5));
                        ended = child.try_wait()?.is_some();
                    }
                    let cause = "closed before it took the whole input";
                    return Err(Error::new(ErrorKind::BrokenPipe, cause));
                }
                Err(e) => return Err(e),
            }
        }
        // macOS reports a helper that has already closed. It has had the whole input.
        if let Err(e) = client.shutdown(std::net::Shutdown::Write)
            && e.kind() != ErrorKind::NotConnected
        {
            return Err(e);
        }
        let mut bytes = vec![];
        let mut buf = [0; 8192];
        loop {
            ready(PollFd::new(&reader, PollFlags::IN))?;
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) if bytes.len() + n > 262144 => {
                    return Err(Error::new(
                        ErrorKind::FileTooLarge,
                        "the answer is too large",
                    ));
                }
                Ok(n) => bytes.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
        }
        loop {
            // The time comes first, so a helper that ended too late is refused.
            let left = timeout.checked_sub(start.elapsed());
            let left = left.filter(|t| !t.is_zero()).ok_or_else(late)?;
            if child.try_wait()?.is_some() {
                return Ok(bytes);
            }
            std::thread::sleep(left.min(Duration::from_millis(5)));
        }
    })();
    if result.is_err() && !ended {
        let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
    }
    let status = child.wait()?;
    if (result.is_ok() || ended) && !status.success() {
        let cause = format!("ended with {status}");
        return Err(Error::new(ErrorKind::InvalidData, cause));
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
    fn helper(script: &str) -> Cmd {
        let mut cmd = Cmd::new("sh");
        cmd.args(["-c", script]);
        cmd
    }
    /// macOS refuses a new time limit on a socket whose other side has closed.
    #[test]
    fn an_answer_counts_when_the_helper_closes_at_once() {
        let limit = Duration::from_secs(30);
        // The helper has closed its answer before it takes the input, and no buffer holds that much.
        let input = (0..1 << 20).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        let folder = tempfile::tempdir().unwrap();
        let taken = folder.path().join("taken");
        for round in 0..20 {
            let mut cmd = helper(r#"printf answer; exec >&-; cat > "$TAKEN""#);
            let out = exchange(cmd.env("TAKEN", &taken), &input, limit);
            assert_eq!(out.unwrap(), b"answer", "round {round}");
            assert!(fs::read(&taken).unwrap() == input, "round {round}");
        }
        for round in 0..200 {
            let out = exchange(&mut helper("printf answer"), b"", limit);
            assert_eq!(out.unwrap(), b"answer", "round {round}");
        }
    }
    #[test]
    fn a_refused_answer_names_the_reason_and_starts_no_second_helper() {
        let folder = tempfile::tempdir().unwrap();
        let starts = folder.path().join("starts");
        let late = "no complete answer in time";
        let cut = "closed before it took the whole input";
        let large = "printf canary; head -c 262144 /dev/zero";
        for (script, size, seconds, reason) in [
            ("sleep 30", 0, 2, late),
            ("printf canary; sleep 30", 0, 2, late),
            ("printf canary; exit 7", 0, 10, "ended with exit status: 7"),
            (
                "printf canary; exit 7",
                1 << 20,
                10,
                "ended with exit status: 7",
            ),
            ("printf canary; exec <&-; sleep 30", 1 << 20, 10, cut),
            (large, 0, 10, "the answer is too large"),
        ] {
            fs::write(&starts, "").unwrap();
            let mut cmd = helper(&format!(r#"echo start >> "$STARTS"; {script}"#));
            let began = std::time::Instant::now();
            let limit = Duration::from_secs(seconds);
            let error = exchange(cmd.env("STARTS", &starts), &vec![0; size], limit).unwrap_err();
            assert_eq!(error.to_string(), reason, "{script}");
            assert!(began.elapsed() < limit + Duration::from_secs(5), "{script}");
            assert_eq!(fs::read_to_string(&starts).unwrap(), "start\n", "{script}");
        }
    }
}
