use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["desktop", "start"],
        flags: &[("image", 1), ("view", 0)],
    },
    Command {
        path: &["desktop", "status"],
        flags: &[],
    },
    Command {
        path: &["desktop", "handover"],
        flags: &[],
    },
    Command {
        path: &["desktop", "takeover"],
        flags: &[],
    },
    Command {
        path: &["desktop", "shot"],
        flags: &[],
    },
    Command {
        path: &["desktop", "launch"],
        flags: &[("downloads", 1), ("wait", 1)],
    },
    Command {
        path: &["desktop", "ready"],
        flags: &[("image", 1), ("downloads", 1), ("wait", 1)],
    },
    Command {
        path: &["desktop", "stop"],
        flags: &[("abandon", 0)],
    },
    Command {
        path: &["desktop", "crop"],
        flags: &[],
    },
    Command {
        path: &["desktop", "click"],
        flags: &[("button", 1), ("double", 0)],
    },
    Command {
        path: &["desktop", "scroll"],
        flags: &[],
    },
    Command {
        path: &["desktop", "key"],
        flags: &[("field", 4)],
    },
    Command {
        path: &["desktop", "text"],
        flags: &[("field", 4)],
    },
    Command {
        path: &["desktop", "url"],
        flags: &[],
    },
    Command {
        path: &["desktop", "clip"],
        flags: &[],
    },
];

mod container;
mod input;
mod keys;
use clap::ArgMatches;
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, state};
use std::io::IsTerminal;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs, time::Duration};

type Result<T> = std::result::Result<T, &'static str>;
const STATE: &str = "DESKTOP_STATE_REFUSED";
const OTHER: &str = "DESKTOP_OTHER_SESSION";
const CONTROL: &str = "DESKTOP_OPERATOR_HAS_CONTROL";
const ARG: &str = "DESKTOP_ARGUMENT_REFUSED";
const IMAGE: &str = "DESKTOP_IMAGE_REQUIRED";
const GONE: &str = "DESKTOP_CONTAINER_CHANGED";
const START: &str = "DESKTOP_NOT_STARTED";
const SHOT: &str = "DESKTOP_LOOK_FIRST";
const CONNECTION: &str = "DESKTOP_DISCONNECTED";
const OPERATOR: &str = "operator";
const STARTER: &str = "DESKTOP_STARTED_BY_ANOTHER: give it back with slop desktop handover";
struct Desktop {
    root: PathBuf,
    data: Value,
}
impl Desktop {
    fn save(&self) -> Result<()> {
        state::save(&self.root.join("state.json"), &self.data).map_err(|_| STATE)
    }
    fn id(&self) -> Result<&str> {
        self.data["container"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(STATE)
    }
    fn reset(&mut self) -> Result<()> {
        self.data["shot"] = Value::Null;
        self.data["last"] = Value::Null;
        self.save()
    }
    fn owned(&self, task: &str) -> Result<()> {
        if self.data["owner"] == OPERATOR {
            return Err(CONTROL);
        }
        if self.data["owner"] != task || self.data["mode"] != "agent" {
            return Err(OTHER);
        }
        Ok(())
    }
    fn status(&self) -> Result<Value> {
        let facts = self.facts()?;
        Ok(
            json!({"result":"DESKTOP_STATUS","owner":self.data["owner"],"mode":self.data["mode"],
            "client":if facts["client"]=="1"{"connected"}else{"disconnected"}}),
        )
    }
    fn operate(
        &mut self,
        task: &str,
        action: &str,
        args: &ArgMatches,
        values: &[&str],
    ) -> Result<Value> {
        let current = container::current()?;
        if current.is_empty() {
            if action == "status" {
                return Ok(json!({"result":"DESKTOP_GONE"}));
            }
            if action == "stop" && args.get_flag("abandon") && self.data["started_by"] == task {
                return self.cleanup();
            }
        }
        if self.id()? != current {
            return Err(GONE);
        }
        match action {
            "status" => return self.status(),
            "takeover" => {
                if self.data["owner"] != OPERATOR {
                    self.owned(task)?
                }
                self.end_keeper()?;
                self.data["owner"] = json!(task);
                self.data["mode"] = json!("agent");
                self.reset()?;
                return Ok(json!({"result":"DESKTOP_AGENT_HAS_CONTROL"}));
            }
            "stop" => {
                if self.data["started_by"] != task {
                    if task == OPERATOR {
                        return Err(OTHER);
                    }
                    self.owned(task)?;
                    return Err(STARTER);
                }
                // The operator may end their own desktop while an agent has control.
                if task != OPERATOR && self.data["owner"] != OPERATOR {
                    self.owned(task)?;
                }
                return self.stop();
            }
            _ => self.owned(task)?,
        }
        match action {
            "handover" => {
                self.release()?;
                self.data["owner"] = json!(OPERATOR);
                self.data["mode"] = json!(OPERATOR);
                self.reset()?;
                self.keep()?;
                Ok(json!({"result":CONTROL,"port":self.data["port"]}))
            }
            "launch" => self.launch(args),
            "shot" | "crop" => self.shot(action, values),
            "clip" => self.clip(values),
            _ => self.input(action, args, values),
        }
    }
}

fn dispatch(action: &str, args: &ArgMatches) -> Result<Value> {
    let values = args
        .get_many::<std::ffi::OsString>("operands")
        .into_iter()
        .flatten()
        .map(|s| s.to_str().ok_or(ARG))
        .collect::<Result<Vec<_>>>()?;
    let count = match action {
        "click" => 2..=2,
        "crop" => 4..=4,
        "scroll" => 3..=3,
        "text" | "url" => 1..=1,
        "key" => 1..=32,
        "clip" => 0..=1,
        _ => 0..=0,
    };
    if !count.contains(&values.len()) {
        return Err(ARG);
    }
    let home = PathBuf::from(env::var_os("HOME").ok_or(STATE)?);
    let root = home.join(".local/state/slop/desktop");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&root)
        .map_err(|_| STATE)?;
    let meta = root.symlink_metadata().map_err(|_| STATE)?;
    if !meta.is_dir()
        || meta.mode() & 0o077 != 0
        || meta.uid() != rustix::process::getuid().as_raw()
        || root.canonicalize().map_err(|_| STATE)? != root
    {
        return Err(STATE);
    }
    let _lock = Lock::acquire(&root.join("lock")).map_err(|_| "DESKTOP_BUSY")?;
    let path = root.join("state.json");
    let missing =
        matches!(path.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound);
    if action == "status" && missing {
        return Ok(json!({"result":"DESKTOP_GONE",
            "next":"slop started no desktop. The operator starts one with slop desktop ready"}));
    }
    container::local()?;
    // Without a session, a person at a terminal may only start and stop their own desktop.
    let operator = matches!(action, "ready" | "stop")
        && env::var_os("SLOPMEISTER_SESSION_WORKSPACE").is_none()
        && std::io::stdin().is_terminal();
    let workspace = if operator {
        PathBuf::from(OPERATOR)
    } else {
        crate::ci::session::owner(&home).map_err(|_| "DESKTOP_NO_SESSION_IDENTITY")?
    };
    let task = workspace
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| operator || *s != OPERATOR)
        .ok_or(STATE)?;
    if matches!(action, "start" | "ready") {
        if !missing {
            return Err("DESKTOP_ALREADY_RUNNING");
        }
        let mut desktop = Desktop {
            root,
            data: Value::Null,
        };
        let result = desktop.start(task, args, action == "ready")?;
        if action == "ready" {
            desktop.launch(args)?;
            desktop.data["owner"] = json!(OPERATOR);
            desktop.data["mode"] = json!(OPERATOR);
            desktop.reset()?;
            desktop.keep()?;
        }
        return Ok(result);
    }
    if missing {
        return Err(START);
    }
    let data: Value = state::load(&path).map_err(|_| STATE)?;
    Desktop { root, data }.operate(task, action, args, &values)
}

pub fn run(action: &str, args: &ArgMatches) -> ExitCode {
    match dispatch(action, args) {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("{}", json!({"result":"DESKTOP_BLOCKED","reason":e}));
            ExitCode::FAILURE
        }
    }
}
