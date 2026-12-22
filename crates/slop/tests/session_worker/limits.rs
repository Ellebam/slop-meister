use super::*;

#[test]
fn the_meter_keeps_the_last_percent_of_each_limit_week() {
    let w = World::new();
    // The form of a real answer, with made-up accounts.
    let run = |percent: i64, reset: i64, at: i64| {
        let limit = |group: &str, percent: i64, minutes: i64, reset: Option<i64>| json!({"group":group,"usedPercent":percent,"windowMinutes":minutes,"resetsAt":reset});
        let week = |percent| limit("Gemini Models", percent, 10_080, Some(reset));
        let answer = json!({"accounts":[{"email":"private-canary"}],"rateLimits":{
            "claude":{"status":"ok","planType":"max_20x","updatedAt":at,"weekly":week(percent),
                "session":limit("", 9, 300, Some(reset)),
                "usageMetadata":{"readingAccount":{"accountId":"private-canary"}}},
            "codex":{"status":"unavailable","updatedAt":at,"error":"private-canary","weekly":week(0)},
            "antigravity":{"status":"ok","planType":{"email":"private-canary"},"updatedAt":at,"weekly":week(60),
                "buckets":[week(60), limit("Unused", 0, 10_080, None)],
                "usageMetadata":{"account":{"email":"private-canary"}}}}});
        let answer = if at == 0 {
            "{".into()
        } else {
            answer.to_string()
        };
        let mut cmd = w.slop(&["meter", "run"]);
        cmd.env("TEST_WORKERS", r#"{"truncated":false,"worktrees":[]}"#);
        assert_eq!(result(cmd.env("TEST_LIMITS", answer), 0)["status"], "ok");
        fs::read_to_string(w.home.join(".local/state/slop/cost.jsonl")).unwrap()
    };
    let (reset, at) = (1_798_084_800_000, 1_797_975_035_000);
    let (next, later) = (reset + 604_800_000, at + 172_800_000);
    run(40, reset, at);
    // The same week, although its reset differs by some seconds.
    run(55, reset + 3_000, at + 60_000);
    let last = run(2, next, later);
    // Neither an old reading nor a broken answer changes a line.
    assert_eq!(run(40, reset, at), last);
    assert_eq!(run(40, reset, 0), last);
    let rows: Vec<Value> = last
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let claude = |percent, reset: i64, at: i64| json!({"kind":"limit","tool":"claude","limit":"weekly","plan":"max_20x","percent":percent,"reset":reset / 1000,"at":at / 1000});
    let agy = |reset: i64, at: i64| json!({"kind":"limit","tool":"agy","limit":"Gemini Models","plan":null,"percent":60,"reset":reset / 1000,"at":at / 1000});
    let old = (reset + 3_000, at + 60_000);
    let first = [claude(55, old.0, old.1), agy(old.0, old.1)];
    let second = [claude(2, next, later), agy(next, later)];
    assert_eq!(rows, [first, second].concat());
}
