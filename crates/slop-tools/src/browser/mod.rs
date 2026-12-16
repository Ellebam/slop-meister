use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["browser", "start"],
        flags: &[("profile", 1), ("mode", 1), ("private-display", 0)],
    },
    Command {
        path: &["browser", "run"],
        flags: &[],
    },
    Command {
        path: &["browser", "check"],
        flags: &[("step", 1)],
    },
    Command {
        path: &["browser", "fill"],
        flags: &[("step", 1)],
    },
    Command {
        path: &["browser", "close"],
        flags: &[],
    },
];

pub(crate) mod input;
mod orca;
mod playwright;
use regex::Regex;
use serde_json::{Value, json};
use slop_core::api::{config::Config, lock::Lock, paths::Paths, process, state};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command as Cmd, ExitCode};
use std::{env, fs, time::Duration};
type Result<T> = std::result::Result<T, &'static str>;
const STATE: &str = "BROWSER_STATE_REFUSED";
const BLOCKED: &str = "BROWSER_OPERATION_FAILED: do not retry submission";
const OPTION: &str = "BROWSER_OPTION_REFUSED";
const COMMAND: &str = "BROWSER_COMMAND_REFUSED";
const PROFILE: &str = "BROWSER_PROFILE_REFUSED";
const URL: &str = "BROWSER_URL_REFUSED";
const PREFIX: &str = "slopmeister-browser-";

fn home() -> Result<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(STATE)
}
fn workspace() -> Result<PathBuf> {
    env::var_os("SLOPMEISTER_SESSION_WORKSPACE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::current_dir().ok())
        .ok_or(STATE)?
        .canonicalize()
        .map_err(|_| STATE)
}
fn temp() -> Result<PathBuf> {
    Path::new("/tmp").canonicalize().map_err(|_| STATE)
}
fn check_dir(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata().map_err(|_| STATE)?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.mode() & 0o077 != 0
        || path.canonicalize().map_err(|_| STATE)? != path
    {
        return Err(STATE);
    }
    Ok(())
}
fn private(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|_| STATE)?;
    check_dir(path)
}
fn validate_profile(s: &str) -> Result<()> {
    if !Regex::new("^[a-z0-9][a-z0-9-]{0,31}$").unwrap().is_match(s) {
        return Err(PROFILE);
    }
    Ok(())
}
pub(super) struct Browser {
    root: PathBuf,
    owner: Value,
}
impl Browser {
    fn save(&self) -> Result<()> {
        state::save(&self.root.join("owner.json"), &self.owner).map_err(|_| STATE)
    }
    pub(super) fn open(path: &str) -> Result<Self> {
        let root = PathBuf::from(path);
        if root.parent() != Some(temp()?.as_path())
            || !root
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.starts_with(PREFIX))
        {
            return Err(STATE);
        }
        check_dir(&root)?;
        let owner: Value = state::load(&root.join("owner.json")).map_err(|_| STATE)?;
        if owner["worktree"] != json!(workspace()?)
            || owner["filtered"] != true
            || !owner["own"].is_string()
        {
            return Err(STATE);
        }
        let profile = owner["profile"].as_str().ok_or(STATE)?;
        match owner["mode"].as_str() {
            Some("orca") => orca::profile_id(profile)?,
            Some("playwright") => validate_profile(profile)?,
            _ => return Err(STATE),
        }
        Ok(Self { root, owner })
    }
    fn orca(&self) -> bool {
        self.owner["mode"] == "orca"
    }
    fn start(args: &clap::ArgMatches, url: &str) -> Result<Value> {
        let (origin, path) = input::address(url)?;
        let profile = args.get_one::<String>("profile").ok_or(PROFILE)?;
        let config =
            Config::load(&Paths::new(&home()?).map_err(|_| STATE)?, []).map_err(|_| STATE)?;
        let mode = args
            .get_one::<String>("mode")
            .map(String::as_str)
            .or_else(|| config.get("browser.mode").and_then(|v| v.as_str()))
            .unwrap_or("playwright");
        match mode {
            "orca" => orca::profile_id(profile)?,
            "playwright" => validate_profile(profile)?,
            _ => return Err("BROWSER_MODE_REFUSED"),
        }
        let dir = tempfile::Builder::new()
            .prefix(PREFIX)
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir_in(temp()?)
            .map_err(|_| STATE)?;
        let address = format!("{origin}{path}")
            .chars()
            .take(1024)
            .collect::<String>();
        let mut b = Self {
            root: dir.path().to_owned(),
            owner: json!({"worktree":workspace()?,"address":address,"profile":profile,"mode":mode}),
        };
        b.save()?;
        let private = args.get_flag("private-display");
        let result = if b.orca() {
            b.orca_start(url, private)
        } else {
            b.attach(url, private)
        };
        if let Err(e) = result {
            if b.owner["own"].is_string() && b.close().is_err() {
                eprintln!("Retain state {} for cleanup", dir.keep().display());
            }
            return Err(e);
        }
        b.owner["filtered"] = json!(true);
        b.save()?;
        Ok(
            json!({"result":"BROWSER_READY","state":dir.keep(),"url":address,"mode":mode,"profile":profile}),
        )
    }
    fn close(&self) -> Result<()> {
        if self.orca() {
            self.orca_close()?
        } else {
            self.detach()?
        }
        for entry in fs::read_dir(&self.root).map_err(|_| STATE)? {
            let file = entry.map_err(|_| STATE)?;
            if !matches!(file.file_name().to_str(), Some("owner.json" | "playwright"))
                || file.path().is_symlink()
            {
                return Err(STATE);
            }
        }
        if self.root.join("playwright").exists() {
            fs::remove_dir_all(self.root.join("playwright")).map_err(|_| STATE)?;
        }
        fs::remove_file(self.root.join("owner.json")).map_err(|_| STATE)?;
        fs::remove_dir(&self.root).map_err(|_| STATE)
    }
}
fn allowed(argv: &[&str]) -> Result<()> {
    let Some((cmd, args)) = argv.split_first() else {
        return Err(COMMAND);
    };
    if !matches!(
        *cmd,
        "goto"
            | "click"
            | "dblclick"
            | "fill"
            | "type"
            | "press"
            | "keydown"
            | "keyup"
            | "hover"
            | "select"
            | "check"
            | "uncheck"
            | "drag"
            | "download"
            | "upload"
            | "snapshot"
            | "find"
            | "eval"
            | "dialog-accept"
            | "dialog-dismiss"
            | "resize"
            | "go-back"
            | "go-forward"
            | "reload"
            | "mousemove"
            | "mousedown"
            | "mouseup"
            | "mousewheel"
            | "screenshot"
            | "tab-list"
            | "tab-close"
            | "tab-select"
            | "wait"
    ) {
        return Err(COMMAND);
    }
    for arg in args {
        if arg.starts_with('-')
            && !arg.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
            && !matches!(
                arg.split('=').next().unwrap(),
                "--modifiers"
                    | "--submit"
                    | "--depth"
                    | "--boxes"
                    | "--type"
                    | "--full-page"
                    | "--hires"
                    | "--regex"
                    | "--raw"
            )
        {
            return Err(OPTION);
        }
    }
    if *cmd == "goto" {
        input::address(args.first().ok_or(URL)?)?;
    }
    Ok(())
}
fn dispatch(action: &str, args: &clap::ArgMatches) -> Result<Value> {
    let values = args
        .get_many::<std::ffi::OsString>("operands")
        .ok_or(STATE)?
        .map(|s| s.to_str().ok_or(STATE))
        .collect::<Result<Vec<_>>>()?;
    let (path, argv) = values.split_first().ok_or(STATE)?;
    if action == "run" {
        allowed(argv)?
    } else if !argv.is_empty() {
        return Err(COMMAND);
    }
    if action == "start" {
        return Browser::start(args, path);
    }
    let mut b = Browser::open(path)?;
    match action {
        "run" => {
            let out = if b.orca() {
                b.orca_run(argv)?
            } else {
                b.page(argv)?
            };
            print!("{}", input::redact(&out));
            Ok(Value::Null)
        }
        "check" | "fill" => {
            let steps = args
                .get_many::<String>("step")
                .ok_or("BROWSER_STEP_REFUSED")?
                .map(String::as_str)
                .collect::<Vec<_>>();
            b.steps(&steps, action == "fill", None)
        }
        "close" => {
            b.close()?;
            Ok(json!({"result":"BROWSER_CLOSED"}))
        }
        _ => Err(COMMAND),
    }
}
pub fn run(action: &str, args: &clap::ArgMatches) -> ExitCode {
    let v =
        dispatch(action, args).unwrap_or_else(|e| json!({"result":"BROWSER_BLOCKED","reason":e}));
    if !v.is_null() {
        println!("{v}")
    }
    ExitCode::from(u8::from(v["result"] == "BROWSER_BLOCKED"))
}
