use super::*;
use slop_testkit::api::write_program;
use std::path::PathBuf;

const CASE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/improve/change-note"
);
const OLD: &str = "Write it in the form of the newest note.";
const WORD: &str = "marzipan-4471";
/// Solves the task when the start text names the right page, or always, as the file `mode` says.
/// It writes down everything it was given.
const CLIENT: &str = r#"#!/bin/sh
{ pwd; env; printf '%s\n' "$@"; cat; cat AGENTS.md; } >> "$HOME/given"
echo run >> "$HOME/runs"
read -r mode < "$HOME/mode"
while [ "$1" != --model ]; do shift; done
new= error=false
grep -q release-script.md AGENTS.md && new=1
if [ "$mode" = always ] || { [ -n "$new" ] && [ "$mode" != never ]; }; then
  printf 'kind: fix\narea: basket\ntext: None counts as 0.\n' > changes/42.txt
  echo None >> src/basket.py
fi
if [ "$mode" = errors ] && [ -n "$new" ]; then error=true; fi
printf '{"is_error":%s,"modelUsage":{"%s":{"inputTokens":1,"outputTokens":99,"cacheReadInputTokens":900,"cacheCreationInputTokens":0}}}' "$error" "$2"
"#;

struct World {
    sandbox: Sandbox,
    home: PathBuf,
    target: PathBuf,
    _server: Server,
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in from.read_dir().unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

impl World {
    fn new() -> Self {
        let sandbox = Sandbox::new(Path::new(SLOP)).unwrap();
        let home = sandbox.home().canonicalize().unwrap();
        setup(&home, home.metadata().unwrap().uid());
        let server = remote(&sandbox, &home);
        devices(&home);
        write_program(&home.join("bin/claude"), CLIENT, 0o700);
        for tool in ["cat", "env", "grep"] {
            let real = ["/usr/bin", "/bin"].map(|dir| Path::new(dir).join(tool));
            let real = real.iter().find(|p| p.exists()).unwrap();
            std::os::unix::fs::symlink(real, home.join("bin").join(tool)).unwrap();
        }
        copy(Path::new(CASE), &home.join("case"));
        let target = home.join("AGENTS.md");
        copy(&home.join("case/project"), &home.join("real"));
        std::fs::copy(home.join("real/AGENTS.md"), &target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();
        let world = Self {
            sandbox,
            home,
            target,
            _server: server,
        };
        world.mode("gain");
        world.edit("case.json", |_| ());
        world
    }
    fn mode(&self, mode: &str) {
        std::fs::write(self.home.join("mode"), format!("{mode}\n")).unwrap();
    }
    fn edit(&self, from: &str, change: impl FnOnce(&mut Value)) {
        let bytes = std::fs::read(Path::new(CASE).join(from)).unwrap();
        let mut case: Value = serde_json::from_slice(&bytes).unwrap();
        case["target"] = json!(self.target);
        change(&mut case);
        std::fs::write(self.home.join("case/case.json"), case.to_string()).unwrap();
    }
    /// Two comments that no trial has used yet.
    fn evidence(&self, id: u32) {
        for name in ["38.md", "40.md"] {
            let text = std::fs::read_to_string(Path::new(CASE).join("sources").join(name)).unwrap();
            let text = text.replace("- Went wrong: ", &format!("- Went wrong in task {id}: "));
            std::fs::write(self.home.join("case/sources").join(name), text).unwrap();
        }
    }
    fn call(&self, args: &[&str]) -> Result<Value, String> {
        let mut cmd = self.sandbox.command(SLOP);
        cmd.arg("improve").args(args).env("PRIVATE_NOTE", WORD);
        if args[0] == "run" {
            cmd.args(["--run", "run_abcdef", "--config"])
                .arg(self.home.join("config/board.json"));
        }
        let out = cmd.output().unwrap();
        if out.status.success() {
            Ok(serde_json::from_slice(&out.stdout).unwrap())
        } else {
            Err(String::from_utf8(out.stderr).unwrap())
        }
    }
    fn case(&self) -> Result<Value, String> {
        self.call(&["run", self.home.join("case").to_str().unwrap()])
    }
    fn runs(&self) -> usize {
        std::fs::read_to_string(self.home.join("runs")).map_or(0, |s| s.lines().count())
    }
    fn text(&self) -> String {
        std::fs::read_to_string(&self.target).unwrap()
    }
    fn board(&self) -> Board<'_> {
        Board {
            home: &self.home,
            port: None,
        }
    }
    fn questions(&self) -> usize {
        let list = self.board().call("list", json!({"environment":""}));
        list["questions"].as_array().unwrap().len()
    }
    fn press(&self, number: &Value, form: &str, device: &str) {
        let path = format!("/api/answer/{number}");
        let form = format!("{form}&token={}", self.board().token());
        let (code, body) = self.board().remote(&path, &form, HOST, VIEWER, device);
        assert!(code == 200 && body.contains("stored"), "{code} {body}");
    }
}

#[test]
fn a_yes_changes_exactly_the_shown_text_and_a_lost_gain_is_offered_back() {
    let w = World::new();
    let before = w.text();
    let after = before.replace(OLD, "Form: `docs/process/release-script.md`.");
    let round = w.case().unwrap();
    assert_eq!(round["result"], "clear gain", "{round}");
    assert_eq!(
        (&round["old"]["solved"], &round["new"]["solved"]),
        (&json!(0), &json!(8))
    );
    assert_eq!(w.runs(), 16);
    let page = w.board().page();
    let shown = page["questions"][0]["context"].as_str().unwrap();
    for part in [
        "0 of 8 tasks solved",
        "8 of 8 tasks solved",
        OLD,
        "Form: `docs/process/release-script.md`.",
        w.target.to_str().unwrap(),
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    // Silence changes nothing and starts nothing.
    assert_eq!(w.case().unwrap()["next"], "wait");
    assert_eq!((w.runs(), w.questions(), w.text()), (16, 1, before.clone()));

    w.press(&round["question"], "choice=1", MAC);
    let settled = w.call(&["settle"]).unwrap();
    assert_eq!(
        (&settled["outcome"], &settled["next"]),
        (&json!("applied"), &json!("later"))
    );
    assert_eq!((w.text(), w.questions()), (after.clone(), 0));
    assert_eq!(w.target.metadata().unwrap().mode() & 0o777, 0o640);

    assert!(w.case().unwrap_err().contains("second comparison"));
    w.mode("always");
    let check = w.call(&["run"]).unwrap();
    assert_eq!(
        (&check["result"], &check["next"]),
        (&json!("dropped"), &json!("wait"))
    );
    assert_eq!((w.runs(), w.text()), (26, after));
    w.press(&check["question"], "choice=1", MAC);
    assert_eq!(w.call(&["settle"]).unwrap()["outcome"], "applied");
    assert_eq!(w.text(), before);

    // The same evidence stays used, also in other words and cut in another way.
    w.edit("case.json", |case| {
        case["problem"] = json!("Something else goes wrong.");
        case["quotes"][0]["text"] = json!("I copied the form of the newest one");
    });
    assert!(w.case().unwrap_err().contains("already had its trial"));
    assert_eq!(w.runs(), 26);
    w.evidence(2);
    w.mode("gain");
    w.edit("case.json", |_| ());
    assert_eq!(w.case().unwrap()["next"], "wait");
    let past = w.call(&["status"]).unwrap()["past"].clone();
    assert_eq!(past.as_array().unwrap().len(), 2, "{past}");
}

#[test]
fn a_gain_that_holds_ends_the_check_without_a_question() {
    let w = World::new();
    // The longest question that passes before the trial still fits with its numbers.
    let long = |n| w.edit("case.json", |c| c["problem"] = json!("x".repeat(n)));
    long(3000);
    let error = w.case().unwrap_err();
    let words: Vec<_> = error.split(' ').collect();
    let at = words.iter().position(|w| *w == "characters,").unwrap();
    let number = |i: usize| words[i].parse::<usize>().unwrap();
    long(3000 + number(at + 3) - number(at - 1));
    let round = w.case().unwrap();
    w.press(&round["question"], "choice=1", MAC);
    // The change goes in, and its second comparison waits for the next round.
    assert_eq!(w.call(&["run"]).unwrap()["next"], "later");
    assert_eq!(w.runs(), 16);
    let check = w.call(&["run"]).unwrap();
    assert_eq!(
        (&check["result"], &check["next"]),
        (&json!("clear gain"), &json!("case"))
    );
    assert_eq!((w.runs(), w.questions()), (32, 0));
    assert!(w.text().contains("release-script.md"));
}

#[test]
fn every_other_answer_leaves_the_file_as_it_is() {
    let w = World::new();
    let before = w.text();
    for (id, form, device, outcome) in [
        (1, "choice=2", MAC, "no"),
        (2, "choice=1&note=later", MAC, "yes, for you to put in"),
        (3, "choice=1", LOGIN, "yes, for you to put in"),
        (4, "", MAC, "removed without an answer"),
    ] {
        w.evidence(id);
        let round = w.case().unwrap();
        let number = &round["question"];
        if form.is_empty() {
            let path = format!("/api/remove/{number}");
            let form = format!("token={}", w.board().token());
            let (code, body) = w.board().remote(&path, &form, HOST, VIEWER, device);
            assert_eq!(code, 200, "{body}");
        } else {
            w.press(number, form, device);
        }
        let settled = w.call(&["settle"]).unwrap();
        assert_eq!(settled["outcome"], outcome, "{settled}");
        assert_eq!(w.text(), before, "{outcome}");
        assert_eq!(w.questions(), 0, "{outcome}");
        if settled["next"] == "later" {
            assert_eq!(settled["put_in"]["old"], OLD);
            let runs = w.runs();
            assert_eq!(w.call(&["run"]).unwrap()["next"], "case");
            assert_eq!(w.runs(), runs, "nothing to compare");
        }
    }
    w.evidence(5);
    let round = w.case().unwrap();
    let edited = format!("{before}\nA later line.\n");
    std::fs::write(&w.target, &edited).unwrap();
    w.press(&round["question"], "choice=1", MAC);
    let settled = w.call(&["settle"]).unwrap();
    assert!(
        settled["outcome"]
            .as_str()
            .unwrap()
            .contains("changed since")
    );
    assert_eq!(w.text(), edited);
    // A file that went away ends the round and holds up nothing.
    let away = w.home.join("away.md");
    std::fs::write(&w.target, &before).unwrap();
    for (id, answered) in [(6, false), (7, true)] {
        w.evidence(id);
        w.press(&w.case().unwrap()["question"], "choice=1", MAC);
        if answered {
            assert_eq!(w.call(&["settle"]).unwrap()["outcome"], "applied");
        }
        std::fs::rename(&w.target, &away).unwrap();
        let runs = w.runs();
        let state = w.call(&[if answered { "run" } else { "settle" }]).unwrap();
        assert_eq!((&state["next"], w.runs()), (&json!("case"), runs));
        assert_eq!(w.call(&["settle"]).unwrap(), json!({"next": "case"}));
        assert_eq!((w.target.exists(), w.questions()), (false, 0));
        std::fs::rename(&away, &w.target).unwrap();
    }
    // A yes to another text is no yes to this one, whatever its number is.
    std::fs::write(&w.target, &before).unwrap();
    w.evidence(8);
    w.press(&w.case().unwrap()["question"], "choice=1", MAC);
    let record = w.home.join(".local/state/slop/improve/record.json");
    let saved = std::fs::read_to_string(&record).unwrap();
    let other = saved.replace("**Problem:** ", "**Problem:** Other. ");
    assert_ne!(saved, other);
    std::fs::write(&record, other).unwrap();
    let settled = w.call(&["settle"]).unwrap();
    assert_eq!(settled["outcome"], "removed without an answer");
    assert_eq!(w.text(), before);
}

#[test]
fn a_change_without_a_clear_gain_asks_nobody() {
    let w = World::new();
    let before = w.text();
    let limits = |text: &str| {
        let dir = w.home.join(".config/ikarus");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("improve.json"), text).unwrap();
        std::fs::set_permissions(
            dir.join("improve.json"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
    };
    for (id, mode, case, why) in [
        (1, "gain", "useless.json", "no clear gain"),
        (2, "never", "case.json", "no clear gain"),
        (
            3,
            "errors",
            "case.json",
            "more runs failed with the new text",
        ),
    ] {
        w.evidence(id);
        w.edit(case, |_| ());
        w.mode(mode);
        let round = w.case().unwrap();
        assert_eq!(
            (&round["result"], &round["reason"]),
            (&json!("dropped"), &json!(why))
        );
        assert!(w.case().unwrap_err().contains("already had its trial"));
    }
    // A case that never shows its problem stops early and leaves its evidence for a better one.
    w.evidence(4);
    w.mode("always");
    let runs = w.runs();
    for _ in 0..2 {
        let round = w.case().unwrap();
        assert!(
            round["reason"].as_str().unwrap().contains("too often"),
            "{round}"
        );
    }
    assert_eq!(w.runs() - runs, 20);
    w.mode("gain");
    limits(r#"{"max_tokens":5000}"#);
    let runs = w.runs();
    let round = w.case().unwrap();
    assert!(round["reason"].as_str().unwrap().contains("limit"));
    assert_eq!(w.runs() - runs, 4, "two pairs of 2,000 tokens fit");
    limits(r#"{"enabled":false}"#);
    for args in [&["run"][..], &["settle"]] {
        assert!(w.call(args).unwrap_err().contains("switched off"));
    }
    assert_eq!(w.call(&["status"]).unwrap()["enabled"], false);
    assert_eq!((w.questions(), w.text()), (0, before));
    // A settings file that others can write is no reason to start.
    let file = w.home.join(".config/ikarus/improve.json");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
    assert!(w.call(&["settle"]).unwrap_err().contains("improve.json"));
    // An unfinished trial has not used its evidence up.
    limits("{}");
    assert_eq!(w.case().unwrap()["next"], "wait");
}

#[test]
fn a_bad_case_costs_no_run() {
    let w = World::new();
    let refuse = |why: &str, change: &dyn Fn(&mut Value)| {
        w.edit("case.json", change);
        let error = w.case().unwrap_err();
        assert!(error.contains(why), "{why}: {error}");
    };
    refuse("does not stand in", &|c| {
        c["quotes"][0]["text"] = json!("a sentence that nobody ever wrote")
    });
    refuse("two different sources", &|c| {
        c["quotes"][1] = c["quotes"][0].clone()
    });
    refuse("every agent loads", &|c| {
        c["new"] = json!(format!("{OLD} Its form is in another file."))
    });
    refuse("not once", &|c| c["old"] = json!("made-down"));
    refuse("inside the made-up project", &|c| {
        c["file"] = json!("../AGENTS.md")
    });
    refuse("visible character", &|c| {
        c["old"] = json!(format!("{OLD}\n"))
    });
    refuse("board refuses", &|c| c["problem"] = json!("Notes \0 fail."));
    refuse("characters", &|c| c["task"] = json!("Do it. ".repeat(700)));
    let link = w.home.join("LINK.md");
    std::os::unix::fs::symlink(&w.target, &link).unwrap();
    refuse("own .md file", &|c| c["target"] = json!(link));
    refuse("own .md file", &|c| {
        c["target"] = json!(w.home.join("run/../AGENTS.md"))
    });
    refuse("own .md file", &|c| {
        c["target"] = json!(w.home.join("mode"))
    });
    let project = w.home.join("case/project");
    std::fs::rename(&project, w.home.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(w.home.join("elsewhere"), &project).unwrap();
    refuse("is a link", &|_| ());
    assert_eq!((w.runs(), w.questions()), (0, 0));
}

#[test]
fn a_trial_is_given_nothing_of_the_user() {
    let w = World::new();
    for name in [
        "CLAUDE.md",
        "AGENTS.md.private",
        "case/note.md",
        ".claude.json",
    ] {
        std::fs::write(w.home.join(name), WORD).unwrap();
    }
    w.case().unwrap();
    let given = std::fs::read_to_string(w.home.join("given")).unwrap();
    assert!(!given.contains(WORD), "{given}");
    for part in [
        "Issue 42",
        "Lantern shop",
        "--restricted",
        "--strict-mcp-config",
    ] {
        assert!(given.contains(part), "{part}");
    }
    for source in [
        "38.md",
        "release script refused",
        w.target.to_str().unwrap(),
    ] {
        assert!(!given.contains(source), "{source}");
    }
    let place = given.lines().find(|l| l.contains("trial-")).unwrap();
    assert!(!Path::new(place).exists(), "{place} stays behind");
}
