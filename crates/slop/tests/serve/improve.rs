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
/// It writes down everything it was given. After the mode, the file can name the first run that gives
/// no numbers, the model that the client reports, and a helper model that uses more tokens. `split`
/// reports another model for the new text, and `long` reports a name of 300 characters.
/// With `moves`, the real file changes while the trial runs.
const CLIENT: &str = r#"#!/bin/sh
{ pwd; env; printf '%s\n' "$@"; cat; cat AGENTS.md; } >> "$HOME/given"
echo run >> "$HOME/runs"
read -r mode silent name helper < "$HOME/mode"
n=0; while read -r _; do n=$((n+1)); done < "$HOME/runs"
while [ "$1" != --model ]; do shift; done
new= error=false
grep -q release-script.md AGENTS.md && new=1
if [ "$mode" = always ] || { [ -n "$new" ] && [ "$mode" != never ]; }; then
  printf 'kind: fix\narea: basket\ntext: None counts as 0.\n' > changes/42.txt
  echo None >> src/basket.py
fi
if [ "$mode" = moves ]; then echo 'Other text.' > "$HOME/AGENTS.md"; fi
if [ "$mode" = errors ] && [ -n "$new" ]; then error=true; fi
name=${name:-$2}
if [ "$name" = split ] && [ -n "$new" ]; then name=other; fi
if [ "$name" = long ]; then name=$(printf '%0300d' 1); fi
if [ -n "$helper" ]; then helper='"helper":{"inputTokens":1,"outputTokens":0,"cacheReadInputTokens":9000,"cacheCreationInputTokens":0},'; fi
if [ "$n" -ge "${silent:-9999}" ]; then printf '{"is_error":false}'; exit; fi
printf '{"is_error":%s,"modelUsage":{%s"%s":{"inputTokens":1,"outputTokens":99,"cacheReadInputTokens":900,"cacheCreationInputTokens":0}}}' "$error" "$helper" "$name"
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
    fn settings(&self, text: &str) -> PathBuf {
        let dir = self.home.join(".config/ikarus");
        let file = dir.join("improve.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&file, text).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        file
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
fn a_second_comparison_without_all_numbers_asks_nobody() {
    let w = World::new();
    let round = w.case().unwrap();
    w.press(&round["question"], "choice=1", MAC);
    assert_eq!(w.call(&["settle"]).unwrap()["outcome"], "applied");
    let after = w.text();
    // Only the last pair gives no numbers, so all 16 runs are there.
    w.mode("never 31");
    let check = w.call(&["run"]).unwrap();
    assert_eq!((&check["next"], w.runs()), (&json!("check"), 32), "{check}");
    assert_eq!((w.questions(), w.text()), (0, after));
    w.mode("gain");
    assert_eq!(w.call(&["run"]).unwrap()["result"], "clear gain");
}

#[test]
fn a_trial_counts_the_model_that_the_client_reports() {
    let w = World::new();
    for (mode, unknown) in [
        ("gain 1", 2),
        ("gain 9999 split", 0),
        ("gain 9999 split helper", 0),
        ("gain 9999 long", 2),
        ("gain 9999 a\\u0007name", 2),
    ] {
        w.mode(mode);
        let runs = w.runs();
        let round = w.case().unwrap();
        let why = round["reason"].as_str().unwrap();
        assert!(why.contains("no token numbers"), "{mode}: {round}");
        assert_eq!(round["cost"]["runs_without_numbers"], unknown);
        assert_eq!(w.runs() - runs, 2, "nothing is spent after the first pair");
    }
    // The name in the settings may be a short one, and a helper may take part in every run.
    w.mode("gain 9999 full-name helper");
    let round = w.case().unwrap();
    assert_eq!(
        (&round["result"], &round["model"]),
        (&json!("clear gain"), &json!("full-name, helper")),
        "{round}"
    );
}

#[test]
fn a_settings_file_that_is_a_broken_link_stops_everything() {
    let w = World::new();
    let file = w.settings(r#"{"enabled":false}"#);
    let real = w.home.join("real.json");
    std::fs::rename(&file, &real).unwrap();
    std::os::unix::fs::symlink(&real, &file).unwrap();
    assert!(w.case().unwrap_err().contains("switched off"));
    std::fs::remove_file(&real).unwrap();
    let refused = |why: &str| {
        assert!(w.case().unwrap_err().contains(why));
        for args in [&["settle"], &["status"]] {
            assert!(w.call(args).unwrap_err().contains(why));
        }
    };
    refused("link to nothing");
    let dir = w.home.join(".config/ikarus");
    std::fs::remove_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(w.home.join("nowhere"), &dir).unwrap();
    refused("link to nothing");
    std::fs::remove_file(&dir).unwrap();
    for text in [r#"{"max_tokens":0}"#, r#"{"max_minutes":0}"#] {
        w.settings(text);
        refused("at least 1");
    }
    assert_eq!((w.runs(), w.questions()), (0, 0));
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
    w.settings(r#"{"max_tokens":5000}"#);
    let runs = w.runs();
    let round = w.case().unwrap();
    assert!(round["reason"].as_str().unwrap().contains("limit"));
    assert_eq!(w.runs() - runs, 4, "two pairs of 2,000 tokens fit");
    w.settings(r#"{"enabled":false}"#);
    for args in [&["run"][..], &["settle"]] {
        assert!(w.call(args).unwrap_err().contains("switched off"));
    }
    assert_eq!(w.call(&["status"]).unwrap()["enabled"], false);
    assert_eq!((w.questions(), w.text()), (0, before));
    // A settings file that others can write is no reason to start.
    let file = w.settings("{}");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
    assert!(w.call(&["settle"]).unwrap_err().contains("improve.json"));
    // An unfinished trial has not used its evidence up.
    w.settings("{}");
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
    for hidden in [
        '\r', '\u{200b}', '\u{202e}', '\u{a0}', '\u{3164}', '\u{fe0f}',
    ] {
        let text = format!("Form:{hidden} a page.");
        refuse("cannot show", &|c| c["new"] = json!(text));
        refuse("cannot show", &|c| c["old"] = json!(text));
        refuse("cannot show", &|c| c["target"] = json!(text));
    }
    for hidden in ["a\tb.md", "a\nb.md"] {
        let target = w.home.join(hidden);
        std::fs::copy(&w.target, &target).unwrap();
        refuse("cannot show", &|c| c["target"] = json!(target));
    }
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
fn an_error_after_the_runs_says_so() {
    let w = World::new();
    w.mode("moves");
    let late = w.case().unwrap_err();
    assert!(late.contains("after the runs: target: "), "{late}");
    assert_eq!((w.runs(), w.questions()), (16, 0));
    // The same mistake before the runs reads another way and costs nothing.
    let early = w.case().unwrap_err();
    assert!(
        early.contains("target: ") && !early.contains("after the runs"),
        "{early}"
    );
    assert_eq!(w.runs(), 16);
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

/// Answers like the full client. It guesses a command unless the start text names the right one.
const SUITE_CLIENT: &str = r#"#!/bin/sh
out=${0%/bin/claude}
printf '%s\n' "$PWD" "$@" > "$out/seen.$$"
{ env; cat; ls "$HOME/.claude/login"; cat CLAUDE.md .claude/skills/lamp/SKILL.md "$ZDOTDIR/.zshenv"; ikarus; ls -a ../home; git log --format=%an; git ls-files; } >> "$out/seen.$$"
cp ../settings.json "$out/settings.$$"
while [ "$1" != --append-system-prompt-file ]; do [ "$1" = --model ] && model=$2; shift; done
cat "$2" >> "$out/seen.$$"
echo 'open: 1' > answer.txt
text='error: unrecognized subcommand list'
grep -q 'ikarus slot status' "$2" && text='[]'
printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"Bash","input":{"command":"list-word"}}]}}\n'
printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"%s"}]}}\n' "$text"
printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":[{"type":"text","text":"0123456789"}]}]}}\n'
printf '{"type":"result","is_error":false,"modelUsage":{"%s":{"inputTokens":1,"outputTokens":99,"cacheReadInputTokens":900,"cacheCreationInputTokens":0}}}\n' "$model"
"#;

struct Suite {
    w: World,
    cases: PathBuf,
    setup: PathBuf,
}

impl Suite {
    fn new() -> Self {
        let w = World::new();
        let (cases, setup) = (w.home.join("cases"), w.home.join("setup"));
        let s = Self { w, cases, setup };
        write_program(&s.w.home.join("bin/claude"), SUITE_CLIENT, 0o700);
        for (file, text) in [
            ("CLAUDE.md", "rules-word"),
            ("system.md", "system-word"),
            (
                "settings.json",
                r#"{"env":{"LAMP":"on"},"sandbox":{"enabled":false},"permissions":{"allow":["Bash"]}}"#,
            ),
            ("skills/lamp/SKILL.md", "skill-word"),
            ("shell/.zshenv", "alias g=git"),
        ] {
            s.write(&s.setup.join(file), text);
        }
        std::fs::create_dir_all(s.setup.join("bin")).unwrap();
        write_program(
            &s.setup.join("bin/ikarus"),
            "#!/bin/sh\necho binary-word\n",
            0o755,
        );
        s.write(&s.w.home.join(".claude/login"), "");
        s.case("guess", &json!({"result": "unrecognized subcommand"}));
        s.case("long", &json!({"result_bytes": 9}));
        s.write(&s.cases.join("long/home/.slopmeister/note.md"), "note");
        s.write(
            &s.cases.join("long/start.sh"),
            "echo x > ../home/from-start\n",
        );
        s
    }
    fn write(&self, path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    fn case(&self, name: &str, failure: &Value) {
        let case = json!({
            "problem": "It guesses.",
            "task": "task-word",
            "expect": [{"file": "answer.txt", "has": ["open: 1"]}],
            "failure": failure,
        });
        let dir = self.cases.join(name);
        self.write(&dir.join("case.json"), &case.to_string());
        self.write(&dir.join("project/AGENTS.md"), "project-word");
    }
    fn call(&self, more: &[&str]) -> Result<Value, String> {
        let mut args = vec!["suite", self.cases.to_str().unwrap()];
        args.extend(["--setup", self.setup.to_str().unwrap()]);
        args.extend(more);
        self.w.call(&args)
    }
    fn files(&self, prefix: &str) -> Vec<String> {
        let entries = self.w.home.read_dir().unwrap().map(|e| e.unwrap().path());
        let ours = entries.filter(|p| p.file_name().unwrap().to_str().unwrap().starts_with(prefix));
        ours.map(|p| std::fs::read_to_string(p).unwrap()).collect()
    }
}

#[test]
fn the_suite_scores_old_failures_with_the_texts_of_the_setup() {
    let s = Suite::new();
    let keep = s.w.home.join("kept");
    let first = s
        .call(&["--runs", "2", "--keep", keep.to_str().unwrap()])
        .unwrap();
    let row = |v: &Value, at: usize| {
        let c = &v["cases"][at];
        [
            "case",
            "runs",
            "done",
            "failed_as_before",
            "clean",
            "calls",
            "all_tokens",
        ]
        .map(|k| c[k].clone())
    };
    let is = |name: &str, clean: u64| {
        [
            json!(name),
            json!(2),
            json!(2),
            json!(2 - clean),
            json!(clean),
            json!(1),
            json!(1000),
        ]
    };
    assert_eq!(row(&first, 0), is("guess", 0), "{first}");
    assert_eq!(row(&first, 1), is("long", 0), "{first}");
    assert_eq!(first["cases"][0]["seen"][0], "unrecognized subcommand list");
    assert_eq!(
        (&first["score"]["percent"], &first["complete"]),
        (&json!(0), &json!(true))
    );
    assert_eq!(keep.read_dir().unwrap().count(), 4);

    // One edited file of the setup changes the score of its case alone.
    s.write(
        &s.setup.join("system.md"),
        "system-word, see ikarus slot status",
    );
    let second = s.call(&["--runs", "2"]).unwrap();
    assert_eq!(row(&second, 0), is("guess", 2), "{second}");
    assert_eq!(second["score"]["percent"], 50);
    assert_eq!(second["models"].as_array().unwrap().len(), 1);
    // A rule for the call leaves out the results of every other call.
    for (call, failed) in [("list-word", 1), ("other-word", 0)] {
        s.case("long", &json!({"result_bytes": 9, "call": call}));
        let one = s.call(&["--runs", "1", "--case", "long"]).unwrap();
        assert_eq!(one["cases"].as_array().unwrap().len(), 1);
        assert_eq!(one["cases"][0]["failed_as_before"], failed, "{one}");
    }

    let seen = s.files("seen.");
    assert_eq!(seen.len(), 10);
    for text in &seen {
        for word in [
            "rules-word",
            "system-word",
            "skill-word",
            "project-word",
            "task-word",
            "binary-word",
            "alias g=git",
            "Robin",
            "dontAsk",
        ] {
            assert!(text.contains(word), "{word}: {text}");
        }
        assert!(!text.contains(WORD), "a value of the user reached a run");
        assert!(
            !text.lines().any(|l| l == "CLAUDE.md"),
            "the project holds a file of the setup"
        );
        let folder = Path::new(text.lines().next().unwrap());
        let home = folder.parent().unwrap().join("home");
        assert!(
            text.contains(&format!("{}/.claude/login", home.display())),
            "{text}"
        );
        assert!(!folder.exists(), "{} is left", folder.display());
    }
    assert!(
        s.w.home.join(".claude/login").exists(),
        "the login went with a run"
    );
    assert_eq!(seen.iter().filter(|t| t.contains("from-start")).count(), 6);
}

#[test]
fn a_setup_cannot_open_the_fence_of_the_suite() {
    let s = Suite::new();
    s.call(&["--runs", "1", "--case", "guess"]).unwrap();
    let settings: Value = serde_json::from_str(&s.files("settings.")[0]).unwrap();
    let home = s.w.home.to_str().unwrap();
    assert_eq!(settings["env"]["LAMP"], "on");
    // The file tools reach the throwaway folder only, and no hook starts outside of the sandbox.
    let allow = settings["permissions"]["allow"].as_array().unwrap();
    let files: Vec<_> = allow.iter().filter_map(Value::as_str).collect();
    assert_eq!(files[..3], ["Bash", "Agent", "Skill"]);
    assert_eq!(files.len(), 6);
    assert!(files[3..].iter().all(|rule| rule.contains("/tmp/trial-")));
    let deny = settings["permissions"]["deny"].as_array().unwrap();
    assert!(deny[0].as_str().unwrap().ends_with("/project/.claude/**)"));
    assert_eq!(
        deny[1..],
        [
            json!(format!("Read(/{home}/**)")),
            json!(format!("Edit(/{home}/**)"))
        ]
    );
    assert_eq!(settings["disableAllHooks"], true);
    let fence = &settings["sandbox"];
    assert_eq!(
        (&fence["enabled"], &fence["failIfUnavailable"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(fence["allowUnsandboxedCommands"], false);
    assert_eq!(fence["network"]["deniedDomains"], json!(["*"]));
    let closed = |fence: &Value| -> Vec<String> {
        serde_json::from_value(fence["filesystem"]["denyRead"].clone()).unwrap()
    };
    let tmp = Path::new("/tmp").canonicalize().unwrap();
    let tmp = tmp.to_str().unwrap().to_owned();
    assert_eq!(closed(fence)[..2], [home.to_owned(), tmp]);
    let open = fence["filesystem"]["allowRead"].as_array().unwrap();
    assert!(open.len() == 1 && open[0].as_str().unwrap().contains("/trial-"));
    let write = fence["filesystem"]["allowWrite"].as_array().unwrap();
    let write: Vec<_> = write.iter().filter_map(Value::as_str).collect();
    assert!(matches!(write[..], [a, b] if a.ends_with("/project") && b.ends_with("/tmp")));

    // A login outside of the home folder stays closed too, and no token reaches the agent.
    let other = Sandbox::new(Path::new(SLOP)).unwrap();
    let outside = other.home().canonicalize().unwrap();
    let mut cmd = s.w.sandbox.command(SLOP);
    cmd.args(["improve", "suite", s.cases.to_str().unwrap(), "--setup"])
        .arg(&s.setup)
        .args(["--runs", "1", "--case", "guess"])
        .env("CLAUDE_CONFIG_DIR", &outside);
    for name in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
    ] {
        cmd.env(name, "made-up-token");
    }
    assert!(cmd.output().unwrap().status.success());
    let settings = s.files("settings.");
    let outside = outside.to_str().unwrap();
    let ours: Vec<_> = settings.iter().filter(|t| t.contains(outside)).collect();
    assert_eq!(ours.len(), 1);
    let ours: Value = serde_json::from_str(ours[0]).unwrap();
    assert_eq!(closed(&ours["sandbox"])[..2], [home, outside]);
    assert_eq!(ours["permissions"]["deny"].as_array().unwrap().len(), 5);
    assert!(
        s.files("seen.")
            .iter()
            .all(|t| !t.contains("made-up-token"))
    );

    let runs = s.files("seen.").len();
    let refused = |more: &[&str], word: &str| {
        let error = s.call(more).unwrap_err();
        assert!(error.contains(word), "{word}: {error}");
        assert_eq!(s.files("seen.").len(), runs, "{word} started a client");
    };
    refused(&["--runs", "0"], "--runs takes 1 to 20");
    refused(&["--case", "other"], "no case other");
    for (failure, word) in [
        (json!({"result": ""}), "failure needs either"),
        (json!({"result_bytes": 0}), "failure needs either"),
        (json!({"result": "("}), "guess/case.json"),
        (json!({"other": 1}), "guess/case.json"),
        (
            json!({"result": "x", "result_bytes": 1}),
            "failure needs either",
        ),
    ] {
        s.case("guess", &failure);
        refused(&[], word);
    }
    s.case("guess", &json!({"result": "x"}));
    s.write(&s.setup.join("settings.json"), r#"{"hooks":{}}"#);
    refused(&[], "take hooks out");
    let helper = r#"{"apiKeyHelper":"x"}"#;
    s.write(&s.setup.join("settings.json"), helper);
    refused(&[], "take apiKeyHelper out");
    s.write(&s.setup.join("settings.json"), "{}");
    let mut cmd = s.w.sandbox.command(SLOP);
    cmd.args(["improve", "suite", s.cases.to_str().unwrap(), "--setup"])
        .arg(&s.setup)
        .env("HTTPS_PROXY", "http://robin:made-up@proxy.invalid");
    let out = cmd.output().unwrap();
    assert!(!out.status.success());
    let text = [out.stdout, out.stderr].concat();
    assert!(String::from_utf8_lossy(&text).contains("HTTPS_PROXY holds a password"));
    assert!(!String::from_utf8_lossy(&text).contains("made-up"));
    let own = s.cases.join("guess/project/.claude/settings.json");
    s.write(&own, r#"{"permissions":{"allow":["Write"]}}"#);
    refused(&["--case", "guess"], "could open the fence");
}

/// A personal ignore rule can keep a file out of Git, and then the task cannot be solved from any other copy.
#[test]
fn every_file_that_a_repeated_failure_expects_is_in_git() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // The build copy of cargo-mutants has no repository, so Git names no file there.
    if !root.join(".git").exists() {
        eprintln!("not checked: this copy has no Git repository");
        return;
    }
    let mut seen = 0;
    for folder in ["evals/cases", "evals/kept"] {
        for dir in root.join(folder).read_dir().unwrap() {
            let dir = dir.unwrap().path();
            let out = Command::new("git")
                .args(["ls-files", "project", "home"])
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(out.status.success());
            let files = String::from_utf8(out.stdout).unwrap();
            // The start script can make a file too.
            let start = std::fs::read_to_string(dir.join("start.sh")).unwrap_or_default();
            let made = start.lines().filter(|line| !line.starts_with('#'));
            let made = made.flat_map(str::split_whitespace);
            let paths: Vec<&str> = files.lines().chain(made).collect();
            let case: Value =
                serde_json::from_slice(&std::fs::read(dir.join("case.json")).unwrap()).unwrap();
            let words = case["expect"].as_array().unwrap().iter();
            for word in words.flat_map(|e| e["has"].as_array().unwrap()) {
                let word = word.as_str().unwrap().trim_end_matches(':');
                let is_file = !word.contains(' ')
                    && word.rsplit_once('.').is_some_and(|(_, end)| {
                        !end.is_empty() && end.chars().all(|c| c.is_ascii_alphabetic())
                    });
                if is_file {
                    seen += 1;
                    assert!(
                        paths.iter().any(|path| Path::new(path).ends_with(word)),
                        "{}: {word} is not in Git",
                        dir.display()
                    );
                }
            }
        }
    }
    assert!(seen > 0);
}
