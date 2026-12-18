use serde_json::{Value, json};
use slop_testkit::api::Sandbox;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

const SLOP: &str = env!("CARGO_BIN_EXE_slop");
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct World {
    sandbox: Sandbox,
    home: PathBuf,
}

impl World {
    fn new() -> Self {
        let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
        let home = sandbox.home().canonicalize().unwrap();
        Self { sandbox, home }
    }

    fn command(&self, program: &str) -> Command {
        let mut cmd = self.sandbox.command(program);
        cmd.env("HOME", &self.home)
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CEILING_DIRECTORIES", self.home.parent().unwrap())
            .env("TEST_CALLS", self.home.join("calls"))
            .env(
                "PLOT_SESSION_ORCA",
                Path::new(ROOT).join("fixtures/session/orca"),
            );
        cmd
    }

    fn slop(&self, args: &[&str]) -> Command {
        let mut cmd = self.command(SLOP);
        cmd.arg("--json").args(args);
        cmd
    }
}

fn result(cmd: &mut Command, code: i32) -> Value {
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(code), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("private-canary"));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    v.get("result").cloned().unwrap_or(v)
}

#[path = "session_worker/mail.rs"]
mod mail;

#[path = "session_worker/board.rs"]
mod board;

#[test]
fn meter_startup_usage_and_interval() {
    let world = World::new();
    let dir = world.home.join(".claude/projects/demo");
    fs::create_dir_all(&dir).unwrap();
    let log = dir.join("example.jsonl");
    let mut records = vec![
        json!({"type":"user","message":{"content":"private-canary"}}),
        json!({"type":"attachment","attachment":{"type":"tools","names":["mcp__demo__list"]}}),
    ];
    for (day, output) in [(1, 2), (1, 5), (2, 8)] {
        records.push(json!({"type":"assistant","timestamp":format!("2026-01-0{day}T00:00:00Z"),
            "cwd":"/work/demo-task","message":{"id":day.to_string(),"model":"sample","usage":{
                "input_tokens":12,"output_tokens":output,"cache_read_input_tokens":10,"cache_creation_input_tokens":3}}}));
    }
    fs::write(
        &log,
        records.iter().map(|r| format!("{r}\n")).collect::<String>(),
    )
    .unwrap();
    let startup = result(world.slop(&["meter", "startup"]).arg(log), 0);
    assert_eq!(startup["prompt_tokens"], 25);
    assert_eq!(startup["kickoff_bytes"], 14);
    assert_eq!(startup["mcp_servers"], json!(["demo"]));
    let usage = result(&mut world.slop(&["meter", "usage"]), 0);
    assert_eq!(usage["sessions"], 1);
    assert_eq!(usage["input"], 24);
    assert_eq!(usage["output"], 13);
    let mut census = world.slop(&[
        "meter",
        "census",
        "--since",
        "2026-01-01",
        "--until",
        "2026-01-02",
        "--plots",
        "demo",
    ]);
    let counts = result(&mut census, 0);
    assert_eq!(counts["cells"].as_array().unwrap().len(), 1);
    let cell = &counts["cells"][0];
    assert_eq!(cell["requests"], 1);
    assert_eq!(cell["output"], 5);
    assert_eq!(cell["input"], 25);
    assert_eq!(cell["plot"], "demo");
    fs::write(world.home.join("demo-NOTES.md"), "0123456789").unwrap();
    let limits = json!({"compact_tokens":{"claude":25,"codex":50},"debloat_bytes":8,"redispatch_compactions":2});
    let out = result(
        census
            .arg("--thresholds")
            .arg(limits.to_string())
            .arg("--notes-root")
            .arg(&world.home),
        0,
    );
    assert_eq!(
        out["notes_bytes"],
        json!({"n":1,"p50":10,"p90":10,"max":10})
    );
    assert_eq!(
        out["decisions"]["counts"],
        json!({"native-compaction/client":1})
    );
}

#[test]
fn worker_wait_and_activity() {
    let world = World::new();
    let ws = world.home.join("demo");
    fs::create_dir(&ws).unwrap();
    fs::write(
        ws.join("demo-NOTES.md"),
        "private-canary\nContext recovery owner: host:local\n",
    )
    .unwrap();
    fs::write(ws.join("work"), "hello").unwrap();
    let status = |record: &Value, code| {
        result(
            world
                .slop(&["worker", "status"])
                .env("TEST_WORKERS", record.to_string()),
            code,
        )
    };
    let agent = json!({"agentType":"codex","orcaSessionId":"demo","hasLivePty":true,"state":"done","agentWait":null});
    let mut record = json!({"truncated":false,"worktrees":[{"path":ws,"agents":[agent]}]});
    let answer = status(&record, 0);
    let row = &answer["workers"][0];
    assert_eq!(row.get("wait"), Some(&Value::Null));
    assert!(
        row["notesAt"].is_number() && row["workAt"].is_number(),
        "{row}"
    );
    assert_eq!(row["compactions"], "unknown");
    record["worktrees"][0]["agents"][0]
        .as_object_mut()
        .unwrap()
        .remove("agentWait");
    assert_eq!(status(&record, 0)["workers"][0]["wait"], "unknown");
    let mut closed = agent;
    closed["hasLivePty"] = false.into();
    record["worktrees"][0]["agents"]
        .as_array_mut()
        .unwrap()
        .push(closed);
    let answer = status(&record, 0);
    assert!(
        answer["workers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["workAt"].is_null())
    );
    record["truncated"] = true.into();
    status(&record, 1);
}

#[path = "session_worker/node.rs"]
mod node;
#[path = "session_worker/recovery.rs"]
mod recovery;
#[path = "session_worker/watch.rs"]
mod watch;
#[test]
fn bot_reset_uses_current_conversation() {
    let world = World::new();
    let home = &world.home;
    let bot = home.join(".orca/bots/demo");
    let watch = bot.join(".slopmeister-tmp/worker-watch");
    fs::create_dir_all(&watch).unwrap();
    fs::set_permissions(&watch, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(bot.join("bot.json"), r#"{"id":"demo"}"#).unwrap();
    let session = "00000000-0000-4000-8000-000000000001";
    let project = home.join(".claude/projects/demo");
    fs::create_dir_all(&project).unwrap();
    let log = project.join(format!("{session}.jsonl"));
    let save = |count| {
        let compact = r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"preTokens":100,"postTokens":43}}"#;
        let row = json!({"type":"assistant","cwd":bot,"sessionId":session,"message":{"model":"sample","id":"sample","usage":{"input_tokens":42,"output_tokens":1,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}});
        fs::write(
            &log,
            format!("{}{row}\n", format!("{compact}\n").repeat(count)),
        )
        .unwrap();
    };
    let configure = |cmd: &mut Command| {
        cmd.current_dir(&bot)
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .env("CLAUDE_CODE_SESSION_ID", session);
    };
    let decide = |client: &str, clear: bool, runs: Value, action: &str, count: u64| {
        let mut cmd = world.slop(&["redispatch", "bot"]);
        configure(&mut cmd);
        if clear {
            cmd.arg("--questions-clear");
        }
        cmd.env("TEST_CLIENT", client)
            .env("TEST_RUNS", runs.to_string());
        assert_eq!(
            result(&mut cmd, i32::from(action == "protected")),
            json!({"action":action,"compactions":count})
        );
    };
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let wrapper = bin.join("slop");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
echo "$*" >> "$HOME/hook-calls"
exec "$TEST_SLOP" "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let hook = |mode: &str| {
        let mut cmd = world.command("/bin/sh");
        configure(&mut cmd);
        let out = cmd
            .current_dir(home)
            .env("CLAUDE_PROJECT_DIR", &bot)
            .env("TEST_SLOP", SLOP)
            .arg(Path::new(ROOT).join("assets/home/claude/bot-housekeeping-hook.sh"))
            .arg(mode)
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert!(hook("watch").is_empty());
    assert!(!home.join("hook-calls").exists());
    slop_core::state::save(&watch.join("roster.json"), &json!({"workers":[]})).unwrap();
    assert!(hook("watch").is_empty());
    assert_eq!(
        fs::read_to_string(home.join("hook-calls")).unwrap(),
        "worker watch-ensure\n"
    );
    save(20);
    decide("claude", true, json!([]), "continue", 20);
    assert!(hook("compact").is_empty());
    save(21);
    assert!(hook("compact").contains("slop redispatch bot"));
    decide("claude", false, json!([]), "protected", 21);
    for previous in [
        json!({"status":"running"}),
        json!({"status":"completed","chatSessionId":"chat"}),
    ] {
        decide("claude", true, json!([previous]), "already-reset", 21);
    }
    decide(
        "claude",
        true,
        json!([{"status":"completed","chatSessionId":"other"}]),
        "reset",
        21,
    );
    let root = home.join(".gemini/antigravity-cli");
    fs::create_dir_all(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let db = root.join("conversation_summaries.db");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY,parent_conversation_id TEXT,workspace_uris TEXT,last_modified_time TEXT)").unwrap();
    for (day, count) in [(2, 1), (1, 25)] {
        let key = format!("00000000-0000-4000-8000-00000000000{day}");
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1,'',?2,?3)",
            [
                key.clone(),
                json!([format!("file://{}", bot.display())]).to_string(),
                format!("2026-01-0{day}"),
            ],
        )
        .unwrap();
        let dir = root.join("brain").join(key).join(".system_generated/logs");
        fs::create_dir_all(&dir).unwrap();
        let row = r##"{"type":"CHECKPOINT","source":"SYSTEM","status":"DONE","content":"# Resuming from a compaction"}"##;
        fs::write(
            dir.join("transcript.jsonl"),
            format!(
                "{}{}\n",
                format!("{row}\n").repeat(count),
                row.replace("DONE", "RUNNING")
            ),
        )
        .unwrap();
    }
    drop(conn);
    fs::set_permissions(&db, fs::Permissions::from_mode(0o600)).unwrap();
    decide("antigravity", true, json!([]), "continue", 1);
    let calls = fs::read_to_string(home.join("calls")).unwrap();
    assert_eq!(
        calls
            .lines()
            .filter(|s| s.starts_with("automations run "))
            .count(),
        1
    );
}

#[path = "session_worker/account.rs"]
mod account;

use slop_core::{
    hex::sha256,
    state::{load, save},
};
use std::os::unix::fs::symlink;

mod session_common;
use session_common::*;
fn identity(ws: &Path, tool: &str, session: &str) -> PathBuf {
    let digest = sha256(ws.as_os_str().as_encoded_bytes());
    let file = ws
        .parent()
        .unwrap()
        .join(format!(".local/state/slop/launch/{digest}.json"));
    private_dir(file.parent().unwrap());
    save(&file,&json!({"workspace":ws,"task":"demo","version":1,"state":"confirmed","tool":tool,"session_id":session})).unwrap();
    file
}
