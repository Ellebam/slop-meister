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
        path: &["browser", "code"],
        flags: &[],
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
const LOST: &str = "BROWSER_CONNECTION_LOST";

// The caller sees the path and the failed check, never the content of the file.
fn refuse(path: &Path, why: impl std::fmt::Display) -> &'static str {
    eprintln!("Refused {path:?}: {why}");
    STATE
}

fn home() -> Result<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(STATE)
}
fn workspace() -> Result<PathBuf> {
    let path = env::var_os("SLOPMEISTER_SESSION_WORKSPACE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::current_dir().ok())
        .ok_or(STATE)?;
    path.canonicalize().map_err(|e| refuse(&path, e))
}
fn temp() -> Result<PathBuf> {
    let path = Path::new("/tmp");
    path.canonicalize().map_err(|e| refuse(path, e))
}
fn own(meta: &fs::Metadata) -> bool {
    meta.uid() == rustix::process::getuid().as_raw()
}
fn check_dir(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata().map_err(|e| refuse(path, e))?;
    let why = if !meta.is_dir() {
        "not a folder"
    } else if !own(&meta) {
        "another user owns it"
    } else if meta.mode() & 0o077 != 0 {
        "other users have access"
    } else if path.canonicalize().map_err(|e| refuse(path, e))? != path {
        "the path contains a link"
    } else {
        return Ok(());
    };
    Err(refuse(path, why))
}
fn private(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|e| refuse(path, e))?;
    check_dir(path)
}
fn validate_profile(s: &str) -> Result<()> {
    if !slop_core::api::validate::is_slug(s, 32) {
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
        let path = self.root.join("owner.json");
        state::save(&path, &self.owner).map_err(|e| refuse(&path, e))
    }
    pub(super) fn open(path: &str) -> Result<Self> {
        let root = PathBuf::from(path);
        if root.parent() != Some(temp()?.as_path())
            || !root
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix(PREFIX))
                .is_some_and(|s| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        {
            // The argument can be a sign-in address, so it is not repeated.
            eprintln!("Refused: the argument is no browser state folder");
            return Err(STATE);
        }
        check_dir(&root)?;
        let path = root.join("owner.json");
        let owner: Value = state::load(&path).map_err(|e| refuse(&path, e))?;
        if owner["worktree"] != json!(workspace()?) {
            return Err(refuse(&path, "it belongs to another worktree"));
        }
        if owner["filtered"] != true || !owner["own"].is_string() {
            return Err(refuse(&path, "its start did not finish"));
        }
        let profile = owner["profile"].as_str().ok_or(STATE)?;
        match owner["mode"].as_str() {
            Some("orca") => orca::profile_id(profile)?,
            Some("playwright") => validate_profile(profile)?,
            _ => return Err(refuse(&path, "unknown browser mode")),
        }
        Ok(Self { root, owner })
    }
    fn orca(&self) -> bool {
        self.owner["mode"] == "orca"
    }
    fn start(args: &clap::ArgMatches, url: &str) -> Result<Value> {
        let (origin, path) = input::address(url)?;
        let profile = args.get_one::<String>("profile").ok_or(PROFILE)?;
        let paths = Paths::new(&home()?).map_err(|_| STATE)?;
        let config = Config::load(&paths, []).map_err(|e| refuse(&paths.config(), e.kind()))?;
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
            .map_err(|e| refuse(Path::new("/tmp"), e))?;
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
        let open = self.mailing()?;
        if self.orca() {
            self.orca_close()?
        } else {
            self.detach()?
        }
        // A fill that takes a mailed code ends with its tab and removes its own folder.
        for _ in 0..30 {
            if !open.iter().any(|p| p.exists()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let root = &self.root;
        let mut checked = vec![];
        for entry in fs::read_dir(root).map_err(|e| refuse(root, e))? {
            let entry = entry.map_err(|e| refuse(root, e))?;
            let path = entry.path();
            let meta = entry.metadata().map_err(|e| refuse(&path, e))?;
            let name = entry.file_name();
            // A killed command leaves its helper folder or file, as tempfile names it.
            let known = name.to_str().is_some_and(|name| {
                matches!(name, "owner.json" | "playwright")
                    || name.strip_prefix(".tmp").is_some_and(|s| {
                        s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric())
                    })
            });
            if !known || !own(&meta) || !(meta.is_file() || meta.is_dir()) {
                return Err(refuse(&path, "unknown entry"));
            }
            if name != "owner.json" {
                checked.push((path, meta.is_dir()));
            }
        }
        // Remove only what was checked, and owner.json last, so a failed close can run again.
        for (path, folder) in checked {
            let removed = if folder {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            if let Err(e) = removed
                && path.exists()
            {
                return Err(refuse(&path, e));
            }
        }
        let owner = root.join("owner.json");
        fs::remove_file(&owner).map_err(|e| refuse(&owner, e))?;
        fs::remove_dir(root).map_err(|e| refuse(root, e))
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
        "code" => b.code(),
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
