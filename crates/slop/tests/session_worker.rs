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

#[path = "session_worker/limits.rs"]
mod limits;

#[path = "session_worker/mail.rs"]
mod mail;

#[path = "session_worker/board.rs"]
mod board;

#[path = "session_worker/turn_end.rs"]
mod turn_end;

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
fn census_names_a_source_that_it_cannot_read() {
    let world = World::new();
    let dir = world.home.join(".claude/projects/demo");
    fs::create_dir_all(&dir).unwrap();
    let row = json!({"type":"assistant","timestamp":"2026-01-01T00:00:00Z","cwd":"/work/demo-task",
        "message":{"id":"1","model":"sample","usage":{"input_tokens":12,"output_tokens":5}}});
    fs::write(dir.join("example.jsonl"), format!("{row}\n")).unwrap();
    let census = |code, line: &str| {
        let mut cmd = world.slop(&["meter", "census", "--plots", "demo"]);
        cmd.args(["--since", "2026-01-01", "--until", "2026-01-02"]);
        let err = cmd.output().unwrap().stderr;
        assert_eq!(String::from_utf8(err).unwrap(), line);
        let counts = result(&mut cmd, code);
        assert_eq!(counts["cells"][0]["requests"], 1);
        counts["coverage"]["source_roots"].clone()
    };
    assert_eq!(census(0, "")["agy"], "missing");

    // A journal means that a write is under way, here in every try.
    let root = world.home.join(".gemini/antigravity-cli");
    fs::create_dir_all(&root).unwrap();
    let db = root.join("conversation_summaries.db");
    let writer = rusqlite::Connection::open(&db).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL;
        CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY,
        parent_conversation_id TEXT,workspace_uris TEXT,last_modified_time TEXT)",
        )
        .unwrap();
    drop(writer);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&db, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(census(0, "")["agy"], "present");
    let journal = db.with_extension("db-journal");
    fs::write(&journal, []).unwrap();
    fs::set_permissions(&journal, fs::Permissions::from_mode(0o644)).unwrap();
    let roots = census(1, "census incomplete, cannot read: agy\n");
    assert_eq!(roots["agy"], "unreadable");
    // A lost folder behind a link exists for the user, too.
    fs::create_dir(world.home.join(".codex")).unwrap();
    std::os::unix::fs::symlink("gone", world.home.join(".codex/sessions")).unwrap();
    let roots = census(1, "census incomplete, cannot read: agy, codex\n");
    assert_eq!(roots["codex"], "unreadable");
    let usage = result(&mut world.slop(&["meter", "usage"]), 0);
    assert_eq!(usage["sessions"], 1);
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
    assert_eq!(row["activityRead"], true);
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
            .all(|w| w["workAt"].is_null()
                && w["activityRead"] == false
                && w["compactions"] == "unknown")
    );
    record["truncated"] = true.into();
    let trunc = status(&record, 1);
    let trunc_err = trunc["error"].as_str().unwrap_or("");
    assert!(
        trunc_err.contains("orca worktree ps") && trunc_err.contains("Retry"),
        "{trunc}"
    );
}

#[test]
fn a_file_saved_during_the_status_call_keeps_its_time() {
    let world = World::new();
    let home = &world.home;
    let id = "00000000-0000-4000-8000-000000000001";
    let works = ["first", "second", "ahead"].map(|name| home.join(name));
    let agent = json!({"agentType":"claude","orcaSessionId":"demo","hasLivePty":true,"state":"working","agentWait":null});
    let trees = works.iter().map(|ws| json!({"path":ws,"agents":[agent]}));
    let record = json!({"truncated":false,"worktrees":trees.collect::<Vec<_>>()});
    for ws in &works {
        fs::create_dir(ws).unwrap();
    }
    private_dir(&works[0].join(".git"));
    identity(&works[1], "claude", id);
    // A clock error, not a file of this read.
    let ahead = std::time::SystemTime::now() + std::time::Duration::from_secs(300);
    for name in ["ahead-NOTES.md", "work"] {
        let file = fs::File::create(works[2].join(name)).unwrap();
        file.set_modified(ahead).unwrap();
    }
    let log = home.join(format!(".claude/projects/demo/{id}.jsonl"));
    write_file(&log, "", 0o600);
    // The read of the first worker takes a second, and the second one saves its files in it.
    let row = json!({"type":"assistant","cwd":works[1],"sessionId":id,"timestamp":"NOW","isApiErrorMessage":true,"error":"authentication_failed","message":{"model":"<synthetic>","content":[{"type":"text","text":"Login expired. Please run /login"}]}});
    let git = format!(
        r#"#!/bin/sh
if mkdir "$HOME/once" 2>/dev/null; then
    sleep 1.1
    echo note >"$HOME/second/second-NOTES.md"
    echo work >"$HOME/second/work"
    echo '{row}' | sed "s/NOW/$(date -u +%Y-%m-%dT%H:%M:%SZ)/" >"{}"
fi
"#,
        log.display()
    );
    write_file(&home.join("fake-bin/git"), git, 0o700);
    write_file(&home.join("fake-bin/lsof"), "#!/bin/sh\n", 0o700);
    let path = std::env::var("PATH").unwrap();
    let path = format!("{}:{path}", home.join("fake-bin").display());
    let answer = result(
        world
            .slop(&["worker", "status"])
            .env("PATH", path)
            .env("TEST_WORKERS", record.to_string()),
        0,
    );
    let row = &answer["workers"][1];
    assert!(home.join("once").exists() && row["workspace"] == json!(works[1]));
    let read = ["notesAt", "workAt"].map(|key| row[key].is_number());
    assert_eq!(
        json!([read, row["progressMinutes"], row["wait"]]),
        json!([[true, true], 0, "claude-login"]),
        "{row}"
    );
    let row = &answer["workers"][2];
    assert_eq!(row["workspace"], json!(works[2]));
    for key in ["notesAt", "workAt", "progressMinutes"] {
        assert!(row[key].is_null(), "{row}");
    }
}

#[test]
fn worker_status_own_host_alias() {
    let world = World::new();
    let cfg = world.home.join(".config/slop");
    private_dir(&cfg);
    write_file(&cfg.join("host"), "myhost\n", 0o600);
    let ws = world.home.join("demo");
    fs::create_dir(&ws).unwrap();
    fs::write(
        ws.join("demo-NOTES.md"),
        "# private-canary\nContext recovery owner: host:local\n",
    )
    .unwrap();
    fs::write(ws.join("work"), "hello").unwrap();
    let agent = json!({"agentType":"codex","orcaSessionId":"demo","hasLivePty":true,"state":"working","agentWait":null});
    let record = json!({"truncated":false,"worktrees":[{"path":ws,"agents":[agent]}]});
    let local = result(
        world
            .slop(&["worker", "status", "--environment", "local"])
            .env("TEST_WORKERS", record.to_string()),
        0,
    );
    let alias = result(
        world
            .slop(&["worker", "status", "--environment", "myhost"])
            .env("TEST_WORKERS", record.to_string()),
        0,
    );
    assert_eq!(alias["workers"], local["workers"]);
    assert_eq!(alias["hostScope"], local["hostScope"]);
    assert_eq!(
        alias["launchConfigurationMissing"],
        local["launchConfigurationMissing"]
    );
    let calls = fs::read_to_string(world.home.join("calls")).unwrap();
    assert_eq!(
        calls
            .lines()
            .filter(|l| l.starts_with("worktree ps --environment local "))
            .count(),
        2,
        "{calls}"
    );
    assert!(!calls.contains("--environment myhost"), "{calls}");
    // Verify `# private-canary` never leaks via `worker activity` either.
    let _ = result(
        &mut world.slop(&["worker", "activity", ws.to_str().unwrap()]),
        0,
    );
    // An unknown remote environment names the source and next action.
    let fake_orca = world.home.join("fail-orca");
    write_file(
        &fake_orca,
        r#"#!/bin/sh
printf '{"id":"local","ok":false,"error":{"code":"invalid_argument","message":"Unknown Orca server in --environment otherhost"}}\n'
exit 1
"#,
        0o700,
    );
    let err = result(
        world
            .slop(&["worker", "status", "--environment", "otherhost"])
            .env("PLOT_SESSION_ORCA", &fake_orca),
        1,
    );
    let msg = err["error"].as_str().unwrap_or("");
    assert!(
        msg.contains("orca worktree ps")
            && msg.contains("otherhost")
            && msg.contains("--environment local")
            && msg.contains("hosts.json"),
        "{err}"
    );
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
    write_file(
        &home.join(".local/bin/slop"),
        r#"#!/bin/sh
echo "$*" >> "$HOME/hook-calls"
exec "$TEST_SLOP" "$@"
"#,
        0o700,
    );
    let hook = |mode: &str| {
        let mut cmd = world.command("/bin/sh");
        configure(&mut cmd);
        let out = cmd
            .current_dir(home)
            .env("CLAUDE_PROJECT_DIR", &bot)
            .env("TEST_SLOP", SLOP)
            .env(
                "PATH",
                format!("{}/.local/bin:/usr/bin:/bin", home.display()),
            )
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
    std::os::unix::fs::symlink("slop", home.join(".local/bin/ikarus")).unwrap();
    assert!(hook("compact").contains("slop redispatch bot"));
    fs::create_dir_all(bot.join(".claude")).unwrap();
    fs::write(
        bot.join(".claude/settings.json"),
        r#"{"permissions":{"allow":["Bash(ikarus launch *)"]}}"#,
    )
    .unwrap();
    assert!(
        hook("compact").contains(r#"ikarus redispatch bot --workspace "$PWD" --questions-clear"#)
    );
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
    save(&file,&json!({"workspace":ws,"task":ws.file_name().unwrap().to_str(),"version":1,"state":"confirmed","tool":tool,"session_id":session})).unwrap();
    file
}

#[test]
fn slow_reader_ten_workers_and_incomplete_reads() {
    let world = World::new();
    let home = &world.home;
    let release_digest = "a".repeat(64);
    let root = home.join(".gemini/antigravity-cli");
    fs::create_dir_all(&root).unwrap();
    let db = root.join("conversation_summaries.db");
    let writer = rusqlite::Connection::open(&db).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&db, fs::Permissions::from_mode(0o644)).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
            CREATE TABLE conversation_summaries(
                conversation_id TEXT PRIMARY KEY,
                parent_conversation_id TEXT,
                workspace_uris TEXT,
                last_modified_time TEXT
            )",
        )
        .unwrap();
    let checkpoint = r##"{"type":"CHECKPOINT","source":"SYSTEM","status":"DONE","content":"# Resuming from a compaction"}"##;
    let launch_dir = home.join(".local/state/slop/launch");
    private_dir(&launch_dir);
    let mut worktrees = Vec::new();
    let mut workspaces = Vec::new();
    let mut sessions = Vec::new();
    for i in 0..10usize {
        let name = format!("demo-{i}");
        let ws = home.join(&name);
        fs::create_dir_all(&ws).unwrap();
        assert!(
            world
                .command("git")
                .args(["init", "-q"])
                .current_dir(&ws)
                .status()
                .unwrap()
                .success()
        );
        fs::write(ws.join("work"), format!("work-{i}\n")).unwrap();
        assert!(
            world
                .command("git")
                .args(["add", "work"])
                .current_dir(&ws)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            world
                .command("git")
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-q",
                    "-m",
                    "init",
                ])
                .current_dir(&ws)
                .status()
                .unwrap()
                .success()
        );
        let cfg = ws.join(".git/slopmeister-config");
        private_dir(&cfg);
        save(
            &cfg.join("state.json"),
            &json!({"version":3,"worktree":ws,"release":release_digest}),
        )
        .unwrap();
        fs::write(
            ws.join(format!("{name}-NOTES.md")),
            "Context recovery owner: host:local\n",
        )
        .unwrap();
        let sid = format!("00000000-0000-4000-8000-0000000000{i:02}");
        let digest = sha256(ws.as_os_str().as_encoded_bytes());
        save(
            &launch_dir.join(format!("{digest}.json")),
            &json!({"workspace":ws,"task":name,"version":1,"state":"confirmed","tool":"agy","session_id":sid}),
        )
        .unwrap();
        let log_dir = root.join("brain").join(&sid).join(".system_generated/logs");
        fs::create_dir_all(&log_dir).unwrap();
        fs::write(
            log_dir.join("transcript.jsonl"),
            format!("{checkpoint}\n").repeat(i),
        )
        .unwrap();
        writer
            .execute(
                "INSERT INTO conversation_summaries VALUES (?1,NULL,?2,?3)",
                [
                    sid.as_str(),
                    &json!([format!("file://{}", ws.display())]).to_string(),
                    &format!("2026-01-{:02}", i + 1),
                ],
            )
            .unwrap();
        worktrees.push(json!({
            "path": ws,
            "agents": [{
                "agentType": "antigravity",
                "orcaSessionId": format!("live-{i}"),
                "hasLivePty": true,
                "state": "working",
                "agentWait": null
            }]
        }));
        workspaces.push(ws);
        sessions.push(sid);
    }
    let record = json!({"truncated":false,"worktrees":worktrees});

    // Find the real git executable before putting our wrapper first on PATH.
    let real_git = std::env::var_os("PATH")
        .and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join("git"))
                .find(|candidate| candidate.is_file())
        })
        .expect("git binary on PATH");
    let bin = home.join("test-bin");
    fs::create_dir_all(&bin).unwrap();
    let lsof_log = home.join("lsof-calls");
    let seen_dir = home.join("git-seen");
    fs::create_dir_all(&seen_dir).unwrap();
    write_file(
        &bin.join("lsof"),
        "#!/bin/sh\necho call >> \"$TEST_LSOF_LOG\"\nif [ \"${TEST_FAIL_LSOF:-0}\" = 1 ]; then exit 1; fi\nexit 0\n",
        0o700,
    );
    write_file(
        &bin.join("git"),
        "#!/bin/sh\nset -eu\nname=$(basename \"$PWD\")\nif [ \"${TEST_FAIL_WS:-}\" = \"$name\" ]; then exit 2; fi\nif [ \"${TEST_SLOW_GIT:-0}\" = 1 ] && [ ! -e \"$TEST_SEEN/$name\" ]; then : > \"$TEST_SEEN/$name\"; sleep 0.9; fi\nexec \"$TEST_REAL_GIT\" \"$@\"\n",
        0o700,
    );
    let path_env = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());

    // 1. Slow reader (>8s across 10 workers): all 10 rows come back with real values and lsof runs once.
    let start = std::time::Instant::now();
    let mut cmd = world.slop(&["worker", "status", "--environment", "local"]);
    cmd.env("TEST_WORKERS", record.to_string())
        .env("PATH", &path_env)
        .env("TEST_REAL_GIT", &real_git)
        .env("TEST_LSOF_LOG", &lsof_log)
        .env("TEST_SEEN", &seen_dir)
        .env("TEST_SLOW_GIT", "1");
    let out = result(&mut cmd, 0);
    assert!(
        start.elapsed() >= std::time::Duration::from_secs(8),
        "slow reader must exceed old 8s cutoff: {:?}",
        start.elapsed()
    );
    let rows = out["workers"].as_array().unwrap();
    assert_eq!(rows.len(), 10);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["activityRead"], true, "row {i}: {row}");
        assert_eq!(row["compactions"], i, "row {i}: {row}");
        assert_eq!(row["release"], release_digest, "row {i}: {row}");
        assert!(
            row["notesAt"].is_u64() && row["workAt"].is_u64(),
            "row {i}: {row}"
        );
    }
    assert_eq!(
        fs::read_to_string(&lsof_log).unwrap().lines().count(),
        1,
        "lsof must run once per call, not once per worker"
    );

    // 2. Wrong input: one worker's transcript cannot be read; it reports "unknown" while the other 9 stay complete.
    let broken_log = root
        .join("brain")
        .join(&sessions[3])
        .join(".system_generated/logs/transcript.jsonl");
    fs::remove_file(&broken_log).unwrap();
    let mut cmd = world.slop(&["worker", "status", "--environment", "local"]);
    cmd.env("TEST_WORKERS", record.to_string())
        .env("PATH", &path_env)
        .env("TEST_REAL_GIT", &real_git)
        .env("TEST_LSOF_LOG", &lsof_log)
        .env("TEST_SEEN", &seen_dir);
    let out = result(&mut cmd, 0);
    let rows = out["workers"].as_array().unwrap();
    assert_eq!(rows[3]["activityRead"], true);
    assert_eq!(rows[3]["compactions"], "unknown");
    assert_eq!(rows[3]["release"], release_digest);
    for (i, row) in rows.iter().enumerate() {
        if i != 3 {
            assert_eq!(row["activityRead"], true, "row {i}: {row}");
            assert_eq!(row["compactions"], i, "row {i}: {row}");
        }
    }

    // 3. Incomplete read: one worker's workspace read fails; it shows distinct "incomplete" + activityRead=false, others stay complete.
    let mut cmd = world.slop(&["worker", "status", "--environment", "local"]);
    cmd.env("TEST_WORKERS", record.to_string())
        .env("PATH", &path_env)
        .env("TEST_REAL_GIT", &real_git)
        .env("TEST_LSOF_LOG", &lsof_log)
        .env("TEST_SEEN", &seen_dir)
        .env("TEST_FAIL_WS", "demo-5");
    let out = result(&mut cmd, 0);
    let rows = out["workers"].as_array().unwrap();
    assert_eq!(rows[5]["activityRead"], false, "{}", rows[5]);
    assert_eq!(rows[5]["compactions"], "incomplete", "{}", rows[5]);
    assert!(
        rows[5]["release"].is_null() && rows[5]["notesAt"].is_null() && rows[5]["workAt"].is_null()
    );
    for (i, row) in rows.iter().enumerate() {
        if i != 3 && i != 5 {
            assert_eq!(row["activityRead"], true, "row {i}: {row}");
            assert_eq!(row["compactions"], i, "row {i}: {row}");
        }
    }

    // 4. Shared process-list failure: failed lsof marks affected agy rows incomplete, not unknown.
    let mut cmd = world.slop(&["worker", "status", "--environment", "local"]);
    cmd.env("TEST_WORKERS", record.to_string())
        .env("PATH", &path_env)
        .env("TEST_REAL_GIT", &real_git)
        .env("TEST_LSOF_LOG", &lsof_log)
        .env("TEST_SEEN", &seen_dir)
        .env("TEST_FAIL_LSOF", "1");
    let out = result(&mut cmd, 0);
    for (i, row) in out["workers"].as_array().unwrap().iter().enumerate() {
        assert_eq!(row["activityRead"], false, "lsof-fail row {i}: {row}");
        assert_eq!(row["compactions"], "incomplete", "lsof-fail row {i}: {row}");
    }

    // 5. Shared agy store failure: unreadable DB marks affected agy rows incomplete, not unknown.
    drop(writer);
    fs::remove_file(&db).unwrap();
    let mut cmd = world.slop(&["worker", "status", "--environment", "local"]);
    cmd.env("TEST_WORKERS", record.to_string())
        .env("PATH", &path_env)
        .env("TEST_REAL_GIT", &real_git)
        .env("TEST_LSOF_LOG", &lsof_log)
        .env("TEST_SEEN", &seen_dir);
    let out = result(&mut cmd, 0);
    for (i, row) in out["workers"].as_array().unwrap().iter().enumerate() {
        assert_eq!(row["activityRead"], false, "db-fail row {i}: {row}");
        assert_eq!(row["compactions"], "incomplete", "db-fail row {i}: {row}");
    }
}
