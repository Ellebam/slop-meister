use super::*;
use std::io::Write;
const TOOL: &str = "BROWSER_PAGE_TOOL_FAILED: the page outcome is unknown";
const CLOSED: &str = "BROWSER_CLOSE_UNCONFIRMED";
const INSTALL: &str = "BROWSER_PREREQUISITE: run task browser:install";
const SECONDS: Duration = Duration::from_secs(60);
const DISPLAY: &str = "Chrome cannot open the display";
const CRASH: &str = "Chrome exited with SIGTRAP";
const TIMEOUT: &str = "timed out or exited 124";

// Either stream can contain profile paths, tab titles and complete sign-in URLs.
fn launch_cause(stdout: &[u8], stderr: &[u8]) -> &'static str {
    for bytes in [stderr, stdout] {
        let text = String::from_utf8_lossy(bytes);
        if text.contains("Missing X server or $DISPLAY") || text.contains("headed browser without")
        {
            return DISPLAY;
        }
        if text.contains("ProcessSingleton")
            || text.contains("SingletonLock")
            || text.contains("profile appears to be in use")
        {
            return "Chrome profile lock failed";
        }
        if text.contains("Executable doesn't exist")
            || text.contains("distribution 'chrome' is not found")
        {
            return "Chrome executable not found";
        }
        if text.contains("<process did exit: exitCode=null, signal=SIGTRAP>") {
            return CRASH;
        }
    }
    "check Chrome and the pinned Playwright installation"
}

pub(super) fn library() -> Result<PathBuf> {
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or(home()?.join(".local/share"));
    let path = data.join("slopmeister/playwright/node_modules/playwright-core");
    if !path.is_absolute()
        || path.canonicalize().map_err(|_| INSTALL)? != path
        || path.starts_with(workspace()?)
        || path.starts_with(temp()?)
    {
        return Err(INSTALL);
    }
    Ok(path)
}
pub(super) fn node(root: &Path) -> Result<Cmd> {
    let node = env::split_paths(&env::var_os("PATH").ok_or(INSTALL)?)
        .map(|p| p.join("node"))
        .find(|p| p.is_file())
        .ok_or(INSTALL)?
        .canonicalize()
        .map_err(|_| INSTALL)?;
    if node.starts_with(temp()?) || node.starts_with(workspace()?) {
        return Err(INSTALL);
    }
    let mut cmd = Cmd::new(node);
    cmd.env_clear()
        .current_dir(root)
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("LANG", "en_US.UTF-8")
        .env("TMPDIR", root);
    for key in [
        "HOME",
        "USER",
        "LOGNAME",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "DBUS_SESSION_BUS_ADDRESS",
        "XAUTHORITY",
        "XDG_RUNTIME_DIR",
    ] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    Ok(cmd)
}
impl Browser {
    pub(super) fn runtime(&self) -> Result<PathBuf> {
        let base = temp()?.join(format!("sm-browser-{}", rustix::process::getuid().as_raw()));
        private(&base)?;
        let runtime = base.join(self.owner["profile"].as_str().ok_or(PROFILE)?);
        private(&runtime)?;
        for name in ["sockets", "daemon", "registry", "keeper"] {
            private(&runtime.join(name))?;
        }
        Ok(runtime)
    }
    fn folder(&self) -> Result<PathBuf> {
        let profile = self.owner["profile"].as_str().ok_or(PROFILE)?;
        Ok(home()?
            .join(".local/state/slopmeister/browsers")
            .join(profile))
    }
    fn tool(&self, keeper: bool, args: &[&str], hidden: bool) -> Result<String> {
        let runtime = self.runtime()?;
        let work = if keeper {
            runtime.join("keeper")
        } else {
            self.root.join("playwright")
        };
        for dir in [&work, &work.join("tmp"), &work.join(".playwright")] {
            private(dir)?;
        }
        let mut config = json!({"console":{"level":"none"}});
        let mut cmd = node(&work)?;
        let hook: Option<(_, &[u8])> = match args {
            ["attach", ..] => {
                cmd.env("BROWSER_OWN_TAB", self.owner["own"].as_str().ok_or(STATE)?);
                let tabs = include_bytes!("../../../../assets/browser/own-tabs.cjs");
                Some(("own-tabs.cjs", tabs))
            }
            ["-s=keep", "open", ..] => {
                let keeper = include_bytes!("../../../../assets/browser/keeper.cjs");
                Some(("keeper.cjs", keeper))
            }
            _ => None,
        };
        // The keeper's folder outlives its Chrome, so an earlier start left both generated files.
        let earlier = |path: &Path| match path.symlink_metadata() {
            Ok(meta) if keeper && (!meta.is_file() || !own(&meta) || meta.nlink() != 1) => {
                let why = "expected a regular file of this user with one link";
                Err(refuse(path, why))
            }
            found => Ok(keeper && found.is_ok()),
        };
        if let Some((name, source)) = hook {
            let script = work.join(name);
            if earlier(&script)? {
                fs::remove_file(&script).map_err(|e| refuse(&script, e))?;
            }
            fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&script)
                .and_then(|mut f| f.write_all(source))
                .map_err(|e| refuse(&script, e))?;
            config["browser"] = json!({"initPage":[script]});
        }
        let path = work.join(".playwright/cli.config.json");
        // An older release wrote this generated file under the host umask. Replace it
        // under the profile lock without reading it. A rename never follows a link.
        if earlier(&path)? {
            let dir = tempfile::tempdir_in(&work).map_err(|e| refuse(&work, e))?;
            let fresh = dir.path().join("cli.config.json");
            state::save(&fresh, &config).map_err(|e| refuse(&fresh, e))?;
            fs::rename(fresh, &path).map_err(|e| refuse(&path, e))?;
        } else {
            state::save(&path, &config).map_err(|e| refuse(&path, e))?;
        }
        cmd.arg(
            library()?
                .with_file_name("@playwright")
                .join("cli/playwright-cli.js"),
        )
        .args(args)
        .env("TMPDIR", work.join("tmp"))
        .env("PWTEST_SOCKETS_DIR", runtime.join("sockets"))
        .env("PWTEST_DAEMON_SESSION_DIR", runtime.join("daemon"))
        .env("PWTEST_SERVER_REGISTRY", runtime.join("registry"))
        .env("PWTEST_CLI_GLOBAL_CONFIG", &work)
        .env("NO_UPDATE_NOTIFIER", "1");
        if hidden {
            cmd.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
        }
        let stage = match args {
            ["-s=keep", "open", ..] => "open",
            ["list"] if keeper => "list",
            ["attach", ..] => "attach",
            ["-s=job", "tab-list"] if self.owner["filtered"] != true => "tab-list",
            _ => "",
        };
        let failed = |cause: &str| {
            if !stage.is_empty() {
                eprintln!("Playwright {stage}: {cause}");
            }
            TOOL
        };
        let out = process::run(&mut cmd, SECONDS, 1024 * 1024).map_err(|e| match e.kind() {
            std::io::ErrorKind::FileTooLarge => failed("output limit exceeded"),
            kind => failed(&format!("could not run the tool ({kind})")),
        })?;
        if out.code == 0 {
            return String::from_utf8(out.stdout).map_err(|_| failed("invalid UTF-8 output"));
        }
        let cause = match out.code {
            124 => TIMEOUT,
            _ if stage == "open" => launch_cause(&out.stdout, &out.stderr),
            _ => "check the Playwright session and installation",
        };
        // Only the blank keeper can retry. No page request has been sent yet.
        if cfg!(target_os = "linux")
            && keeper
            && matches!(cause, DISPLAY | CRASH)
            && let [open @ .., "--headed", "about:blank"] = args
        {
            eprintln!(
                "Playwright open: exit {}: {cause}, retrying headless",
                out.code
            );
            if cause == CRASH {
                eprintln!(
                    "A display without a screen can cause this. Use --private-display there from the first start"
                );
            }
            let mut retry = open.to_vec();
            retry.push("about:blank");
            return self.tool(true, &retry, true);
        }
        failed(&format!("exit {}: {cause}", out.code));
        if cfg!(target_os = "linux") && stage == "open" && !hidden && cause == TIMEOUT {
            eprintln!("For headless Chrome use --private-display");
        }
        Err(TOOL)
    }
    pub(super) fn attach(&mut self, url: &str, hidden: bool) -> Result<()> {
        let runtime = self.runtime()?;
        let lock = Lock::acquire(&runtime.join("lock")).map_err(|_| PROFILE)?;
        let folder = self.folder()?;
        let profiles = folder.parent().ok_or(PROFILE)?;
        private(profiles)?;
        if cfg!(target_os = "macos")
            && process::run(
                Cmd::new("tmutil").arg("addexclusion").arg(profiles),
                SECONDS,
                4096,
            )
            .map_err(|_| PROFILE)?
            .code
                != 0
        {
            return Err(PROFILE);
        }
        private(&folder)?;
        let cleanup = || {
            if self.close_if_idle().is_err() {
                eprintln!("Playwright cleanup failed. Chrome may still be running");
            }
        };
        let open = self
            .tool(true, &["list"], false)?
            .contains("- keep:\n  - status: open");
        // A killed job or keeper left its files. An attached job can still need them, also when the
        // page tool lost track of its keeper.
        if !self.attached().unwrap_or(true) {
            self.sweep()?;
        }
        if !open {
            let hidden = hidden
                || (cfg!(target_os = "linux")
                    && ["DISPLAY", "WAYLAND_DISPLAY"]
                        .iter()
                        .all(|key| env::var_os(key).is_none_or(|v| v.is_empty())));
            let profile = format!("--profile={}", folder.display());
            let mut args = vec![
                "-s=keep",
                "open",
                "--persistent",
                &profile,
                "--browser=chrome",
            ];
            if !hidden {
                args.push("--headed");
            }
            args.push("about:blank");
            if let Err(e) = self.tool(true, &args, hidden) {
                cleanup();
                return Err(e);
            }
        }
        let reply = self.request(json!({"action":"open","viewport":{"width":1280,"height":800}}));
        let Some(target) = reply
            .as_ref()
            .ok()
            .and_then(|v| v["target"].as_str())
            .filter(|s| !s.is_empty())
        else {
            let cause = match reply {
                Err(LOST) => "expected one Playwright browser socket",
                Err(_) => "page helper could not connect or open a tab",
                Ok(_) => "page helper returned no tab identifier",
            };
            eprintln!("Open tab: {cause}");
            cleanup();
            return Err("BROWSER_PAGE_NOT_REACHED");
        };
        self.owner["own"] = json!(target);
        self.save()?;
        self.tool(false, &["attach", "keep", "--session=job"], false)?;
        if self.tabs()?.len() != 1 {
            return Err("BROWSER_TAB_ISOLATION_FAILED");
        }
        drop(lock);
        let reply = self
            .request(json!({"action":"load","url":url}))
            .inspect_err(|_| eprintln!("Page load: no valid reply from the page helper"))?;
        let cause = match reply["result"].as_str() {
            Some("LOADED") => return self.guard(),
            Some("PAGE_LOST") => "the tab closed or disappeared",
            Some(
                code @ ("net::ERR_UNSAFE_PORT"
                | "net::ERR_NAME_NOT_RESOLVED"
                | "net::ERR_ADDRESS_UNREACHABLE"
                | "net::ERR_CONNECTION_REFUSED"
                | "net::ERR_CONNECTION_RESET"
                | "net::ERR_CONNECTION_TIMED_OUT"
                | "net::ERR_TIMED_OUT"
                | "net::ERR_INTERNET_DISCONNECTED"
                | "net::ERR_CERT_AUTHORITY_INVALID"
                | "net::ERR_CERT_COMMON_NAME_INVALID"
                | "net::ERR_CERT_DATE_INVALID"
                | "net::ERR_CERT_REVOKED"
                | "net::ERR_SSL_CLIENT_AUTH_CERT_NEEDED"
                | "net::ERR_BAD_SSL_CLIENT_AUTH_CERT"
                | "net::ERR_SSL_PROTOCOL_ERROR"
                | "net::ERR_TOO_MANY_REDIRECTS"
                | "net::ERR_ABORTED"),
            ) => code,
            _ => "navigation failed. Check the HTTPS address and network",
        };
        eprintln!("Page load: {cause}");
        Err("BROWSER_PAGE_NOT_REACHED")
    }
    fn tabs(&self) -> Result<Vec<(usize, bool)>> {
        static TAB: std::sync::LazyLock<Regex> =
            std::sync::LazyLock::new(|| Regex::new(r"(?m)^- (\d+):( \(current\))? .*").unwrap());
        let listed = self.tool(false, &["-s=job", "tab-list"], false)?;
        TAB.captures_iter(&listed)
            .map(|m| Ok((m[1].parse().map_err(|_| TOOL)?, m.get(2).is_some())))
            .collect()
    }
    fn guard(&mut self) -> Result<()> {
        let mut selectors = vec![
            json!("input[type=password]"),
            json!("input[autocomplete=\"one-time-code\"]"),
        ];
        if let Some(saved) = self.owner["credential_fields"].as_array() {
            selectors.extend_from_slice(saved)
        }
        let reply = self.request(json!({"action":"filled","selectors":selectors}))?;
        match reply["result"].as_str() {
            Some("EMPTY") => {
                if let Some(address) = reply["address"].as_str() {
                    self.owner["address"] = json!(address);
                    self.save()?;
                }
                Ok(())
            }
            Some("FILLED") => Err("BROWSER_PAGE_REFUSED: a credential field holds a value"),
            Some("PAGE_LOST") => Err("BROWSER_TAB_LOST"),
            _ => Err(TOOL),
        }
    }
    pub(crate) fn page(&mut self, args: &[&str]) -> Result<String> {
        if self.orca() {
            return Err("BROWSER_PLAYWRIGHT_REQUIRED");
        }
        self.idle()?;
        if !matches!(args[0], "dialog-accept" | "dialog-dismiss") {
            self.guard()?
        }
        let mut argv = vec!["-s=job"];
        let popup;
        if args[0] == "tab-close" {
            let tabs = self.tabs()?;
            let n = if let Some(value) = args.get(1) {
                value.parse().map_err(|_| COMMAND)?
            } else {
                tabs.iter().find(|t| t.1).ok_or(COMMAND)?.0
            };
            if n == 0 || !tabs.iter().any(|t| t.0 == n) {
                return Err(COMMAND);
            }
            popup = n.to_string();
            argv.extend(["tab-close", &popup]);
        } else {
            argv.extend_from_slice(args)
        }
        let result = self.tool(false, &argv, false);
        let alert = result.as_ref().is_ok_and(|s| {
            s.lines()
                .any(|l| l.starts_with("- [\"") && l.contains(" dialog with message "))
        });
        let safe = if alert {
            Err("BROWSER_PAGE_REFUSED: an alert is open")
        } else {
            self.guard()
        };
        if let Err(e) = safe {
            let _ = fs::remove_dir_all(self.root.join("playwright/.playwright-cli"));
            return Err(e);
        }
        result
    }
    pub(super) fn detach(&self) -> Result<()> {
        let runtime = self.runtime()?;
        let _lock = Lock::acquire(&runtime.join("lock")).map_err(|_| PROFILE)?;
        let reply = self.request(json!({"action":"close"}));
        if reply == Err(LOST) {
            return self.ended();
        }
        if reply?["result"] != "CLOSED" {
            return Err(CLOSED);
        }
        if self
            .tool(false, &["list"], false)?
            .contains("- job:\n  - status: open")
        {
            self.tool(false, &["-s=job", "detach"], false)?;
        }
        self.close_if_idle()
    }
    // No socket answers, which alone proves nothing. Chrome names its process in a link in
    // the profile and removes the link on a normal exit.
    fn ended(&self) -> Result<()> {
        let folder = self.folder()?;
        check_dir(&folder)?;
        let lock = folder.join("SingletonLock");
        let ended = match fs::read_link(&lock) {
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            Ok(name) => name
                .to_str()
                .and_then(|s| s.rsplit_once('-')?.1.parse().ok())
                .and_then(rustix::process::Pid::from_raw)
                .is_some_and(|pid| {
                    rustix::process::test_kill_process(pid) == Err(rustix::io::Errno::SRCH)
                }),
        };
        if !ended {
            refuse(&lock, "Chrome can still run");
            return Err(LOST);
        }
        // The page tool lists only sessions that still accept a connection.
        if self
            .tool(true, &["list", "--all"], false)?
            .contains("status: open")
        {
            return Err(LOST);
        }
        self.sweep()
    }
    fn attached(&self) -> Result<bool> {
        let listed = self.tool(true, &["list", "--all"], false)?;
        Ok(listed.contains("(attached)"))
    }
    // Both failed starts and normal closes hold the profile lock during this check.
    fn close_if_idle(&self) -> Result<()> {
        if !self.attached()? {
            self.tool(true, &["-s=keep", "close"], false)?;
            self.sweep()?;
        }
        Ok(())
    }
    // Removes what the keeper's page tool and Chrome saved. A page chose the names in the first
    // folder, so the folder decides and a warning never names a file. Nothing else reads these
    // files. The folders stay, because a running Chrome saves into one of them. The caller holds
    // the profile lock.
    fn sweep(&self) -> Result<()> {
        let keeper = self.runtime()?.join("keeper");
        let tmp = keeper.join("tmp");
        let warn = |folder: &Path, e: std::io::Error| {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("Playwright files are left in {folder:?}: {e}");
            }
        };
        let mut folders = vec![keeper.join(".playwright-cli")];
        match fs::read_dir(&tmp).and_then(Iterator::collect::<std::io::Result<Vec<_>>>) {
            Ok(entries) => folders.extend(entries.iter().map(fs::DirEntry::path).filter(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.starts_with("playwright-artifacts-"))
            })),
            Err(e) => warn(&tmp, e),
        }
        for folder in folders {
            if let Err(e) = empty(&folder) {
                warn(&folder, e);
            }
        }
        Ok(())
    }
}

// Only regular files of this user go. A link, a linked folder and a subfolder stay untouched. All
// steps use the opened folder, so a link that takes its place later changes nothing.
fn empty(folder: &Path) -> std::io::Result<()> {
    use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, fstat, openat, statat, unlinkat};
    let user = rustix::process::getuid().as_raw();
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let dir = openat(CWD, folder, flags, Mode::empty())?;
    if fstat(&dir)?.st_uid != user {
        return Err(std::io::Error::other("not a folder of this user"));
    }
    let mut result = Ok(());
    for entry in Dir::read_from(&dir)? {
        let removed = entry.and_then(|entry| {
            let meta = statat(&dir, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW)?;
            if FileType::from_raw_mode(meta.st_mode) == FileType::RegularFile && meta.st_uid == user
            {
                return unlinkat(&dir, entry.file_name(), AtFlags::empty());
            }
            Ok(())
        });
        if let Err(e) = removed
            && e != rustix::io::Errno::NOENT
        {
            result = Err(e.into());
        }
    }
    result
}
