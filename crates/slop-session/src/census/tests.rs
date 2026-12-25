use crate::usage::MAX_FILES;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

const VAULT: &str = "/home/me/.slopmeister/vault";

fn write(path: &Path, rows: &[Value]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    fs::write(path, text).unwrap();
}

/// The census of one made-up day. `north` and `south` are client fields.
fn census(home: &Path) -> Value {
    // The reader refuses links, and the macOS temp folder lies behind one.
    let home = &home.canonicalize().unwrap();
    let index = home.join("fields/_INDEX.md");
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    fs::write(
        index,
        "## Engagements\n| Name | ID |\n|---|---|\n| North | north |\n| East | far-east |\n## Archived\n| South | south |\n| [[x\\|X]] | acme.test |\n## Own\n| Tools | tools |\n",
    )
    .unwrap();
    let mut command = clap::Command::new("census");
    for (flag, _) in super::COMMANDS[0].flags {
        command = command.arg(clap::Arg::new(*flag).long(*flag));
    }
    let args = [
        "census",
        "--since",
        "2026-01-01",
        "--until",
        "2026-01-02",
        "--plots",
        "slopmeister,north,tools",
        "--home",
        home.to_str().unwrap(),
    ];
    let clients = super::vault::client_fields(home);
    super::count(&command.get_matches_from(args), clients).unwrap()
}

fn user(text: &str) -> Value {
    json!({"type":"user","timestamp":"2026-01-01T01:00:00Z","message":{"content":text}})
}

fn answer(id: &str, cwd: &str, content: Value) -> Value {
    json!({"type":"assistant","timestamp":"2026-01-01T02:00:00Z","cwd":cwd,"message":{"id":id,
        "model":"claude-sonnet-5-5","content":content,"usage":{"input_tokens":10,"output_tokens":2,
        "cache_read_input_tokens":0,"cache_creation_input_tokens":0}}})
}

fn call(id: &str, name: &str, input: Value) -> Value {
    json!([{"type":"tool_use","id":id,"name":name,"input":input}])
}

fn output(id: &str, text: &str) -> Value {
    json!({"type":"user","timestamp":"2026-01-01T02:00:01Z","toolUseResult":{},
        "message":{"content":[{"type":"tool_result","tool_use_id":id,"content":text}]}})
}

fn response(payload: Value) -> Value {
    json!({"type":"response_item","timestamp":"2026-01-01T03:00:00Z","payload":payload})
}

#[test]
fn prompts_and_their_requests_carry_no_text() {
    let home = tempfile::tempdir().unwrap();
    let logs = home.path().join(".claude/projects/demo");
    let cwd = "/work/slopmeister-7-demo";
    let mut early = answer("a0", cwd, json!([]));
    early["timestamp"] = "2025-12-31T23:00:00Z".into();
    write(
        &logs.join("main.jsonl"),
        &[
            early,
            user("Mode: spine\n\nGoal: a demo\nDone when:\n- it works"),
            answer("a1", cwd, json!([])),
            user("You have 1 orchestration message. Run it."),
            answer("a2", cwd, json!([])),
            json!({"type":"attachment","timestamp":"2026-01-01T02:00:00Z",
                "attachment":{"type":"queued_command","prompt":"private words"}}),
            user("<system-reminder>not a prompt"),
            answer("a3", cwd, json!([])),
            user("[relayed by a manager] go"),
            answer("a4", cwd, json!([])),
        ],
    );
    write(
        &logs.join("main/subagents/agent-1.jsonl"),
        &[answer(
            "s1",
            cwd,
            call("t1", "Edit", json!({"file_path":"/work/x"})),
        )],
    );
    // A task of another plot keeps its name inside the census.
    write(
        &logs.join("other.jsonl"),
        &[answer("b1", "/work/tools-secret-task", json!([]))],
    );
    let result = census(home.path());
    assert_eq!(
        result["messages"],
        json!({"W1":{"messages":{"kickoff":1,"notice":1,"operator":1,"relay":1},
            "requests":{"kickoff":1,"none":2,"notice":1,"operator":1,"relay":1}}})
    );
    let text = result.to_string();
    assert!(!text.contains("private words") && !text.contains("secret"));
}

#[test]
fn a_named_field_and_a_listed_path_are_two_numbers() {
    let cases = [
        (
            "Read",
            json!({"file_path":format!("{VAULT}/fields/south/note.md")}),
            "text",
            "named",
        ),
        (
            "Bash",
            json!({"command":format!("cd {VAULT}/fields/south && ls")}),
            "note.md",
            "named",
        ),
        // Quotes and line ends stand escaped in the input of a call.
        (
            "Bash",
            json!({"command":format!("cd \"{VAULT}/fields/south\" && cat a.md")}),
            "text",
            "named",
        ),
        (
            "Bash",
            json!({"command":format!("cd {VAULT}/fields/south\ncat a.md")}),
            "text",
            "named",
        ),
        // The call names the field, so its own listing is not a second case.
        (
            "Grep",
            json!({"path":format!("{VAULT}/fields/south/")}),
            "fields/south/note.md:1",
            "named",
        ),
        (
            "Grep",
            json!({"path":VAULT,"pattern":"x"}),
            "fields/south/note.md:1: x",
            "listed",
        ),
        (
            "Bash",
            json!({"command":format!("rg -l x {VAULT}")}),
            "a\n/v/_archived/south/n.md",
            "listed",
        ),
    ];
    for (name, input, text, kind) in cases {
        let home = tempfile::tempdir().unwrap();
        write(
            &home.path().join(".claude/projects/demo/main.jsonl"),
            &[
                answer("a1", "/work/north-1", call("t1", name, input)),
                output("t1", text),
            ],
        );
        let result = census(home.path());
        let exposure = &result["vault"]["weeks"]["W1"]["claude"]["exposure"];
        let other = if kind == "named" { "listed" } else { "named" };
        assert_eq!(
            exposure,
            &json!({"client_sessions":1,"plots":{"north":{
                kind:{"sessions":1,"pairs":1},other:{"sessions":0,"pairs":0}}}}),
            "{name} {kind}"
        );
        assert!(!result.to_string().contains("note.md"));
    }
}

#[test]
fn own_fields_pointers_and_failed_calls_are_no_exposure() {
    let home = tempfile::tempdir().unwrap();
    let read = |path: &str| json!({"file_path":format!("{VAULT}/fields/{path}")});
    let mut failed = output("t2", "no such file");
    failed["message"]["content"][0]["is_error"] = true.into();
    write(
        &home.path().join(".claude/projects/demo/main.jsonl"),
        &[
            answer(
                "a1",
                "/work/north-1",
                call("t1", "Read", read("north/a.md")),
            ),
            output("t1", "see [[fields/south/b.md]]"),
            answer(
                "a2",
                "/work/north-1",
                call("t2", "Read", read("south/b.md")),
            ),
            failed,
            answer(
                "a3",
                "/work/north-1",
                call("t3", "Read", read("tools/c.md")),
            ),
            output("t3", "text"),
        ],
    );
    let vault = &census(home.path())["vault"];
    assert_eq!(
        vault["weeks"]["W1"]["claude"]["exposure"],
        json!({"client_sessions":1,"plots":{}})
    );
}

#[test]
fn reads_searches_and_bytes_cover_both_clients() {
    let home = tempfile::tempdir().unwrap();
    let cwd = "/work/tools-1";
    let bash = |command: &str| json!({"command":format!("cd {VAULT} && {command}")});
    write(
        &home.path().join(".claude/projects/demo/main.jsonl"),
        &[
            answer("a1", cwd, call("t1", "Bash", bash("rg 'a|b' . | head -5"))),
            output("t1", "é"),
            answer("a2", cwd, call("t2", "Bash", bash("ls; cat x.md"))),
            output("t2", &"x".repeat(8001)),
            answer(
                "a3",
                cwd,
                call("t3", "Bash", json!({"command":"cat /work/x"})),
            ),
            output("t3", "outside the vault"),
        ],
    );
    let exec = |id: &str, command: &str| {
        let input = format!("run({{cmd: \"{command}\"}})");
        response(json!({"type":"custom_tool_call","name":"exec","call_id":id,"input":input}))
    };
    let done = |id: &str, text: &str| {
        response(json!({"type":"custom_tool_call_output","call_id":id,"output":[{"text":text}]}))
    };
    write(
        &home
            .path()
            .join(".codex/sessions/2026/01/01/rollout-1.jsonl"),
        &[
            json!({"type":"session_meta","payload":{"id":"c1","cwd":"/work/north-1"}}),
            exec("c1", &format!("rg x {VAULT}/fields")),
            done("c1", r#"{"output":"one\nfields/south/n.md:1\n"}"#),
            exec("c2", &format!("cat {VAULT}/fields/north/a.md")),
        ],
    );
    let week = &census(home.path())["vault"]["weeks"]["W1"];
    let claude = &week["claude"];
    assert_eq!(
        claude["bytes"],
        json!({"tools":{"sessions":1,"p50":8003,"p90":8003,"total":8003}})
    );
    let reads = json!({"reads":1,"large":1,"share":1.0,"no_result":0});
    assert_eq!(
        claude["reads"],
        json!({"all":reads,"plots":{"tools":reads}})
    );
    // A call without a result keeps its session out of the byte figures.
    let codex = &week["codex"];
    assert_eq!(codex["incomplete"], json!({"north":1}));
    assert_eq!(codex["bytes"], json!({}));
    assert_eq!(
        codex["reads"]["all"],
        json!({"reads":0,"large":0,"share":null,"no_result":1})
    );
    assert_eq!(codex["exposure"]["plots"]["north"]["listed"]["pairs"], 1);
}

#[test]
fn old_logs_do_not_use_up_the_file_limit_and_left_out_logs_are_counted() {
    let home = tempfile::tempdir().unwrap();
    let logs = home.path().join(".claude/projects/demo");
    let row = [answer("a1", "/work/tools", json!([]))];
    let log = |name: String, day: u64| {
        let path = logs.join(name);
        write(&path, &row);
        // Days since 1970. The census covers day 20454 only.
        let time = UNIX_EPOCH + Duration::from_secs(day * 86_400);
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    };
    for n in 0..MAX_FILES + 1 {
        log(format!("old-{n}.jsonl"), 20_453);
    }
    log("new.jsonl".into(), 20_455);
    let result = census(home.path());
    assert_eq!(result["coverage"]["source_roots"]["claude"], "present");
    assert_eq!(result["coverage"]["left_out_files"], 0);
    assert_eq!(result["cells"][0]["sessions"], 1);

    for n in 0..MAX_FILES + 1 {
        log(format!("old-{n}.jsonl"), 20_454);
    }
    let result = census(home.path());
    assert_eq!(result["coverage"]["left_out_files"], 2);
    assert_eq!(result["files"], MAX_FILES);

    // Helper logs make room for the main log that was written last.
    for n in 0..MAX_FILES + 1 {
        let old = logs.join(format!("old-{n}.jsonl"));
        let helper = logs.join(format!("new/subagents/agent-{n}.jsonl"));
        fs::create_dir_all(helper.parent().unwrap()).unwrap();
        fs::rename(old, helper).unwrap();
    }
    let result = census(home.path());
    assert_eq!(result["coverage"]["left_out_files"], 2);
    assert!(
        result["cells"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cell| cell["role"] == "direct")
    );
}

#[test]
fn helpers_of_a_workflow_count_like_direct_ones() {
    let home = tempfile::tempdir().unwrap();
    let session = home.path().join(".claude/projects/demo/main");
    let read = |id: &str, field: &str| {
        let path = format!("{VAULT}/fields/{field}/note.md");
        let mut ask = answer(
            id,
            "/work/north",
            call(id, "Read", json!({"file_path":path})),
        );
        ask["isSidechain"] = true.into();
        [ask, output(id, "text")]
    };
    write(
        &session.with_extension("jsonl"),
        &[answer("m1", "/work/north", json!([]))],
    );
    write(
        &session.join("subagents/agent-1.jsonl"),
        &read("s1", "south"),
    );
    let run = session.join("subagents/workflows/wf_1");
    write(&run.join("agent-2.jsonl"), &read("s2", "far-east"));
    // Neither is a session log.
    write(&run.join("journal.jsonl"), &read("s3", "south"));
    write(
        &session.join("tool-results/agent-3.jsonl"),
        &read("s4", "south"),
    );
    let result = census(home.path());
    assert_eq!(result["files"], 3);
    let cells: Vec<_> = result["cells"].as_array().unwrap().iter().collect();
    let counts = |cell: &&Value| (cell["role"].clone(), cell["requests"].clone());
    assert_eq!(
        cells.iter().map(counts).collect::<Vec<_>>(),
        [(json!("direct"), json!(1)), (json!("subagent"), json!(2))]
    );
    // Both helpers count under the session that started them.
    let exposure = &result["vault"]["weeks"]["W1"]["claude"]["exposure"]["plots"];
    assert_eq!(exposure["north"]["named"], json!({"sessions":1,"pairs":2}));
}

#[test]
fn a_census_reads_a_log_folder_with_more_entries_than_a_lookup_does() {
    let home = tempfile::tempdir().unwrap();
    let logs = home.path().join(".claude/projects/demo");
    write(
        &logs.join("main.jsonl"),
        &[answer("a1", "/work/tools", json!([]))],
    );
    for n in 0..=MAX_FILES * 4 {
        fs::write(logs.join(format!("{n}.txt")), "").unwrap();
    }
    let result = census(home.path());
    assert_eq!(result["coverage"]["source_roots"]["claude"], "present");
    assert_eq!(result["cells"][0]["requests"], 1);
}

#[test]
fn a_chat_with_too_many_attachments_still_counts() {
    let many = |names: usize, rows: usize| {
        let names: Vec<_> = (0..names).map(|n| format!("mcp__demo__{n}")).collect();
        let row = json!({"type":"attachment","attachment":{"type":"tools","names":names}});
        vec![row; rows]
    };
    for attachments in [many(1, 4097), many(4097, 1)] {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(".claude/projects/demo/long.jsonl");
        let mut rows = vec![user("Goal: private words")];
        rows.extend(attachments);
        rows.push(answer("a1", "/work/tools", json!([])));
        write(&path, &rows);
        let result = census(home.path());
        assert_eq!(result["coverage"]["unreadable_files"], 0);
        assert_eq!(result["cells"][0]["requests"], 1);
        assert_eq!(result["messages"]["W1"]["messages"]["kickoff"], 1);
        // The startup view lists attachments, so it never shows a cut list as the whole one.
        let path = path.canonicalize().unwrap();
        assert!(crate::usage::startup(path.to_str().unwrap()).is_err());
    }
}

/// Claude writes its own errors as an answer of the model `<synthetic>`.
fn failure(error: &str, cwd: &str) -> Value {
    let mut row = answer("e1", cwd, json!([{"type":"text","text":"private words"}]));
    row["error"] = error.into();
    row["message"]["model"] = "<synthetic>".into();
    row
}

fn refused(text: &str) -> Value {
    let mut row = output("t1", text);
    row["message"]["content"][0]["is_error"] = true.into();
    row
}

#[test]
fn a_run_with_only_a_usage_limit_is_listed_once() {
    let home = tempfile::tempdir().unwrap();
    let logs = home.path().join(".claude/projects/demo");
    let limit = |cwd: &str| failure("rate_limit", cwd);
    let work = |cwd: &str| answer("a1", cwd, json!([]));
    let [only, later, first] = ["only", "later", "first"].map(|n| format!("/work/tools-{n}"));
    let runs = [
        ("only", vec![user("go"), limit(&only), limit(&only)]),
        ("error", vec![failure("server_error", "/work/tools-error")]),
        ("later", vec![work(&later), limit(&later)]),
        ("first", vec![limit(&first), work(&first)]),
        // The helper belongs to a run that worked.
        ("later/subagents/agent-1", vec![limit(&later)]),
        // A client plot, a client in an own name and a folder of no plot are only a count.
        ("client", vec![limit("/work/north-secret")]),
        ("named", vec![limit("/work/tools-far-east-secret")]),
        ("dotted", vec![limit("/work/tools-Acme__test-secret")]),
        ("none", vec![limit("/work/secret")]),
    ];
    for (name, rows) in runs {
        write(&logs.join(format!("{name}.jsonl")), &rows);
    }
    let result = census(home.path());
    assert_eq!(
        result["limit_only_runs"],
        json!({"W1":{"runs":[{"host":"local","task":"tools-only"}],"unnamed":4}})
    );
    let cells = result["cells"].as_array().unwrap();
    let sum = |key: &str| cells.iter().map(|c| c[key].as_u64().unwrap()).sum::<u64>();
    // The two runs that worked are the only sessions.
    let sums = ["limit_hits", "requests", "sessions"].map(sum);
    assert_eq!(sums, [9, 2, 2]);
    let text = result.to_string();
    assert!(!text.contains("private words") && !text.contains("secret"));

    // Without the client list no name is safe.
    assert!(!super::named("tools", "tools-only", None));
}

#[test]
fn refused_actions_count_by_cause_and_keep_their_text() {
    let causes = r#"auto:Merge Without Review|by the auto mode classifier. Reason: [Merge Without Review] secret
auto:other|by the auto mode classifier. Reason: [Secret reason] secret
auto:unexplained|by the auto mode classifier. Reason: The server-side check secret
auto:no-verdict-leading-cd|no verdict for Bash: auto mode reviewed this call without its leading cd
auto:no-verdict-error|The classifier gave no verdict (error) secret
builtin-safety|Blocked by the built-in Claude Code safety check secret
settings-deny|Permission to use Bash with command rm secret has been denied.
user-rejected|The user doesn't want to proceed with this tool use. secret
harness-sleep-block|Blocked: sleep 30 followed by secret
route:service-cert|{"error":"CERTIFICATE_ACCESS_FAILED"} secret"#;
    // The client repeats a refused command as a whole, however long it is.
    let command = "secret\n".repeat(100);
    let long = format!("Permission to use Bash with command {command} has been denied.");
    let home = tempfile::tempdir().unwrap();
    let mut rows = vec![answer("a1", "/work/tools-1", json!([]))];
    let mut expected = std::collections::BTreeMap::new();
    for (cause, text) in causes.lines().filter_map(|line| line.split_once('|')) {
        expected.insert(cause, 1);
        rows.push(refused(text));
    }
    expected.insert("settings-deny", 2);
    // An ordinary failure, a result that only quotes a refusal and another week do not count.
    let mut late = refused(&long);
    late["timestamp"] = "2026-01-02T00:00:00Z".into();
    rows.extend([
        refused(&long),
        refused("no such file"),
        output("t1", &long),
        late,
    ]);
    write(&home.path().join(".claude/projects/demo/main.jsonl"), &rows);
    let result = census(home.path());
    assert_eq!(result["stops"], json!({"W1":{"tools":expected}}));
    assert!(!result.to_string().to_lowercase().contains("secret"));
}

#[test]
fn known_failures_count_by_their_own_error_line() {
    let wrong = |program: &str| {
        format!("error: unrecognized subcommand 'secret'\n\nUsage: {program} slot [OPTIONS]")
    };
    let glob = "zsh:1: no matches found: secret*";
    let home = tempfile::tempdir().unwrap();
    let claude = [
        "Exit code 1\n(eval):3: no matches found: secret*\n(eval):4: no matches found: b*".into(),
        "(eval):1: defining function based on alias `secret'".into(),
        wrong("ikarus"),
        "error: unexpected argument '--secret' found\n\nUsage: slop meter".into(),
        "{\n  \"cleared\": false,\n  \"error\": \"unsupported --to target format, use secret\"\n}"
            .into(),
        r#"{"exit_code":1,"result":{"error":"unsupported --to target format"}}"#.into(),
        // Another program, a quoted error and a source line are no failures.
        format!("{}\n{}", wrong("cargo"), "Usage: ikarus slot"),
        format!("notes.md:4: {glob}"),
        "let invalid = \"unsupported --to target format\";".into(),
    ];
    let mut rows = vec![answer("a1", "/work/tools-1", json!([]))];
    for (n, text) in claude.iter().enumerate() {
        rows.push(output(&format!("t{n}"), text));
    }
    let mut late = output("late", glob);
    late["timestamp"] = "2026-01-02T00:00:00Z".into();
    rows.push(late);
    // Only a result row of the client counts, not a copy in another row.
    let mut copy = output("copy", glob);
    copy["type"] = "assistant".into();
    rows.push(copy);
    // Results without an ID are different calls at different times.
    for time in ["2026-01-01T04:00:00Z", "2026-01-01T05:00:00Z"] {
        let mut row = output("", glob);
        row["timestamp"] = time.into();
        rows.push(row);
    }
    let logs = home.path().join(".claude/projects/demo");
    write(&logs.join("main.jsonl"), &rows);
    // A resumed session repeats the old results in its new log.
    write(&logs.join("resumed.jsonl"), &rows);
    let result = |id: &str, output: Value| {
        response(json!({"type":"custom_tool_call_output","call_id":id,"output":output}))
    };
    let packed = json!({"exit_code":1,"output":format!("{glob}\nsecret")}).to_string();
    write(
        &home.path().join(".codex/sessions/rollout-a.jsonl"),
        &[
            json!({"type":"session_meta","timestamp":"2026-01-01T03:00:00Z","payload":{"cwd":"/work/tools-2"}}),
            result(
                "c1",
                json!([{"type":"input_text","text":"Script failed"},{"type":"input_text","text":glob}]),
            ),
            json!({"type":"event_msg","timestamp":"2026-01-01T03:00:00Z","payload":{"type":"function_call_output","call_id":"copy","output":glob}}),
            response(json!({"type":"message","call_id":"text","output":glob})),
            result("c2", json!(packed)),
            // Codex can leave spaces, and an error inside the output has its own quotes.
            result(
                "c4",
                json!(format!(r#"{{"output": {}}}"#, json!(claude[4]))),
            ),
            result("c5", json!(format!("const TEXT = \"first\\n{glob}\";"))),
            result(
                "c3",
                json!(json!({"output":format!("first\n{glob}")}).to_string()),
            ),
        ],
    );
    let result = census(home.path());
    assert_eq!(
        result["failures"],
        json!({"W1":{"claude":{"tools":{"ikarus-command":2,"mail-address":2,"shell-alias":1,"file-pattern":3}},
            "codex":{"tools":{"file-pattern":3,"mail-address":1}}}})
    );
    assert!(!result.to_string().contains("secret"));
}

#[test]
fn a_store_that_is_busy_for_one_try_is_counted() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join(".gemini/antigravity-cli");
    let id = "00000000-0000-4000-8000-000000000001";
    write(
        &root.join(format!(
            "brain/{id}/.system_generated/logs/transcript_full.jsonl"
        )),
        &[
            json!({"type":"PLANNER_RESPONSE","created_at":"2026-01-01T02:00:00Z",
            "step_index":0,"input_tokens":10,"cache_read_tokens":0,"output_tokens":2}),
        ],
    );
    let db = root.join("conversation_summaries.db");
    let writer = rusqlite::Connection::open(&db).unwrap();
    writer
        .execute_batch(&format!(
            "PRAGMA journal_mode=WAL;
            CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY,
            parent_conversation_id TEXT,workspace_uris TEXT,last_modified_time TEXT);
            INSERT INTO conversation_summaries VALUES ('{id}','main','[]','2026-01-01')"
        ))
        .unwrap();
    drop(writer);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&db, fs::Permissions::from_mode(0o644)).unwrap();
    // The writer ends its transaction exactly between the first and the second try.
    let journal = db.with_extension("db-journal");
    fs::write(&journal, []).unwrap();
    fs::set_permissions(&journal, fs::Permissions::from_mode(0o644)).unwrap();
    let end = journal.clone();
    crate::usage::BETWEEN_TRIES.set(Some(Box::new(move || fs::remove_file(&end).unwrap())));
    let result = census(home.path());
    assert_eq!(result["coverage"]["source_roots"]["agy"], "present");
    assert_eq!(result["cells"][0]["client"], "agy");
    assert_eq!(result["cells"][0]["requests"], 1);
    assert!(!journal.exists());
}
