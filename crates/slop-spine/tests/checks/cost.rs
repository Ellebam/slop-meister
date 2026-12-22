use super::*;

const END: &[&str] = &["review", "run", "--mode", "end", "--prompt", "Final check"];

#[test]
fn each_review_and_gate_run_leaves_one_cost_line_that_outlives_the_workspace() {
    let w = World::new(
        r#"mutation={command=['sh','-c','test ! -e "$HOME/slow" || sleep 60'],timeout_s=5}
[profile.default]
stability='high'
"#,
    );
    let file = w.home.join(".local/state/slop/cost.jsonl");
    let tool = |name: &str, text: String| script(&w.home.join("bin").join(name), &text);
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    fs::write(w.home.join("slow"), "").unwrap();
    w.fails(&["spine", "gate"], "failed gate");
    fs::remove_file(w.home.join("slow")).unwrap();
    // Claude names the tokens of each model it used.
    let usage = |n: u64| json!({"inputTokens":n,"outputTokens":2*n,"cacheReadInputTokens":3*n,"cacheCreationInputTokens":4*n});
    let settings = json!({"type":"control_response","response":{"request_id":"settings",
        "subtype":"success","response":{"applied":{"model":"claude-opus-5-6","effort":"high"}}}});
    let result = json!({"type":"result","subtype":"success","is_error":false,
        "modelUsage":{"claude-opus-5-6":usage(100),"helper":usage(1)},
        "structured_output":{"passed":true,"reason":"private finding"}});
    let reply = format!("cat >/dev/null\nprintf '%s\\n' '{settings}' '{result}'");
    tool("claude", reply);
    w.slop(END);
    // This program names no tokens. The real one names a total, also when it fails.
    w.slop(DIFF);
    let used = r"printf 'ERROR: stream disconnected\ntokens used\n88,103\n' >&2; exit 1";
    tool("codex", format!("cat >/dev/null\n{CODEX}\n{used}"));
    w.fails(DIFF, "cause=command_failed");
    // A reviewer that never started leaves no line.
    fs::remove_file(w.home.join("bin/codex")).unwrap();
    w.fails(DIFF, "");
    // Without a safe file the review keeps its result and says that the record is missing.
    let mode = |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o644);
    let out = w.cmd(binary()).arg("--json").args(END).output().unwrap();
    let told = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(told.matches("no cost record").count(), 1, "{told}");
    assert!(ok(out).contains(r#""reviewer_passed":true"#));

    fs::remove_dir_all(&w.repo).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    for private in [w.home.to_str().unwrap(), "Check change", "private finding"] {
        assert!(!text.contains(private), "{text}");
    }
    let mut rows: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for row in &mut rows {
        let row = row.as_object_mut().unwrap();
        let [start, end] = ["start", "end"].map(|k| row.remove(k).unwrap().as_i64().unwrap());
        assert!(start > 1_700_000_000 && start <= end);
    }
    let gate = |code: i32| json!({"kind":"gate","task":"demo","repository":"remote","depth":"mutation","exit_code":code});
    let review = |mode,
                  tool,
                  model,
                  verdict: Option<&str>,
                  failure: Option<&str>,
                  n: [Option<u64>; 5]| {
        json!({"kind":"review","task":"demo","repository":"remote","mode":mode,"tool":tool,"model":model,
            "verdict":verdict,"failure":failure,
            "tokens":{"input":n[0],"cache_write":n[1],"cache_read":n[2],"output":n[3],"total":n[4]}})
    };
    let (sol, opus, passed) = ("gpt-6.2-sol", "claude-opus-5-6", Some("passed"));
    let parts = [Some(101), Some(404), Some(303), Some(202), None];
    let total = [None, None, None, None, Some(88_103)];
    let end = review("end", "claude", opus, passed, None, parts);
    let unnamed = review("diff", "codex", sol, passed, None, [None; 5]);
    let failed = review("diff", "codex", sol, None, Some("command_failed"), total);
    assert_eq!(rows, [gate(0), gate(124), end, unnamed, failed]);
}
