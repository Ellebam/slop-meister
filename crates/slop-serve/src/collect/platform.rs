//! Reads the computers from the metrics gateway and starts the GitHub readings. Both run beside the collector.
use super::{Result, github};
use crate::receive::{
    self, host, loopback,
    platform::COMPUTERS,
    snapshot::{iso, now, text},
};
use base64::prelude::*;
use rustix::fs::OFlags;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    thread::{sleep, spawn},
    time::{Duration, Instant},
};

/// The name of the systemd credential that holds the password for the metrics.
const CREDENTIAL: &str = "ikarus-metrics";
const METRICS_PACE: u64 = 15;
const GITHUB_PACE: u64 = 30;
/// The gateway gets this long for its whole answer.
const ANSWER: Duration = Duration::from_secs(8);

/// The block as the sources last filled it. A source that hangs leaves its old times in it, and those run out.
#[derive(Clone)]
pub(super) struct Platform(Arc<Mutex<Value>>);

/// A setting that is there and not empty.
pub(super) fn setting(key: &str) -> Option<String> {
    env::var(key).ok().filter(|v| !v.is_empty())
}

/// Several settings that only work together.
pub(super) fn group<const N: usize>(keys: [&str; N]) -> Result<Option<[String; N]>> {
    let found = keys.map(setting);
    if found.iter().all(Option::is_none) {
        return Ok(None);
    }
    if found.iter().any(Option::is_none) {
        return Err("incomplete settings".into());
    }
    Ok(Some(found.map(Option::unwrap_or_default)))
}

fn repeat(pace: Duration, mut round: impl FnMut() + Send + 'static) {
    spawn(move || {
        loop {
            let start = Instant::now();
            round();
            sleep(pace.saturating_sub(start.elapsed()))
        }
    });
}

impl Platform {
    /// Starts the sources that have settings. Without any there is no block at all.
    pub(super) fn start() -> Result<Option<Self>> {
        let metrics = Metrics::new()?;
        let github = github::Github::new()?;
        let pace = setting("IKARUS_PLATFORM_SECONDS")
            .map(|s| s.parse::<u64>().map_err(|_| "pace"))
            .transpose()?;
        if pace.is_some_and(|s| !(1..=300).contains(&s)) {
            return Err("pace".into());
        }
        if metrics.is_none() && github.is_none() {
            return Ok(None);
        }
        // Everything is unknown until its first answer.
        let mut block = github
            .as_ref()
            .map_or(json!({"services":[],"events":[]}), |g| g.block(now()));
        block["computers"] = metrics
            .as_ref()
            .map_or(json!([]), |m| m.computers(&Value::Null, 0));
        let platform = Self(Arc::new(Mutex::new(block)));
        if let Some(metrics) = metrics {
            let shared = platform.clone();
            repeat(
                Duration::from_secs(pace.unwrap_or(METRICS_PACE)),
                move || {
                    let at = now();
                    // After a failed reading the last sample stays, and its age ends it.
                    if let Ok(answer) = metrics.ask() {
                        shared.merge(json!({"computers":metrics.computers(&answer, at)}))
                    }
                },
            )
        }
        if let Some(mut github) = github {
            let shared = platform.clone();
            let pace = Duration::from_secs(pace.unwrap_or(GITHUB_PACE));
            let mut gh = github::Gh;
            let mut first = true;
            repeat(pace, move || {
                // A collector that crashes and restarts all the time must not use up the calls.
                if std::mem::take(&mut first) {
                    return;
                }
                github.round(&mut gh);
                shared.merge(github.block(now()))
            })
        }
        Ok(Some(platform))
    }

    fn merge(&self, part: Value) {
        let mut block = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let (Some(block), Value::Object(part)) = (block.as_object_mut(), part) {
            block.extend(part)
        }
    }

    pub(super) fn block(&self) -> Value {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

struct Metrics {
    address: SocketAddr,
    user: String,
    names: Vec<String>,
    password: Option<PathBuf>,
}

impl Metrics {
    fn new() -> Result<Option<Self>> {
        let Some([url, user, computers]) = group([
            "IKARUS_METRICS_URL",
            "IKARUS_METRICS_USER",
            "IKARUS_METRICS_COMPUTERS",
        ])?
        else {
            return Ok(None);
        };
        // The password goes out unencrypted, so it stays on this computer.
        let address = loopback(&url).ok_or("metrics address")?;
        if user.len() > 64 || user.contains(':') || !user.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("metrics user".into());
        }
        let names: Vec<_> = computers.split(',').map(String::from).collect();
        if names.len() > COMPUTERS
            || names
                .iter()
                .enumerate()
                .any(|(i, n)| !host(n) || names[..i].contains(n))
        {
            return Err("computers".into());
        }
        Ok(Some(Self {
            address,
            user,
            names,
            password: env::var_os("CREDENTIALS_DIRECTORY")
                .map(|dir| PathBuf::from(dir).join(CREDENTIAL)),
        }))
    }

    /// systemd lets the service read a file of root through an access list, so the owner can be root.
    fn password(&self) -> Result<String> {
        let path = self.password.as_ref().filter(|p| p.is_absolute());
        let path = path.ok_or("credential")?;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
            .open(path)?;
        let meta = file.metadata()?;
        let owner = [0, rustix::process::getuid().as_raw()].contains(&meta.uid());
        if !meta.is_file() || !owner || meta.mode() & 0o027 != 0 || meta.len() > 1024 {
            return Err("credential".into());
        }
        let mut text = String::new();
        file.take(1025).read_to_string(&mut text)?;
        let password = text.strip_suffix('\n').unwrap_or(&text);
        if password.is_empty() || password.chars().any(char::is_control) {
            return Err("credential".into());
        }
        Ok(password.into())
    }

    /// The age of the last sample, and the load if it is at most a minute old. The names are checked host names.
    fn query(&self) -> String {
        let of = format!("host=~\"{}\"", self.names.join("|"));
        format!(
            "label_set(lag(system_uptime{{{of}}}[1h]),\"signal\",\"age\") or \
             label_set(100-last_over_time(cpu_usage_idle{{{of},cpu=\"cpu-total\"}}[60s]),\"signal\",\"cpu\") or \
             label_set(last_over_time(mem_used_percent{{{of}}}[60s]),\"signal\",\"memory\")"
        )
    }

    fn ask(&self) -> Result<Value> {
        let login = BASE64_STANDARD.encode(format!("{}:{}", self.user, self.password()?));
        let query = serde_urlencoded::to_string([
            ("query", self.query().as_str()),
            ("nocache", "1"),
            ("timeout", "5s"),
        ])?;
        let end = Instant::now() + ANSWER;
        let mut stream = TcpStream::connect_timeout(&self.address, Duration::from_secs(2))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        // HTTP/1.0 keeps the answer in one piece.
        stream.write_all(
            format!(
                "GET /api/v1/query?{query} HTTP/1.0\r\nHost: {}\r\nAuthorization: Basic {login}\r\n\r\n",
                self.address
            )
            .as_bytes(),
        )?;
        let mut bytes = Vec::new();
        let mut chunk = [0; 8192];
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() || bytes.len() > receive::LIMIT {
                return Err("answer".into());
            }
            stream.set_read_timeout(Some(left))?;
            match stream.read(&mut chunk)? {
                0 => break,
                n => bytes.extend_from_slice(&chunk[..n]),
            }
        }
        let end = bytes
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or("answer")?;
        let mut head = std::str::from_utf8(&bytes[..end])?.split_ascii_whitespace();
        if head.nth(1) != Some("200") {
            return Err("refused".into());
        }
        let answer: Value = serde_json::from_slice(&bytes[end + 4..])?;
        if answer["status"] != "success" || !answer["data"]["result"].is_array() {
            return Err("answer".into());
        }
        Ok(answer)
    }

    /// One row for every computer in the settings, also for one that the answer does not name.
    fn computers(&self, answer: &Value, at: i64) -> Value {
        let rows = answer["data"]["result"].as_array();
        self.names
            .iter()
            .map(|name| {
                let value = |signal: &str| {
                    let mut found = rows.into_iter().flatten().filter(|r| {
                        r["metric"]["host"] == name.as_str() && r["metric"]["signal"] == signal
                    });
                    let number = text(&found.next()?["value"][1]).parse::<f64>().ok()?;
                    // Two values for one computer say nothing.
                    (found.next().is_none() && number.is_finite()).then_some(number)
                };
                let sampled = value("age")
                    .filter(|age| (0.0..=3600.0).contains(age))
                    .and_then(|age| iso(at - (age * 1000.0) as i64));
                // One decimal is enough, and it hides a load of -0.0000001.
                let share = |signal| value(signal).map(|n| (n * 10.0).round() / 10.0 + 0.0);
                json!({"id":name,"sampledAt":sampled,"cpu":share("cpu"),"memory":share("memory")})
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// A password that others can read, or a file that is something else, is not sent anywhere.
    #[test]
    fn only_a_private_and_plain_file_is_a_password() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CREDENTIAL);
        let read = |bytes: &[u8], mode| {
            let _ = fs::remove_file(&path);
            fs::write(&path, bytes).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            metrics(path.clone()).password().ok()
        };
        for mode in [0o400, 0o440] {
            assert_eq!(read(b"invented\n", mode).as_deref(), Some("invented"));
        }
        assert!(read(&[b'a'; 1024], 0o400).is_some());
        for mode in [0o404, 0o420, 0o460] {
            assert_eq!(read(b"invented", mode), None);
        }
        for bytes in [&[b'a'; 1025][..], b"", b"\n", b"one\ntwo", b"\xff"] {
            assert_eq!(read(bytes, 0o400), None);
        }
        read(b"invented", 0o400);
        // The same good file by a relative path, as with an empty setting.
        let up = "../".repeat(env::current_dir().unwrap().components().count());
        let relative = PathBuf::from(up).join(path.strip_prefix("/").unwrap());
        assert!(relative.is_file());
        assert!(metrics(relative).password().is_err());
        let link = dir.path().join("link");
        symlink(&path, &link).unwrap();
        for other in [link, dir.path().into(), dir.path().join("missing")] {
            assert!(metrics(other).password().is_err());
        }
    }

    /// macOS refuses a time limit only on a socket that is closed both ways, and a gateway closes one.
    #[test]
    fn an_answer_counts_when_the_gateway_closes_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CREDENTIAL);
        fs::write(&path, "invented").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
        let gateway = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut metrics = metrics(path);
        metrics.address = gateway.local_addr().unwrap();
        const ROUNDS: usize = 200;
        let server = spawn(move || {
            // More than one read takes, so limits are also set after the close.
            let body = json!({"status":"success","data":{"result":[]},"rest":"x".repeat(60_000)});
            for _ in 0..ROUNDS {
                let (mut peer, _) = gateway.accept().unwrap();
                let mut request = vec![];
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    peer.read_exact(&mut byte).unwrap();
                    request.extend(byte)
                }
                write!(peer, "HTTP/1.0 200 OK\r\n\r\n{body}").unwrap();
            }
        });
        for round in 0..ROUNDS {
            assert!(metrics.ask().is_ok(), "round {round}");
        }
        server.join().unwrap();
    }

    fn metrics(password: PathBuf) -> Metrics {
        Metrics {
            address: ([127, 0, 0, 1], 1).into(),
            user: "reader".into(),
            names: vec!["pine".into()],
            password: Some(password),
        }
    }
}
