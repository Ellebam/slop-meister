use super::*;
use std::io::Write;
const TOOL: &str = "BROWSER_PAGE_TOOL_FAILED: the page outcome is unknown";
const CLOSED: &str = "BROWSER_CLOSE_UNCONFIRMED";
const INSTALL: &str = "BROWSER_PREREQUISITE: run task browser:install";
const SECONDS: Duration = Duration::from_secs(60);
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
        if args.first() == Some(&"attach") {
            let script = work.join("own-tabs.cjs");
            fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&script)
                .and_then(|mut f| {
                    f.write_all(include_bytes!(
                        "../../../../src/skills/browser-login/scripts/own-tabs.cjs"
                    ))
                })
                .map_err(|_| STATE)?;
            config["browser"] = json!({"initPage":[script]});
            cmd.env("BROWSER_OWN_TAB", self.owner["own"].as_str().ok_or(STATE)?);
        }
        state::save(&work.join(".playwright/cli.config.json"), &config).map_err(|_| STATE)?;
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
        let out = process::run(&mut cmd, SECONDS, 1024 * 1024).map_err(|_| TOOL)?;
        if out.code != 0 {
            return Err(TOOL);
        }
        String::from_utf8(out.stdout).map_err(|_| TOOL)
    }
    pub(super) fn attach(&mut self, url: &str, hidden: bool) -> Result<()> {
        let runtime = self.runtime()?;
        let lock = Lock::acquire(&runtime.join("lock")).map_err(|_| PROFILE)?;
        let profiles = home()?.join(".local/state/slopmeister/browsers");
        private(&profiles)?;
        if cfg!(target_os = "macos")
            && process::run(
                Cmd::new("tmutil").arg("addexclusion").arg(&profiles),
                SECONDS,
                4096,
            )
            .map_err(|_| PROFILE)?
            .code
                != 0
        {
            return Err(PROFILE);
        }
        let folder = profiles.join(self.owner["profile"].as_str().ok_or(PROFILE)?);
        private(&folder)?;
        if !self
            .tool(true, &["list"], false)?
            .contains("- keep:\n  - status: open")
        {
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
                self.close_if_idle()?;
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
            self.close_if_idle()?;
            return Err("BROWSER_PAGE_NOT_REACHED");
        };
        self.owner["own"] = json!(target);
        self.save()?;
        self.tool(false, &["attach", "keep", "--session=job"], false)?;
        if self.tabs()?.len() != 1 {
            return Err("BROWSER_TAB_ISOLATION_FAILED");
        }
        drop(lock);
        if self.request(json!({"action":"load","url":url}))?["result"] != "LOADED" {
            return Err("BROWSER_PAGE_NOT_REACHED");
        }
        self.guard()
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
        if self.request(json!({"action":"close"}))?["result"] != "CLOSED" {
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
    // Both failed starts and normal closes hold the profile lock during this check.
    fn close_if_idle(&self) -> Result<()> {
        if !self
            .tool(true, &["list", "--all"], false)?
            .contains("(attached)")
        {
            self.tool(true, &["-s=keep", "close"], false)?;
        }
        Ok(())
    }
}
