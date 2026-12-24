use super::*;

/// Pull request 21 is merged, belongs to ABC-5, closes issue 17 and names issue 12.
const GH: &str = r##"#!/bin/sh
test "$1 $2 $3 $4 $5" = "api --hostname github.com -X GET" || exit 12
test ! -f "$PLOT_SESSION_STATE_DIR/offline" || exit 1
test "$6 $7 $8 $9" = "repos/example/demo-shelf/pulls -f head=example:$TEST_BRANCH -f" || exit 13
cat <<REPLY
[{"number":21,"merged_at":"2026-01-02T03:04:05Z","title":"ABC-5 Sort the shelf","body":"Closes #17.\\nAlso see #12.",
  "base":{"sha":"$TEST_BASE"},"head":{"sha":"$TEST_HEAD"}},
 {"number":99,"merged_at":null,"title":"Closed","body":"#98"}]
REPLY
"##;

/// A worker in its own terminal, after its pull request was merged.
fn finished(name: &'static str) -> World {
    let mut t = World::new(name);
    let gh = t.tools.join("gh");
    fs::remove_file(&gh).unwrap();
    executable(gh, GH);
    let origin = "https://github.com/example/demo-shelf.git";
    t.git(&t.repo, &["remote", "add", "origin", origin]);
    t.env.insert("TEST_BRANCH", name.into());
    // More files than one pattern per file could hold.
    let many = (0..150).map(|i| format!("parts/{i}.txt"));
    let files = ["old-shelf.sh", "kept.sh", "moved.sh", "build"].map(|f| format!("tools/{f}"));
    for file in many.chain(files).chain(["other/kept.sh".into()]) {
        fs::create_dir_all(t.repo.join(&file).parent().unwrap()).unwrap();
        put(t.repo.join(&file), &file);
    }
    t.git(&t.repo, &["add", "parts", "tools", "other"]);
    t.git(&t.repo, &["commit", "-m", "Add tools"]);
    let base = t.git(&t.repo, &["rev-parse", "HEAD"]);
    t.env.insert("TEST_BASE", base);
    let launched = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert_eq!(launched["ok"], true, "{launched}");
    t.git(&t.ws, &["mv", "tools/moved.sh", "other/start.sh"]);
    t.git(&t.ws, &["rm", "-r", "-q", "parts", "tools"]);
    t.git(&t.ws, &["commit", "-m", "Sort the shelf"]);
    let head = t.git(&t.ws, &["rev-parse", "HEAD"]);
    t.env.insert("TEST_HEAD", head);
    t.env.insert("ORCA_TERMINAL_HANDLE", "term_fixture".into());
    t
}

fn note(t: &World, name: &str, text: &str) {
    let file = t.root.join("vault").join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    put(file, text);
}

fn leave(t: &World, report: &str, more: &[&str]) -> Value {
    let args = [
        &["--json", "workspace", "remove", "--self"],
        more,
        &["--", path(&t.ws)],
    ]
    .concat();
    let out = run_with_input(t.cmd(&t.home, SLOP).args(args), report);
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"))
}

/// Waits for the detached cleanup, 60 seconds, only against a hang.
fn ends(reply: &Value, line: &str) {
    assert_eq!(reply["ok"], true, "{reply}");
    let log = reply["result"]["log"].as_str().unwrap();
    for _ in 0..1200 {
        if text(log).contains(line) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("{}", text(log));
}

#[test]
fn removal_names_forgotten_notes_once() {
    let t = finished("slopmeister-notes");
    let own = "fields/slopmeister";
    note(
        &t,
        &format!("{own}/plan.md"),
        "# Plan\nThe shelf waits for `#17`.\nStep #170 is free.\nABC-5 is open.\n",
    );
    note(
        &t,
        &format!("{own}/list.md"),
        "| 12 | sort the shelf | open |\n",
    );
    note(&t, &format!("{own}/named.md"), "Demo 21 is open.\n");
    let long = "word ".repeat(60);
    note(&t, &format!("{own}/long.md"), &format!("{long}demo 21\n"));
    note(
        &t,
        &format!("{own}/calm.md"),
        "Closed without a merge: #98. Other 17 things.\nWe build daily.\n\
            demo-shelf#440 and https://github.com/example/demo-shelf/pull/210 are other work.\n",
    );
    note(&t, &format!("{own}/research/study.md"), "Read #17.\n");
    note(
        &t,
        "knowledge/tools.md",
        "Start `old-shelf.sh` first.\nkept.sh stays.\nNot tools/kept.sh.\n#17 of another place.\n\
         Then moved.sh.\nDemo 21 is open.\n",
    );
    note(&t, "_system/_archived/past.md", "demo#17\n");
    note(
        &t,
        "_system/rules.md",
        "See https://github.com/example/demo-shelf/issues/17\u{1b}[31m now.\n",
    );
    note(&t, "fields/north/secret.md", "demo#17 and old-shelf.sh\n");
    symlink(
        t.root.join("vault/fields/north"),
        t.root.join("vault/knowledge/north"),
    )
    .unwrap();
    note(&t, &format!("{own}/shelf.md"), "Ask demoshelf#44 first.\n");
    let claim = json!({"issue":44,"workspace":t.ws,"phase":"closed"});
    put(t.config(&t.ws).join("issue.json"), claim.to_string());
    let report = "Done. fields/slopmeister/named.md is right.";
    let first = leave(&t, report, &[]);
    assert_eq!(first["ok"], false, "{first}");
    let error = first["error"].as_str().unwrap();
    let listed: Vec<_> = error.lines().filter(|l| l.contains(".md:")).collect();
    assert_eq!(
        listed,
        [
            "fields/slopmeister/list.md:1: | 12 | sort the shelf | open | (names 12)",
            &format!(
                "fields/slopmeister/long.md:1: {} (names demo 21)",
                &long[..210]
            ),
            "fields/slopmeister/plan.md:2: The shelf waits for `#17`. (names #17)",
            "fields/slopmeister/plan.md:4: ABC-5 is open. (names ABC-5)",
            "fields/slopmeister/shelf.md:1: Ask demoshelf#44 first. (names demoshelf#44)",
            "knowledge/tools.md:1: Start `old-shelf.sh` first. (names old-shelf.sh)",
            "knowledge/tools.md:3: Not tools/kept.sh. (names tools/kept.sh)",
            "knowledge/tools.md:5: Then moved.sh. (names moved.sh)",
            "knowledge/tools.md:6: Demo 21 is open. (names Demo 21)",
            "_system/rules.md:1: See https://github.com/example/demo-shelf/issues/17\\u{1b}[31m now. (names demo-shelf/issues/17)",
        ],
        "{error}"
    );
    assert!(
        error.contains("Let a fresh helper check each note")
            && error.contains("The next call goes through")
            && !error.contains("north"),
        "{error}"
    );
    assert!(t.ws.exists() && t.state.join("live").exists());
    ends(&leave(&t, report, &[]), "workspace removed");
    assert!(!t.ws.exists());
    let kept = t.root.join("vault/fields/slopmeister/plan.md");
    assert!(text(kept).contains("waits for `#17`"));
}

#[test]
fn removal_passes_when_the_report_names_the_notes() {
    let mut t = finished("slopmeister-named");
    // The pull request belongs to the pushed branch, which can have another name than the task.
    let file = t.config(&t.ws).join("state.json");
    let mut state = read(&file);
    state["ship_target"]["push"] = "topic/shelf".into();
    put(file, state.to_string());
    t.env.insert("TEST_BRANCH", "topic/shelf".into());
    note(
        &t,
        "fields/slopmeister/plan.md",
        "The shelf waits for #17.\n",
    );
    ends(
        &leave(&t, "Checked fields/slopmeister/plan.md, right.", &[]),
        "workspace removed",
    );
}

#[test]
fn stopping_a_worker_never_searches_the_notes() {
    let t = finished("slopmeister-stop");
    note(
        &t,
        "fields/slopmeister/plan.md",
        "The shelf waits for #17.\n",
    );
    ends(
        &leave(&t, "Not finished.", &["--stop-only"]),
        "workspace kept",
    );
}

#[test]
fn removal_says_once_that_github_did_not_answer() {
    let t = finished("slopmeister-offline");
    put(t.state.join("offline"), "");
    // Work after the first call is new work, so its notes are checked again.
    for _ in 0..2 {
        t.git(&t.ws, &["commit", "--allow-empty", "-m", "More work"]);
        let reply = leave(&t, "Done.", &[]);
        let error = reply["error"].as_str().unwrap_or_default();
        assert!(
            error.contains("cannot search the notes") && t.ws.exists(),
            "{reply}"
        );
    }
    ends(&leave(&t, "Done.", &[]), "workspace removed");
}
