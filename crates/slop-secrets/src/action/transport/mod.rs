use serde_json::Value;
use std::{
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) type Result<T> = std::result::Result<T, &'static str>;
pub(crate) const LIMIT: usize = 2 * 1024 * 1024;
const NETWORK: &str = "NETWORK_OR_TLS_FAILED";
const CONFIG: &str = "CONFIG_INVALID";
const CURL: &str = "/usr/bin/curl";
const MAX_REQUESTS: u8 = 100;
const TIMEOUT: Duration = Duration::from_secs(25);
// Images end this long before the read does, so slow ones cannot cost the whole result.
const IMAGE_RESERVE: Duration = Duration::from_secs(60);

pub(crate) fn check_ca(path: Option<&Path>, certificate: bool) -> Result<()> {
    if let Some(path) = path {
        let meta = path.symlink_metadata().map_err(|_| CONFIG)?;
        if cfg!(target_os = "macos") && certificate
            || !path.is_absolute()
            || path.canonicalize().map_err(|_| CONFIG)? != path
            || !meta.is_file()
            || meta.uid() != rustix::process::getuid().as_raw()
            || meta.mode() & 0o022 != 0
        {
            return Err(CONFIG);
        }
    }
    Ok(())
}
pub(crate) fn backend() -> Result<String> {
    let out = slop_core::api::process::run(
        Command::new(CURL).env_clear().arg("--version"),
        Duration::from_secs(5),
        16384,
    )
    .map_err(|_| NETWORK)?;
    let version = String::from_utf8(out.stdout).map_err(|_| NETWORK)?;
    let first = version.lines().next().ok_or(NETWORK)?;
    let backend = if cfg!(target_os = "macos") {
        "SecureTransport"
    } else {
        "OpenSSL/"
    };
    if out.code != 0
        || !first.contains(backend)
        || !version.split_whitespace().any(|w| w == "https")
    {
        return Err("LOCAL_PREREQUISITE_MISSING");
    }
    Ok(first.into())
}

// The config stream and the client certificate must stay out of argv and the filesystem.
pub(crate) fn exchange(
    cmd: &mut Command,
    stdin: &[u8],
    config: &[u8],
    max: usize,
) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    exchange_into(cmd, stdin, config, max, &mut bytes)?;
    Ok(bytes)
}

// Keeps what was read in `bytes` on failure too, so a caller can count it.
fn exchange_into(
    cmd: &mut Command,
    stdin: &[u8],
    config: &[u8],
    max: usize,
    bytes: &mut Vec<u8>,
) -> Result<()> {
    let (reader, mut writer) = std::io::pipe().map_err(|_| NETWORK)?;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stderr(reader)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| NETWORK)?;
    cmd.stderr(Stdio::null());
    let mut input = child.stdin.take().ok_or(NETWORK)?;
    let output = child.stdout.take().ok_or(NETWORK)?;
    std::thread::scope(|scope| {
        let send = scope.spawn(move || writer.write_all(config));
        let cert = scope.spawn(move || input.write_all(stdin));
        let read = output.take(max as u64 + 1).read_to_end(bytes);
        if read.is_err() || bytes.len() > max {
            let _ = child.kill();
        }
        let exit = child.wait().map_err(|_| NETWORK)?;
        if bytes.len() > max || exit.code() == Some(63) {
            return Err("RESPONSE_TOO_LARGE");
        }
        if !exit.success()
            || read.is_err()
            || !matches!(send.join(), Ok(Ok(())))
            || !matches!(cert.join(), Ok(Ok(())))
        {
            return Err(NETWORK);
        }
        Ok(())
    })
}
pub(crate) struct Client<'a> {
    pub origin: &'a str,
    pub token: &'a str,
    pub ca: Option<&'a Path>,
    pub certificate: Option<(&'a [u8], &'a str)>,
    pub deadline: Instant,
    pub requests: u8,
}

// Check decoded strings too. A server may return JSON Unicode escapes.
pub(crate) fn contains(value: &Value, needle: &str) -> bool {
    match value {
        Value::String(s) => s.contains(needle),
        Value::Array(values) => values.iter().any(|v| contains(v, needle)),
        Value::Object(map) => map
            .iter()
            .any(|(k, v)| k.contains(needle) || contains(v, needle)),
        _ => false,
    }
}

impl Client<'_> {
    fn admit(&mut self, reserve: Duration) -> Result<Duration> {
        if self.requests >= MAX_REQUESTS {
            return Err("SEARCH_LIMIT");
        }
        let remaining = self
            .deadline
            .saturating_duration_since(Instant::now())
            .saturating_sub(reserve)
            .min(TIMEOUT);
        if remaining < Duration::from_millis(1) {
            return Err("ACTION_TIMEOUT");
        }
        self.requests += 1;
        Ok(remaining)
    }

    fn curl(&self, remaining: Duration, max: usize) -> Command {
        let mut cmd = Command::new(CURL);
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "C")
            .args([
                "--disable",
                "--silent",
                "--globoff",
                "--proto",
                "=https",
                "--noproxy",
                "*",
                "--max-time",
                &remaining.as_secs_f64().to_string(),
                "--max-filesize",
                &max.to_string(),
                "--config",
                "/dev/fd/2",
                "--write-out",
                "%{http_code}",
            ]);
        if let Some(ca) = self.ca {
            cmd.arg("--cacert").arg(ca);
            if cfg!(target_os = "linux") {
                cmd.args(["--capath", "/dev/null"]);
            } else {
                cmd.env("CURL_SSL_BACKEND", "secure-transport");
            }
        }
        cmd
    }

    // An image link opens the image by itself, so it stays out of argv and no token goes with it.
    // The caller must have checked the link. Returns the bytes read, also after a failure.
    pub fn image(&mut self, url: &str, limit: usize) -> (Vec<u8>, Result<u16>) {
        let mut bytes = vec![];
        let status = self.admit(IMAGE_RESERVE).and_then(|remaining| {
            let config = format!("url = {}\n", Value::String(url.into()));
            let mut cmd = self.curl(remaining, limit);
            // Over HTTP/2 curl repeats a refused request by itself.
            cmd.arg("--http1.1");
            let start = Instant::now();
            exchange_into(&mut cmd, &[], config.as_bytes(), limit + 3, &mut bytes).map_err(
                |error| match error {
                    NETWORK if start.elapsed() >= remaining => "ACTION_TIMEOUT",
                    _ => error,
                },
            )?;
            let body = bytes.len().checked_sub(3).ok_or(NETWORK)?;
            std::str::from_utf8(&bytes.split_off(body))
                .ok()
                .and_then(|code| code.parse().ok())
                .ok_or(NETWORK)
        });
        (bytes, status)
    }

    pub fn send(&mut self, method: &str, path: &str, payload: Option<&Value>) -> Result<Value> {
        let remaining = self.admit(Duration::ZERO)?;
        if self.token.is_empty()
            || self
                .token
                .contains(|c: char| c.is_whitespace() || c.is_control())
            || self.token.starts_with("op://")
        {
            return Err("CREDENTIAL_INPUT_INVALID");
        }
        check_ca(self.ca, self.certificate.is_some())?;
        let mut cmd = self.curl(remaining, LIMIT);
        cmd.args(["--request", method]);
        let mut config = format!(
            "header = {}\nheader = \"Accept: application/json\"\n",
            Value::String(format!("Authorization: Bearer {}", self.token))
        );
        let mut bundle = &[][..];
        let mut legacy = None;
        if let Some((bytes, password)) = self.certificate {
            if bytes.is_empty() || password.contains(char::is_control) {
                return Err("CERTIFICATE_INVALID");
            }
            bundle = bytes;
            config.push_str(&format!(
                "cert = \"/dev/stdin\"\ncert-type = \"P12\"\npass = {}\n",
                Value::String(password.into())
            ));
            if cfg!(target_os = "linux") {
                let mut file = tempfile::NamedTempFile::new_in("/tmp").map_err(|_| CONFIG)?;
                file.write_all(include_bytes!("../../../../../assets/openssl.cnf"))
                    .map_err(|_| CONFIG)?;
                cmd.env("OPENSSL_CONF", file.path());
                legacy = Some(file);
            }
        }
        if let Some(body) = payload {
            config.push_str(&format!(
                "header = \"Content-Type: application/json\"\ndata-binary = {}\n",
                Value::String(body.to_string())
            ));
        }
        cmd.arg("--url")
            .arg(format!("{}/{}", self.origin.trim_end_matches('/'), path));
        let mut bytes = exchange(&mut cmd, bundle, config.as_bytes(), LIMIT + 3)?;
        drop(legacy);
        if bytes.len() < 3 {
            return Err(NETWORK);
        }
        let status = bytes.split_off(bytes.len() - 3);
        if status != b"200" && !(method != "GET" && matches!(status.as_slice(), b"201" | b"204")) {
            return Err("HTTP_STATUS_REFUSED");
        }
        if bytes.is_empty() && method != "GET" {
            return Ok(Value::Null);
        }
        let doc = serde_json::from_slice(&bytes).map_err(|_| "RESPONSE_INVALID")?;
        if contains(&doc, self.token)
            || self
                .certificate
                .is_some_and(|(_, p)| !p.is_empty() && contains(&doc, p))
        {
            return Err("RESPONSE_INVALID");
        }
        Ok(doc)
    }
}
