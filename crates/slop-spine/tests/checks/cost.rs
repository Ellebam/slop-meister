use super::*;

const END: &[&str] = &["review", "run", "--mode", "end", "--prompt", "Final check"];

fn lines(w: &World) -> Vec<Value> {
    let file = w.home.join(".local/state/slop/cost.jsonl");
    let text = fs::read_to_string(file).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn each_review_and_gate_run_leaves_one_cost_line_that_outlives_the_workspace() {
    let w = World::new(
        r#"mutation={command=['sh','-c','test ! -e "$HOME/slow" || sleep 60'],timeout_s=5}
[profile.default]
stability='high'
"#,
    );
    let task = json!({"repository": "remote", "task": "demo"});
    let check = |row: &Value, expected: Value| {
        for part in [&task, &expected] {
            for (key, value) in part.as_object().unwrap() {
                assert_eq!(&row[key], value, "{key} in {row}");
            }
        }
        let time = |key: &str| row[key].as_i64().unwrap();
        assert!(time("start") > 1_700_000_000 && time("start") <= time("end"));
    };
    let tokens = |new: Value, write: Value, read: Value, output: Value, total: Value| json!({"input":new,"cache_write":write,"cache_read":read,"output":output,"total":total});
    const NONE: Value = Value::Null;
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    fs::write(w.home.join("slow"), "").unwrap();
    w.fails(&["spine", "gate"], "failed gate");
    fs::remove_file(w.home.join("slow")).unwrap();
    let found = lines(&w);
    assert_eq!(found.len(), 2);
    for (row, code) in found.iter().zip([0, 124]) {
        check(
            row,
            json!({"kind":"gate","depth":"mutation","exit_code":code}),
        );
    }

    // Claude names the tokens of each model it used.
    let usage = |n: u64| json!({"inputTokens":n,"outputTokens":2*n,"thinkingTokens":n,"cacheReadInputTokens":3*n,"cacheCreationInputTokens":4*n});
    let settings = json!({"type":"control_response","response":{"request_id":"settings",
        "subtype":"success","response":{"applied":{"model":"claude-opus-5-6","effort":"high"}}}});
    let result = json!({"type":"result","subtype":"success","is_error":false,
        "modelUsage":{"claude-opus-5-6":usage(100),"helper":usage(1)},
        "structured_output":{"passed":true,"reason":"private finding"}});
    script(
        &w.home.join("bin/claude"),
        &format!("cat >/dev/null\nprintf '%s\\n' '{settings}' '{result}'"),
    );
    w.slop(END);
    // The program names no tokens.
    w.slop(DIFF);
    // Codex names one total, also when it fails.
    script(
        &w.home.join("bin/codex"),
        &format!(
            "cat >/dev/null\n{CODEX}\nprintf 'ERROR: stream disconnected\\ntokens used\\n88,103\\n' >&2\nexit 1"
        ),
    );
    w.fails(DIFF, "cause=command_failed");
    let found = lines(&w);
    assert_eq!(found.len(), 5);
    let review = |mode: &str, tool: &str, model: &str, verdict: Value, failure: Value| json!({"kind":"review","mode":mode,"tool":tool,"model":model,"verdict":verdict,"failure":failure});
    let sol = "gpt-6.2-sol";
    check(
        &found[2],
        review("end", "claude", "claude-opus-5-6", json!("passed"), NONE),
    );
    check(
        &found[3],
        review("diff", "codex", sol, json!("passed"), NONE),
    );
    check(
        &found[4],
        review("diff", "codex", sol, NONE, json!("command_failed")),
    );
    assert_eq!(
        found[2]["tokens"],
        tokens(json!(101), json!(404), json!(303), json!(202), NONE)
    );
    assert_eq!(found[3]["tokens"], tokens(NONE, NONE, NONE, NONE, NONE));
    assert_eq!(
        found[4]["tokens"],
        tokens(NONE, NONE, NONE, NONE, json!(88103))
    );

    // A reviewer that never started leaves no line.
    fs::remove_file(w.home.join("bin/codex")).unwrap();
    w.fails(DIFF, "");
    assert_eq!(lines(&w).len(), 5);

    // Without a safe file the review keeps its result and says that the record is missing.
    let file = w.home.join(".local/state/slop/cost.jsonl");
    let mode = |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    mode(0o644);
    let out = w.cmd(binary()).arg("--json").args(END).output().unwrap();
    let told = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(told.matches("no cost record").count(), 1, "{told}");
    let reply: Value = serde_json::from_str(&ok(out)).unwrap();
    assert_eq!(reply["result"]["reviewer_passed"], true);
    mode(0o600);

    fs::remove_dir_all(&w.repo).unwrap();
    assert_eq!(lines(&w), found);
    let text = fs::read_to_string(file).unwrap();
    for private in [w.home.to_str().unwrap(), "Check change", "private finding"] {
        assert!(!text.contains(private), "{text}");
    }
}
