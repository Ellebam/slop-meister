use super::*;
const ERROR: &str = "BROWSER_ORCA_UNAVAILABLE";
pub(super) fn profile_id(value: &str) -> Result<()> {
    if Regex::new("^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$")
        .unwrap()
        .is_match(value)
    {
        Ok(())
    } else {
        Err(PROFILE)
    }
}

impl Browser {
    fn orca_call(&self, argv: &[&str], create: bool) -> Result<Value> {
        let mut cmd = Cmd::new("orca");
        cmd.args(argv)
            .arg("--json")
            .args(["--environment", "local"]);
        if argv != ["tab", "profile", "list"] {
            cmd.arg("--worktree")
                .arg(format!("path:{}", workspace()?.display()));
        }
        if !create {
            let page = self.owner["own"].as_str().ok_or(STATE)?;
            cmd.args(["--page", page]);
        }
        for var in [
            "BROWSER_LOGIN_USERNAME",
            "BROWSER_LOGIN_PASSWORD",
            "BROWSER_LOGIN_OTP",
        ] {
            cmd.env_remove(var);
        }
        let out =
            process::run(&mut cmd, Duration::from_secs(60), 1024 * 1024).map_err(|_| ERROR)?;
        let reply: Value = serde_json::from_slice(&out.stdout).map_err(|_| ERROR)?;
        if out.code != 0 || reply["ok"] != true {
            return Err(ERROR);
        }
        Ok(reply["result"].clone())
    }
    pub(super) fn orca_start(&mut self, url: &str, hidden: bool) -> Result<()> {
        let profile = self.owner["profile"].as_str().ok_or(PROFILE)?;
        let profiles = self.orca_call(&["tab", "profile", "list"], true)?;
        if !profiles["profiles"].as_array().is_some_and(|items| {
            items
                .iter()
                .any(|p| p["id"] == profile && p["scope"] == "isolated")
        }) {
            return Err(PROFILE);
        }
        let mut cmd = vec![
            "tab",
            "create",
            "--url",
            "about:blank",
            "--profile",
            profile,
        ];
        if hidden {
            cmd.push("--headless")
        }
        let result = self.orca_call(&cmd, true)?;
        let id = result["browserPageId"]
            .as_str()
            .or_else(|| result["tab"]["browserPageId"].as_str())
            .ok_or(ERROR)?;
        profile_id(id).map_err(|_| ERROR)?;
        self.owner["own"] = json!(id);
        self.save()?;
        self.orca_run(&["goto", url])?;
        Ok(())
    }
    fn orca_guard(&self) -> Result<()> {
        let reply = self.orca_call(&["tab", "profile", "show"], false)?;
        if reply["browserPageId"] != self.owner["own"]
            || reply["profileId"] != self.owner["profile"]
        {
            return Err(STATE);
        }
        Ok(())
    }
    pub(super) fn orca_close(&self) -> Result<()> {
        self.orca_guard()?;
        if self.orca_call(&["tab", "close"], false)?["closed"] != true {
            return Err(ERROR);
        }
        Ok(())
    }
    pub(super) fn orca_run(&self, args: &[&str]) -> Result<String> {
        self.orca_guard()?;
        let path;
        let cmd = match args {
            [cmd @ ("snapshot" | "reload" | "wait" | "screenshot")] => vec![*cmd],
            ["snapshot", selector] => vec!["snapshot", "--selector", selector],
            ["wait", selector] => vec!["wait", "--selector", selector],
            ["go-back"] => vec!["back"],
            ["go-forward"] => vec!["forward"],
            ["goto", url] => vec!["goto", "--url", url],
            ["press", key] => vec!["keypress", "--key", key],
            ["dialog-accept"] => vec!["dialog", "accept"],
            ["dialog-dismiss"] => vec!["dialog", "dismiss"],
            [
                cmd @ ("click" | "dblclick" | "hover" | "check" | "uncheck"),
                element,
            ] => vec![*cmd, "--element", element],
            [cmd @ ("fill" | "select"), element, value] => {
                vec![*cmd, "--element", element, "--value", value]
            }
            ["upload", element, file] => {
                let input = Path::new(file).canonicalize().map_err(|_| COMMAND)?;
                if !input.is_file()
                    || !input.starts_with(workspace()?)
                    || input.as_os_str().as_encoded_bytes().contains(&b',')
                {
                    return Err(COMMAND);
                }
                path = input;
                vec![
                    "upload",
                    "--element",
                    element,
                    "--files",
                    path.to_str().ok_or(COMMAND)?,
                ]
            }
            ["download", element] => {
                path = self.root.join("playwright");
                private(&path)?;
                let dest = tempfile::Builder::new()
                    .prefix("download-")
                    .tempdir_in(&path)
                    .map_err(|_| STATE)?
                    .keep()
                    .join("file");
                let dest = dest.to_str().ok_or(STATE)?;
                self.orca_call(&["download", "--selector", element, "--path", dest], false)?;
                return Ok(format!("{dest}\n"));
            }
            ["mousewheel", dx, dy] => vec!["mouse", "wheel", "--dx", dx, "--dy", dy],
            _ => return Err(COMMAND),
        };
        if cmd
            .iter()
            .any(|a| matches!(*a, "--page" | "--worktree" | "--environment" | "--profile"))
        {
            return Err(OPTION);
        }
        let result = self.orca_call(&cmd, false)?;
        if let Some(id) = result.get("browserPageId")
            && id != &self.owner["own"]
        {
            return Err(STATE);
        }
        Ok(format!("{result}\n"))
    }
}
