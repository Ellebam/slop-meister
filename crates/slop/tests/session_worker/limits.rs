use super::*;

const DAY: i64 = 86_400_000;

#[test]
fn the_meter_keeps_the_last_percent_of_each_limit_week() {
    let w = World::new();
    let limit = |percent: i64, minutes: i64, reset: Value| json!({"usedPercent":percent,"windowMinutes":minutes,"resetsAt":reset,"resetDescription":null});
    // The form of a real answer, with made-up accounts.
    let limits = |percent: i64, reset: i64, at: i64| {
        let reset = json!(reset);
        let mut gemini = limit(60, 10_080, reset.clone());
        gemini["group"] = json!("Gemini Models");
        let mut unused = limit(0, 10_080, Value::Null);
        unused["group"] = json!("Claude and GPT models");
        json!({"accounts":[{"email":"private-canary@example.invalid"}],"rateLimits":{
            "claude":{"status":"ok","planType":"max_20x","updatedAt":at,"error":null,
                "session":limit(9, 300, reset.clone()),"weekly":limit(percent, 10_080, reset.clone()),
                "usageMetadata":{"readingAccount":{"accountId":"private-canary"}}},
            "codex":{"status":"unavailable","planType":null,"updatedAt":at,"error":"private-canary",
                "session":null,"weekly":limit(0, 10_080, reset.clone())},
            "antigravity":{"status":"ok","updatedAt":at,"weekly":limit(60, 10_080, reset),
                "buckets":[gemini, unused],"usageMetadata":{"account":{"email":"private-canary"}}},
            "claudeTarget":{"runtime":"host"}}})
        .to_string()
    };
    let run = |answer: String| {
        let mut cmd = w.slop(&["meter", "run"]);
        cmd.env("TEST_WORKERS", r#"{"truncated":false,"worktrees":[]}"#)
            .env("TEST_LIMITS", answer);
        assert_eq!(result(&mut cmd, 0)["status"], "ok");
        let file = w.home.join(".local/state/slop/cost.jsonl");
        fs::read_to_string(file).unwrap_or_default()
    };
    let (reset, at) = (1_798_084_800_000, 1_797_975_035_916);
    run(limits(40, reset, at));
    // The same week, although its reset differs by some seconds.
    run(limits(55, reset + 3_000, at + 60_000));
    let last = run(limits(2, reset + 7 * DAY, at + 2 * DAY));
    // Neither an old reading nor a broken answer changes a line.
    assert_eq!(run(limits(40, reset, at)), last);
    assert_eq!(run("{".into()), last);
    assert!(!last.contains("canary"), "{last}");
    let rows: Vec<Value> = last
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let row = |tool: &str, limit: &str, plan: Value, percent: i64, reset: i64, at: i64| json!({"kind":"limit","tool":tool,"limit":limit,"plan":plan,"percent":percent,"reset":reset / 1000,"at":at / 1000});
    let plan = json!("max_20x");
    let (gemini, week) = ("Gemini Models", (reset + 7 * DAY, at + 2 * DAY));
    assert_eq!(
        rows,
        [
            row(
                "claude",
                "weekly",
                plan.clone(),
                55,
                reset + 3_000,
                at + 60_000
            ),
            row("agy", gemini, Value::Null, 60, reset + 3_000, at + 60_000),
            row("claude", "weekly", plan, 2, week.0, week.1),
            row("agy", gemini, Value::Null, 60, week.0, week.1),
        ]
    );
}
