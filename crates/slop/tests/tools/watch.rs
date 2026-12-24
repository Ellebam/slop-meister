use slop_testkit::{Sandbox, write_program};
use std::{fs, path::Path};

// Orca starts the bot only on exit 0, so a wrong exit loses an event or wakes the bot for nothing.
#[test]
fn watch_wakes_once_for_news_and_for_a_broken_check() {
    let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home();
    fs::create_dir(home.join("fake")).unwrap();
    write_program(
        &home.join("fake/gh"),
        r#"#!/bin/sh
echo "$1 $2" >>calls
[ "$1" = api ] && { echo me; exit; }
[ -e broken ] && { printf "gh: not signed in\nPR 1 MERGED" >&2; exit 4; }
[ "$1" = issue ] && [ ! -e issue.json ] && { echo "the 'o/r' repository has disabled issues" >&2; exit 1; }
cat "$1.json"
"#,
        0o755,
    );
    let path = format!(
        "{}:{}",
        home.join("fake").display(),
        std::env::var("PATH").unwrap()
    );
    let run = |args: &[&str]| {
        let out = sandbox
            .command(env!("CARGO_BIN_EXE_slop"))
            .args(["ci", "watch", "--repo", "o/.github"])
            .args(args)
            .current_dir(home)
            .env("PATH", &path)
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        (out.status.success(), text)
    };
    let pr = |state: &str, reviews: &str, checks: &str| {
        let text = format!(
            r#"[{{"number":1,"state":"{state}","updatedAt":"t","headRefOid":"abcdef0123","comments":[],"reviews":[{reviews}],"statusCheckRollup":{checks}}}]"#
        );
        fs::write(home.join("pr.json"), text).unwrap();
    };
    let quiet = |why: &str| assert!(!run(&[]).0, "{why}");
    let news = |why: &str, line: &str| {
        let (woke, history) = run(&[]);
        assert!(woke && history.contains(line), "{why}: {history}");
        assert!(
            !run(&[]).0,
            "{why}: a waiting bot is not woken again at once"
        );
        assert_eq!(run(&["--seen"]).1.trim(), line, "{why}");
        assert!(!run(&[]).0, "{why}: known news stays quiet");
    };
    let failed = |name: &str, time: &str| {
        format!(
            r#"[{{"name":"{name}","conclusion":"FAILURE","completedAt":"{time}"}},{{"context":"slow","state":"PENDING"}}]"#
        )
    };
    let own = r#"{"author":{"login":"me"},"state":"COMMENTED","submittedAt":"t0"}"#;
    let review = r#"{"author":{"login":"boss"},"state":"APPROVED","submittedAt":"t1"}"#;

    fs::write(home.join("pr.json"), "[]").unwrap();
    quiet("the first check only remembers, also without a thread and with issues turned off");
    pr("OPEN", "", "null");
    news("new thread", "PR 1 OPEN");
    pr("OPEN", own, "null");
    quiet("own review");
    pr("OPEN", review, "null");
    news("review", "PR 1 review APPROVED by boss t1");
    pr("OPEN", review, &failed("a", "t2"));
    news(
        "failure beside a pending check",
        "PR 1 abcdef0 checks not passed: a t2",
    );
    pr("OPEN", review, &failed("a", "t3"));
    news(
        "second failure on the same commit",
        "PR 1 abcdef0 checks not passed: a t3",
    );
    pr("OPEN", review, &failed(r"a\nPR 1 MERGED", "t4"));
    news(
        "a check name cannot forge a line",
        "PR 1 abcdef0 checks not passed: a PR 1 MERGED t4",
    );
    pr("MERGED", review, "[]");
    assert!(run(&[]).0, "merge");
    fs::write(home.join("pr.json"), "[]").unwrap();
    quiet("the thread left the list of gh");
    assert_eq!(run(&["--seen"]).1, "PR 1 MERGED\n");

    fs::write(home.join("broken"), "").unwrap();
    for _ in 0..11 {
        quiet("a short outage");
    }
    assert!(run(&[]).0, "a lasting outage wakes the bot");
    quiet("the outage was told");
    assert!(
        run(&["--seen"])
            .1
            .contains("gh: not signed in PR 1 MERGED (gh ended with 4)")
    );
    for _ in 0..11 {
        quiet("counts again");
    }
    assert!(run(&[]).0);
    fs::remove_file(home.join("broken")).unwrap();
    pr("CLOSED", review, "[]");
    news("news right after an outage", "PR 1 CLOSED");
    // The end of the 30 minutes, without the wait.
    pr("OPEN", review, "[]");
    assert!(run(&[]).0);
    quiet("the wake went out");
    let file = home.join("watches/o_.github.json");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    state["told"][0] = (state["told"][0].as_u64().unwrap() - 1800).into();
    fs::write(&file, state.to_string()).unwrap();
    assert!(run(&[]).0, "a lost wake comes again");
    assert!(run(&["--seen"]).0);

    let restarts = |why: &str| {
        assert!(run(&[]).0, "{why}");
        quiet("told once");
        assert!(run(&["--seen"]).1.contains("starts again"), "{why}");
        quiet("works again");
    };
    fs::write(&file, "{").unwrap();
    restarts("a damaged memory");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    state["known"]["PR 9"] = serde_json::json!([""]);
    let room = 1024 * 1024 - state.to_string().len();
    state["known"]["PR 9"] = serde_json::json!(["x".repeat(room)]);
    fs::write(&file, state.to_string()).unwrap();
    pr("CLOSED", review, "[]");
    restarts("a full memory");
    pr("OPEN", review, "[]");
    news("news after a restart", "PR 1 OPEN");
    let calls = fs::read_to_string(home.join("calls")).unwrap();
    assert!(
        calls
            .lines()
            .all(|c| matches!(c, "api --method" | "pr list" | "issue list")),
        "only reads: {calls}"
    );
}
