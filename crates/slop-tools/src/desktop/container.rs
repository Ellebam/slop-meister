use super::*;
use crate::browser::input::exchange;
use slop_core::api::process;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::process::Command;
use std::time::Instant;

const NAME: &str = "slop-desktop";
const DEFAULT: &str = "slopmeister-citrix:local";
const FAILED: &str = "DESKTOP_DOCKER_FAILED";
const FILE: &str = "DESKTOP_LAUNCH_FILE_REFUSED";
const VIEW: &str = "DESKTOP_VIEW_CREDENTIAL_REQUIRED";
// It may move only while the keeper file names its own process, and only under the lock. So
// removing the file under the lock ends it, also a move under way, without signalling a process.
const KEEPER: &str = r#"nohup bash -c 'exec 9>/dev/shm/keeper.lock
while sleep 240 9>&- && flock 9 && [ "$(cat /dev/shm/keeper)" = $$ ] && pgrep -x wfica; do
    xdotool mousemove_relative -- 1 0 sleep 0.2 mousemove_relative -- -1 0
    flock -u 9
done' </dev/null >/dev/null 2>&1 &
echo $! > /dev/shm/keeper"#;
const TIMEOUT: Duration = Duration::from_secs(60);

fn docker(args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut cmd = Command::new("docker");
    cmd.args(args).env_remove("DESKTOP_VIEW_PASSWORD");
    if let Some(data) = input {
        return exchange(&mut cmd, data, TIMEOUT)
            .inspect_err(|e| eprintln!("Desktop helper: {e}"))
            .map_err(|_| FAILED);
    }
    let result = process::run(&mut cmd, TIMEOUT, 16 * 1024 * 1024).map_err(|_| FAILED)?;
    if result.code != 0 {
        return Err(FAILED);
    }
    Ok(result.stdout)
}
fn line(args: &[&str]) -> Result<String> {
    Ok(String::from_utf8(docker(args, None)?)
        .map_err(|_| FAILED)?
        .trim()
        .to_owned())
}
pub(super) fn local() -> Result<()> {
    let endpoint = line(&[
        "context",
        "inspect",
        "--format",
        "{{.Endpoints.docker.Host}}",
    ])?;
    if !endpoint.starts_with("unix:///")
        || env::var_os("DOCKER_HOST").is_some_and(|s| s != endpoint.as_str())
    {
        return Err("DESKTOP_LOCAL_ONLY");
    }
    Ok(())
}
pub(super) fn current() -> Result<String> {
    line(&[
        "ps",
        "-aq",
        "--no-trunc",
        "--filter",
        &format!("name=^/{NAME}$"),
    ])
}
impl Desktop {
    pub(super) fn inside(&self, script: &str, data: Option<&[u8]>) -> Result<Vec<u8>> {
        let script =
            format!("set -eo pipefail; export DISPLAY=:9 LC_ALL=C.utf8; umask 077; {script}");
        docker(
            &[
                "exec",
                "-i",
                self.id()?,
                "timeout",
                "55",
                "bash",
                "-c",
                &script,
            ],
            data,
        )
    }

    pub(super) fn start(&mut self, task: &str, args: &ArgMatches, ready: bool) -> Result<Value> {
        let image = args
            .get_one::<String>("image")
            .map(String::as_str)
            .filter(|s| {
                s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                    && s.len() <= 255
                    && !s.contains(char::is_whitespace)
            })
            .or((ready && !args.contains_id("image")).then_some(DEFAULT))
            .ok_or(IMAGE)?;
        if image == DEFAULT && line(&["images", "-q", DEFAULT])?.is_empty() {
            return Err(IMAGE);
        }
        if !current()?.is_empty() {
            return Err("DESKTOP_ALREADY_RUNNING");
        }
        let mut flags = vec![
            "run",
            "--pull=never",
            "-d",
            "--init",
            "--name",
            NAME,
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--shm-size=512m",
        ];
        // Without a password from the operator, ready makes one up and opens the view with it.
        let browser = if ready && env::var_os("DESKTOP_VIEW_PASSWORD").is_none() {
            Some(view::browser()?)
        } else {
            None
        };
        let password = if ready || args.get_flag("view") {
            let value = if browser.is_some() {
                view::password()?
            } else {
                env::var("DESKTOP_VIEW_PASSWORD")
                    .ok()
                    .filter(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_graphic()))
                    .ok_or(VIEW)?
            };
            flags.extend(["-p", "127.0.0.1::6080"]);
            Some(value)
        } else {
            None
        };
        flags.push(image);
        let id = line(&flags)?;
        self.data = json!({"owner":task,"started_by":task,"mode":"agent","container":id,"shot":null,"last":null});
        self.id()?;
        let started = (|| {
            self.save()?;
            if self.id()? != current()? {
                return Err(GONE);
            }
            // An image with a live view starts its screen only after this file is there. Without a
            // view the file holds no valid password, so the server refuses every login.
            let write = if password.is_some() {
                "vncpasswd -f"
            } else {
                "echo locked"
            };
            self.inside(&format!("{write} > /dev/shm/live-view-password.new; mv /dev/shm/live-view-password.new /dev/shm/live-view-password"),password.as_deref().map(str::as_bytes))?;
            let view = if password.is_some() {
                "&& pgrep websockify"
            } else {
                ""
            };
            self.inside(&format!("for i in {{1..20}}; do xdotool getdisplaygeometry >/dev/null 2>&1 {view} >/dev/null && exit 0; sleep 1; done; exit 1"),None)?;
            if let Some(password) = &password {
                let mapping = line(&["port", &id, "6080/tcp"])?;
                let port = mapping
                    .strip_prefix("127.0.0.1:")
                    .and_then(|s| s.parse::<u16>().ok())
                    .filter(|p| *p > 0)
                    .ok_or(FAILED)?;
                self.data["port"] = json!(port);
                self.save()?;
                if let Some(browser) = &browser {
                    view::open(browser, port, password)?;
                }
            }
            Ok(
                json!({"result":if ready{"DESKTOP_READY"}else{"DESKTOP_STARTED"},"port":self.data["port"]}),
            )
        })();
        if started.is_err() {
            self.stop()?;
        }
        started
    }

    /// Keeps the remote session open while the operator controls a desktop they started.
    pub(super) fn keep(&self) -> Result<()> {
        if self.data["started_by"] == OPERATOR {
            self.inside(KEEPER, None)?;
        }
        Ok(())
    }
    pub(super) fn end_keeper(&self) -> Result<()> {
        self.inside("flock /dev/shm/keeper.lock rm -f /dev/shm/keeper", None)?;
        Ok(())
    }

    pub(super) fn stop(&self) -> Result<Value> {
        let id = self.id()?;
        if current()? != id {
            return Err(GONE);
        }
        docker(&["rm", "-f", id], None)?;
        if !current()?.is_empty() {
            return Err("DESKTOP_STOP_INCOMPLETE");
        }
        self.cleanup()
    }

    pub(super) fn cleanup(&self) -> Result<Value> {
        for name in ["shot.png", "crop.png", "clipboard", "state.json"] {
            match fs::remove_file(self.root.join(name)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => return Err(STATE),
            }
        }
        Ok(json!({"result":"DESKTOP_STOPPED"}))
    }

    pub(super) fn launch(&mut self, args: &ArgMatches) -> Result<Value> {
        let dir = args
            .get_one::<String>("downloads")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("HOME").unwrap_or_default()).join("Downloads")
            });
        let wait = args
            .get_one::<String>("wait")
            .map_or(Ok(300), |v| v.parse::<u64>())
            .map_err(|_| ARG)?;
        if wait > 300 || dir.canonicalize().map_err(|_| FILE)? != dir {
            return Err(FILE);
        }
        if self.facts()?["client"] != "0" {
            return Err("DESKTOP_ALREADY_CONNECTED");
        }
        let (file, data) = download(&dir, wait)?;
        if self.id()? != current()? || self.facts()?["client"] != "0" {
            return Err("DESKTOP_ALREADY_CONNECTED");
        }
        self.reset()?;
        // Never put a launch ticket in Docker's command line or in the result.
        self.inside(
            r#"ticket=$(mktemp /dev/shm/launch.XXXXXX.ica)
trap 'rm -f "$ticket"' EXIT
cat > "$ticket"
nohup /opt/Citrix/ICAClient/wfica -file "$ticket" </dev/null >/dev/null 2>&1 &
for i in {1..40}; do
    xdotool search --onlyvisible --name . >/dev/null 2>&1 && exit 0
    sleep 1
done
exit 1"#,
            Some(&data),
        )
        .map_err(|_| "DESKTOP_LAUNCH_UNCONFIRMED")?;
        if file
            .0
            .symlink_metadata()
            .is_ok_and(|m| (m.dev(), m.ino()) == file.1)
        {
            fs::remove_file(file.0).map_err(|_| FILE)?;
        } else {
            return Err(FILE);
        }
        Ok(json!({"result":"DESKTOP_CONNECTING"}))
    }
}
type Download = ((PathBuf, (u64, u64)), Vec<u8>);
fn download(dir: &Path, wait: u64) -> Result<Download> {
    let files = || -> Result<std::collections::BTreeSet<PathBuf>> {
        fs::read_dir(dir)
            .map_err(|_| FILE)?
            .map(|e| e.map(|f| f.path()).map_err(|_| FILE))
            .filter(|p| {
                p.as_ref()
                    .map_or(true, |p| p.extension().is_some_and(|ext| ext == "ica"))
            })
            .collect()
    };
    let known = files()?;
    let end = Instant::now() + Duration::from_secs(wait);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(300));
        let paths = files()?;
        let new = paths.difference(&known).collect::<Vec<_>>();
        let path = match new.as_slice() {
            [] => continue,
            [path] => *path,
            _ => return Err("DESKTOP_LAUNCH_FILE_AMBIGUOUS"),
        };
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(path)
            .map_err(|_| FILE)?;
        let m = file.metadata().map_err(|_| FILE)?;
        if !m.is_file()
            || m.nlink() != 1
            || m.uid() != rustix::process::getuid().as_raw()
            || m.len() > 1024 * 1024
        {
            return Err(FILE);
        }
        std::thread::sleep(Duration::from_millis(300));
        if m.len() == 0 || file.metadata().map_err(|_| FILE)?.len() != m.len() {
            continue;
        }
        if files()?.difference(&known).count() != 1 {
            return Err(FILE);
        }
        let mut data = vec![];
        file.take(m.len() + 1)
            .read_to_end(&mut data)
            .map_err(|_| FILE)?;
        if data.len() != m.len() as usize {
            return Err(FILE);
        }
        return Ok(((path.clone(), (m.dev(), m.ino())), data));
    }
    Err("DESKTOP_NO_LAUNCH_FILE")
}
