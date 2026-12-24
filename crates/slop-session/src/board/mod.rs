use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["board", "start"],
        flags: &[],
    },
    Command {
        path: &["board", "stop"],
        flags: &[],
    },
    Command {
        path: &["board", "status"],
        flags: &[],
    },
    Command {
        path: &["board", "post"],
        flags: &[
            ("run", 1),
            ("environment", 1),
            ("config", 1),
            ("board", 1),
            ("image", 1),
        ],
    },
    Command {
        path: &["board", "pickup"],
        flags: &[
            ("run", 1),
            ("environment", 1),
            ("config", 1),
            ("board", 1),
            ("number", 1),
            ("once", 0),
            ("expect", 1),
        ],
    },
    Command {
        path: &["board", "withdraw"],
        flags: &[
            ("run", 1),
            ("environment", 1),
            ("config", 1),
            ("board", 1),
            ("number", 1),
        ],
    },
    Command {
        path: &["board", "list"],
        flags: &[("run", 1), ("environment", 1), ("config", 1), ("board", 1)],
    },
];

pub(crate) mod desk;
mod pickup;
mod post;
pub(crate) mod review;
pub(crate) mod takeover;
pub(crate) mod transport;
use clap::ArgMatches;
use serde_json::{Value, json};
use slop_core::api::boardwire::{AgentReply, AgentRequest};
use std::io::{self, Write};
use std::process::ExitCode;
use transport::Endpoint;
type Result<T> = std::result::Result<T, &'static str>;
const LOST: &str = "uncertain_mutation";
const BAD: &str = "invalid board reply";
const TEXT: u64 = 16 * 1024;

fn arg<'a>(m: &'a ArgMatches, k: &str) -> Option<&'a str> {
    m.get_one::<String>(k).map(String::as_str)
}

struct Client<'a> {
    endpoint: Endpoint,
    run: &'a str,
    environment: Option<&'a str>,
}

impl<'a> Client<'a> {
    fn new(m: &'a ArgMatches) -> Result<Self> {
        Ok(Self {
            endpoint: Endpoint::resolve(arg(m, "board"), arg(m, "config"))?,
            run: arg(m, "run").ok_or("missing --run")?,
            environment: arg(m, "environment"),
        })
    }
    fn ask(&self, mut req: Value) -> Result<Value> {
        let env = self.environment.unwrap_or(match &self.endpoint {
            Endpoint::Remote(_, env) => env,
            _ => "",
        });
        let run = self.run;
        if !(run.strip_prefix("run_").is_some_and(|s| {
            (6..=40).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        }) || run.strip_prefix("bot:").is_some_and(|s| {
            (1..=64).contains(&s.len())
                && s.as_bytes()[0].is_ascii_alphanumeric()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })) || env.len() > 32
            || env.starts_with('-')
            || !env
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("invalid Run or environment");
        }
        req["run"] = run.into();
        req["environment"] = env.into();
        let reply = self.endpoint.call(&req)?;
        let wrong = match req["op"].as_str() {
            Some("take" | "post" | "remove" | "withdraw") => LOST,
            _ => BAD,
        };
        let parsed: AgentReply = serde_json::from_value(reply.clone()).map_err(|_| wrong)?;
        match (&parsed, req["op"].as_str()) {
            (AgentReply::Listing { .. }, Some("list")) => (),
            (AgentReply::Posted { url, .. }, Some("post"))
                if (url.starts_with("https://") || url.starts_with("http://"))
                    && !url.chars().any(|c| c.is_control() || c.is_whitespace()) => {}
            (AgentReply::Removed { .. }, Some("remove" | "withdraw"))
                if reply["removed"] == req["number"] => {}
            (AgentReply::Question(_), Some("read" | "take"))
                if reply["number"] == req["number"] => {}
            _ => return Err(wrong),
        }
        Ok(reply)
    }
}

pub(crate) fn board(request: &AgentRequest) -> Result<AgentReply> {
    let client = Client {
        endpoint: Endpoint::resolve(None, None)?,
        run: &request.run,
        environment: Some(&request.environment),
    };
    let req = serde_json::to_value(request).map_err(|_| BAD)?;
    let result = if req["op"] == "post" {
        let mut v = client.post(req)?;
        v.as_object_mut().unwrap().remove("board");
        v
    } else {
        client.ask(req)?
    };
    serde_json::from_value(result).map_err(|_| BAD)
}

pub(crate) use post::question;

fn print(json: bool, code: u8, value: &Value) -> Result<()> {
    let mut out = io::stdout().lock();
    let v = if json {
        json!({"v":1,"ok":code==0,"exit_code":code,"result":value})
    } else {
        value.clone()
    };
    writeln!(out, "{v}")
        .and_then(|_| out.flush())
        .map_err(|_| "could not print board answer")
}

fn execute(op: &str, m: &ArgMatches) -> Result<u8> {
    let json = m.get_flag("json");
    let reply = match op {
        "start" | "status" | "stop" => transport::lifecycle(op)?,
        "post" => post::stdin(m)?,
        "list" => Client::new(m)?.ask(json!({"op":"list"}))?,
        "withdraw" | "pickup" => {
            let n = arg(m, "number")
                .and_then(|n| n.parse::<u64>().ok())
                .filter(|n| *n != 0)
                .ok_or("invalid --number")?;
            arg(m, "board").ok_or("numbered request requires --board")?;
            let client = Client::new(m)?;
            if op == "pickup" {
                return pickup::pickup(m, &client, n);
            }
            client.ask(json!({"op":"withdraw","number":n}))?
        }
        _ => return Err("unknown board operation"),
    };
    print(json, 0, &reply)?;
    Ok(0)
}

pub(crate) fn run(op: &str, m: &ArgMatches) -> ExitCode {
    match execute(op, m) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            if m.get_flag("json") {
                println!("{}", json!({"v":1,"ok":false,"exit_code":1,"error":error}))
            } else {
                eprintln!("board: {error}")
            }
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn clear(run: &str) -> Result<bool> {
    use rusqlite::{Connection, OpenFlags};
    use slop_core::api::hosts;
    use std::os::unix::fs::MetadataExt;
    let root = transport::directory()?;
    let cfg = transport::config_dir()?;
    let remote = !hosts::read(&cfg.join("hosts.json"), hosts::Part::Board)
        .map_err(|_| BAD)?
        .is_empty();
    let mode = transport::mode()?;
    if mode.as_deref() == Some("remote") && !remote {
        return Ok(false);
    }
    let exists = |path: &std::path::Path| match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(BAD),
    };
    let local = mode.as_deref() == Some("local")
        || exists(&root.join("agent.sock"))?
        || (!remote && mode.is_none() && exists(&cfg.join("board.json"))?);
    let db = root.join("board.sqlite3");
    let offline = !local && exists(&db)?;
    if !local && !remote && !offline {
        return Ok(true);
    }
    if !run.strip_prefix("run_").is_some_and(|s| {
        (6..=40).contains(&s.len()) && slop_core::api::hex::is_lower_hex(s, s.len())
    }) {
        return Err(BAD);
    }
    for (enabled, name) in [(remote, "remote"), (local, "local")] {
        if enabled {
            let client = Client {
                endpoint: Endpoint::resolve(Some(name), None)?,
                run,
                environment: None,
            };
            if !client.ask(json!({"op":"list"}))?["questions"]
                .as_array()
                .is_some_and(|list| list.iter().all(review::is))
            {
                return Ok(false);
            }
        }
    }
    if offline {
        let meta = db.symlink_metadata().map_err(|_| BAD)?;
        if !meta.is_file()
            || meta.uid() != rustix::process::getuid().as_raw()
            || db.canonicalize().map_err(|_| BAD)? != db
        {
            return Err(BAD);
        }
        let conn = Connection::open_with_flags(
            db,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(|_| BAD)?;
        conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
            .map_err(|_| BAD)?;
        return conn
            .query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM question WHERE run=? AND environment='' AND
                 coalesce(json_extract(details,'$.actions[0].kind'),'')!='review')",
                [run],
                |r| r.get(0),
            )
            .map_err(|_| BAD);
    }
    Ok(true)
}

#[test]
fn remote_questions_must_be_checked_before_redispatch() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    if let Ok(case) = std::env::var("BOARD_CLEAR_CHILD") {
        let error = clear("run_abcdef").unwrap_err();
        if case == "legacy" {
            assert!(error.contains("ikarus onboard --adopt-existing"));
        }
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let cfg = home.path().join(".config/slop");
    fs::create_dir_all(&cfg).unwrap();
    let inventory = cfg.join("hosts.json");
    fs::write(&inventory, r#"{"board":{"hosts":{"relay":{}}}}"#).unwrap();
    fs::set_permissions(inventory, fs::Permissions::from_mode(0o600)).unwrap();
    for case in ["current", "legacy"] {
        if case == "legacy" {
            fs::rename(&cfg, home.path().join(".config/slopmeister")).unwrap();
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .env_clear()
            .env("HOME", home.path().canonicalize().unwrap())
            .env("BOARD_CLEAR_CHILD", case)
            .arg("remote_questions_must_be_checked_before_redispatch")
            .status()
            .unwrap();
        assert!(status.success());
    }
}

#[test]
fn a_question_for_one_more_review_does_not_hold_a_redispatch() {
    if std::env::var("BOARD_CLEAR_CHILD").is_ok() {
        assert_eq!(clear("run_abcdef"), Ok(true));
        assert_eq!(clear("run_abcdee"), Ok(false));
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let dir = root.join(".local/state/slopmeister/board");
    std::fs::create_dir_all(&dir).unwrap();
    let db = rusqlite::Connection::open(dir.join("board.sqlite3")).unwrap();
    db.execute_batch(
        r#"CREATE TABLE question(run TEXT,environment TEXT,details TEXT);
        INSERT INTO question VALUES('run_abcdef','','{"actions":[{"kind":"review"}]}');
        INSERT INTO question VALUES('run_abcdee','','{"actions":[{"kind":"review"}]}');
        INSERT INTO question VALUES('run_abcdee','','{}');"#,
    )
    .unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .env_clear()
        .env("HOME", root)
        .env("BOARD_CLEAR_CHILD", "review")
        .arg("a_question_for_one_more_review_does_not_hold_a_redispatch")
        .status()
        .unwrap();
    assert!(status.success());
}
