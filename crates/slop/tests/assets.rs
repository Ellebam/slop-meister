use std::{collections::HashMap, fs, path::Path, process::Command};

// Ask the parser for help only. Never run examples supplied by a document.
fn check(example: &str, cache: &mut HashMap<String, String>) -> Result<(), String> {
    let Some((_, tail)) = example.split_once("slop ") else {
        return Ok(());
    };
    if matches!(tail, "--version" | "--help") {
        return Ok(());
    }
    let mut name = String::new();
    let mut group = true;
    for word in tail.split_whitespace() {
        let word = word.trim_matches(['[', ']', '.', ',', '(', ')']);
        if matches!(word, "--" | "|" | ">" | "&&") {
            break;
        }
        if group {
            name = format!("{name} {word}").trim().to_owned();
            let help = cache.entry(name.clone()).or_insert_with(|| {
                let out = Command::new(env!("CARGO_BIN_EXE_slop"))
                    .arg("help")
                    .args(name.split_whitespace())
                    .output()
                    .unwrap();
                if out.status.success() {
                    String::from_utf8(out.stdout).unwrap()
                } else {
                    String::new()
                }
            });
            if help.is_empty() {
                return Err(format!("unknown command slop {name}"));
            }
            group = help.contains("<COMMAND>");
        } else if word.starts_with("--") {
            let flag = word.split('=').next().unwrap();
            if !cache[&name].split_whitespace().any(|w| w == flag) {
                return Err(format!("unknown option {flag} for slop {name}"));
            }
        }
    }
    Ok(())
}

#[test]
fn command_examples_use_registered_paths_and_flags() {
    let mut cache = HashMap::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut todo = vec![root.join("skills"), root.join("home"), root.join("plots")];
    let mut errors = Vec::new();
    while let Some(path) = todo.pop() {
        if path.is_dir() {
            todo.extend(fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
        } else if path.extension().is_some_and(|s| s == "md") {
            let mut fence = false;
            for (i, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
                if line.trim_start().starts_with("```") {
                    fence = !fence;
                    continue;
                }
                for (n, example) in line.split('`').enumerate() {
                    if (fence || n % 2 == 1)
                        && let Err(reason) = check(example, &mut cache)
                    {
                        errors.push(format!("{}:{}: {reason}", path.display(), i + 1));
                    }
                }
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    assert!(cache.contains_key("board pickup"));
    assert!(check("slop board missing", &mut cache).is_err());
    assert!(check("slop board pickup --missing", &mut cache).is_err());
}

// Orca starts the bot only on exit 0, so a wrong exit loses an event or wakes the bot for nothing.
#[test]
fn github_watch_wakes_once_for_news_and_for_a_broken_check() {
    let root = slop_testkit::TestHome::new().unwrap();
    let home = root.path();
    fs::create_dir(home.join("bin")).unwrap();
    // The real gh applies the filter itself. This one lets jq do it.
    slop_testkit::write_program(
        &home.join("bin/gh"),
        r#"#!/bin/sh
[ "$1" = api ] && { echo me; exit; }
[ -e broken ] && { echo "gh: not signed in" >&2; exit 4; }
[ "$1" = issue ] && [ ! -e issue.json ] && { echo "the 'o/r' repository has disabled issues" >&2; exit 1; }
for last; do :; done
jq -r "$last" "$1.json"
"#,
        0o755,
    );
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/skills/plot-session/github-watch.sh");
    let path = format!(
        "{}:{}",
        home.join("bin").display(),
        std::env::var("PATH").unwrap()
    );
    let run = |args: &[&str]| {
        let out = Command::new("sh")
            .arg(&script)
            .arg("o/r")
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
        assert_eq!(run(&["seen"]).1.trim(), line, "{why}");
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
        r#"PR 1 abcdef0 checks not passed: ["a t2"]"#,
    );
    pr("OPEN", review, &failed("a", "t3"));
    news(
        "second failure on the same commit",
        r#"PR 1 abcdef0 checks not passed: ["a t3"]"#,
    );
    pr("OPEN", review, &failed(r"a\nPR 1 MERGED", "t4"));
    news(
        "a check name cannot forge a line",
        r#"PR 1 abcdef0 checks not passed: ["a\nPR 1 MERGED t4"]"#,
    );
    pr("MERGED", review, "[]");
    assert!(run(&[]).0, "merge");
    fs::write(home.join("pr.json"), "[]").unwrap();
    quiet("the thread left the list of gh");
    assert_eq!(run(&["seen"]).1, "PR 1 MERGED\n");

    fs::write(home.join("broken"), "").unwrap();
    for _ in 0..12 {
        quiet("a short outage");
    }
    assert!(run(&[]).0, "a lasting outage wakes the bot");
    quiet("the outage was told");
    assert!(run(&["seen"]).1.contains("gh: not signed in"));
    for _ in 0..12 {
        quiet("counts again");
    }
    assert!(run(&[]).0);
    fs::remove_file(home.join("broken")).unwrap();
    pr("CLOSED", review, "[]");
    news("news right after an outage", "PR 1 CLOSED");
}
