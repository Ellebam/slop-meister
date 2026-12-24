//! The scripts that replace a mac job that GitHub dropped, against made-up answers of GitHub.
use serde_json::{Value, json};
use slop_testkit::{Sandbox, write_program};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant, SystemTime},
};

const SCRIPTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.github/scripts");
const DROPPED: &str =
    "The job was not acquired by Runner of type hosted even after multiple attempts";
/// What mac-job.sh calls.
const JOB_TOOLS: [&str; 5] = ["cargo", "rustc", "rustdoc", "node", "npm"];
struct World {
    sandbox: Sandbox,
    home: PathBuf,
}

impl World {
    /// Main and one pull request, whose mac job GitHub dropped twice.
    fn plain() -> Self {
        let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
        let home = sandbox.home().canonicalize().unwrap();
        let w = Self { sandbox, home };
        for dir in ["fake", "api", "origin/.github/scripts"] {
            fs::create_dir_all(w.home.join(dir)).unwrap();
        }
        // An "ago" of a job becomes its end time. Everything that writes is only recorded.
        w.program(
            "fake/gh",
            r#"path=$(echo "$2" | cut -d / -f 4-)
if { true >&9; } 2> /dev/null; then echo 'gh has the lock' >&2; exit 1; fi
[ ! -e "$HOME/broken" ] || { echo 'gh: not signed in' >&2; exit 4; }
case " $* " in *' -f '*|*' -X '*) shift; echo "$path $*" >> "$HOME/writes"
    case $path in */rerun) [ ! -e "$HOME/no-rerun" ]; exit ;; *) exit ;; esac ;; esac
file="$HOME/api/$(echo "$path" | cut -d '?' -f 1 | tr / _)"
[ -e "$file" ] || { echo "no answer for $path" >&2; exit 1; }
# Like GitHub it gives 100 entries at once, and the next ones only to a call that asks for all pages.
pages='(if type == "array" then [] else [keys[] as $k | select(.[$k] | type == "array") | $k] end) as $p |
    if type == "object" and $p == [] then . else getpath($p) as $all |
    range(0; [($all | length), 1] | max; 100) as $i | setpath($p; $all[$i:$i + 100]) end'
case " $* " in *' --paginate '*) ;; *) pages="first($pages)" ;; esac
# Only the builds of the wanted commit and event.
sha=$(echo "$path" | sed -n 's/.*[?&]head_sha=\([0-9a-f]*\).*/\1/p') event=$(echo "$path" | sed -n 's/.*[?&]event=\([a-z_]*\).*/\1/p')
wanted='if type == "object" and has("workflow_runs") then .workflow_runs |= map(select(.head_sha == $sha and .event == $event)) else . end'
answer=$(jq '(.jobs?[]? | select(.ago)) |= (.completed_at = (now - .ago | todate))' "$file") || exit 1
echo "$answer" | jq --arg sha "$sha" --arg event "$event" "$wanted" | jq "$pages" | jq -r "$4""#,
        );
        w.program("fake/sw_vers", "echo 15.7");
        w.program("fake/uname", "echo Darwin");
        for tool in JOB_TOOLS {
            w.program(&format!("fake/{tool}"), "");
        }
        w.program(
            "fake/git",
            r#"if { true >&9; } 2> /dev/null; then echo "$*" >> "$HOME/git-has-lock"; fi
[ ! -e "$HOME/git-hook" ] || . "$HOME/git-hook"
PATH=${PATH#*:} exec git "$@""#,
        );
        w.program(
            "free",
            r#"[ ! -e "$HOME/busy" ] || exit 75
echo 'the computer is reserved'
export code=75
[ ! -e "$HOME/free-hook" ] || . "$HOME/free-hook"
# This program keeps the lock of the run as long as the test runs, and only then.
case $* in *mac-job.sh*) { true >&9; } || exit 1 ;;
    *) if { true >&9; } 2> /dev/null; then echo 'the look at the computer has the lock' >&2; exit 1; fi ;; esac
exec "$@""#,
        );
        w.put("origin/a", "1\n");
        w.put(
            "origin/.github/scripts/mac-job.sh",
            // Something that the test leaves running must not keep the lock.
            "set -e\nif { true >&9; } 2> /dev/null; then exit 1; fi\nsh b.sh > \"$HOME/called\"\necho \"$TARGET $CARGO_BUILD_JOBS $RUST_TEST_THREADS $GIT_CONFIG_GLOBAL ${GH_TOKEN-none}\" > \"$HOME/ran\"\n\
             git rev-parse HEAD^1 HEAD^2 >> \"$HOME/ran\"\n[ ! -e \"$HOME/during\" ] || . \"$HOME/during\"\n",
        );
        w.git(&["init", "-q", "-b", "main"]);
        w.commit();
        w.git(&["checkout", "-q", "-b", "change"]);
        // A change that calls Git counts like every other one.
        w.put("origin/a", "2\n");
        w.put("origin/b.sh", "git rev-parse HEAD^2\n");
        w.commit();
        w.answer("commits_main", json!({"sha": w.sha("main")}));
        w.pull(&w.sha("change"));
        w.build(&w.sha("change"), "pull_request", "change");
        w.jobs(vec![w.mac(1, 11), w.mac(2, 12)]);
        w.note(11, DROPPED);
        w.note(12, DROPPED);
        w.status(&w.sha("change"), "other");
        w.earlier(&w.sha("change"), "cancelled");
        w
    }
    fn put(&self, file: &str, text: &str) {
        fs::write(self.home.join(file), text).unwrap();
    }
    fn program(&self, file: &str, body: &str) {
        write_program(&self.home.join(file), format!("#!/bin/sh\n{body}\n"), 0o755);
    }
    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
            .args(args)
            .current_dir(self.home.join("origin"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }
    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "change"]);
    }
    fn sha(&self, name: &str) -> String {
        self.git(&["rev-parse", name])
    }
    fn answer(&self, name: &str, value: Value) {
        self.put(&format!("api/{name}"), &value.to_string());
    }
    fn edit(&self, name: &str, change: impl Fn(&mut Value)) {
        let file = self.home.join("api").join(name);
        let mut value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        change(&mut value);
        self.answer(name, value);
    }
    fn pull(&self, sha: &str) {
        let head = json!({"sha": sha, "ref": "change", "repo": {"id": 1}});
        self.answer(
            "pulls",
            json!([{"draft": false, "head": head, "base": {"repo": {"id": 1}}},
                {"draft": false, "base": {"repo": {"id": 1}},
                    "head": {"sha": "c".repeat(40), "ref": "other", "repo": {"id": 1}}}]),
        );
    }
    fn build(&self, sha: &str, event: &str, branch: &str) {
        let run = json!({"id": 7, "head_sha": sha, "event": event, "head_branch": branch,
            "status": "completed", "conclusion": "failure",
            "repository": {"id": 1}, "head_repository": {"id": 1}});
        // A draft with the same commit has a newer build.
        let mut draft = run.clone();
        draft["id"] = 8.into();
        draft["event"] = "pull_request".into();
        draft["head_branch"] = "draft".into();
        // This build stands behind many others.
        let mut all = vec![draft; 100];
        all.push(run);
        self.answer(
            "actions_workflows_slop.yml_runs",
            json!({"workflow_runs": all}),
        );
    }
    fn mac(&self, attempt: u64, id: u64) -> Value {
        json!({"name": "mac", "id": id, "run_attempt": attempt, "status": "completed",
            "conclusion": "cancelled", "runner_id": 0, "ago": 600})
    }
    fn jobs(&self, mut jobs: Vec<Value>) {
        for (name, id, conclusion) in [("build", 21, "success"), ("tests", 22, "failure")] {
            jobs.push(
                json!({"name": name, "id": id, "run_attempt": 2, "status": "completed",
                "conclusion": conclusion, "runner_id": 5}),
            );
        }
        // The first page holds nothing of interest.
        let mut all = vec![json!({"name": "other", "run_attempt": 1}); 100];
        all.append(&mut jobs);
        self.answer("actions_runs_7_jobs", json!({"jobs": all}));
    }
    fn note(&self, id: u64, text: &str) {
        self.answer(
            &format!("check-runs_{id}_annotations"),
            json!([{"message": text}]),
        );
    }
    fn status(&self, sha: &str, context: &str) {
        self.answer(
            &format!("commits_{sha}_status"),
            json!({"statuses": [{"context": context, "state": "success"}]}),
        );
    }
    /// The mac job of an older build of the same commit.
    fn earlier(&self, sha: &str, conclusion: &str) {
        let mut tries = vec![json!({"conclusion": "cancelled"}); 100];
        tries.push(json!({"conclusion": conclusion}));
        self.answer(
            &format!("commits_{sha}_check-runs"),
            json!({"check_runs": tries}),
        );
    }
    fn aged(&self, seconds: u64) {
        self.edit("actions_runs_7_jobs", |v| {
            for job in v["jobs"].as_array_mut().unwrap() {
                if job.get("ago").is_some() {
                    job["ago"] = seconds.into();
                }
            }
        });
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut path = vec![self.home.join("fake")];
        path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        let script = Path::new(SCRIPTS).join("mac-local.sh");
        let text = fs::read_to_string(&script).unwrap();
        let repo = text.lines().find_map(|l| l.strip_prefix("repo=")).unwrap();
        // A job in the background can pass on an ignored HUP, which bash then cannot catch.
        let mut cmd = self.sandbox.command("perl");
        // Cargo on macOS can pass on an open file 9 of its own, which the fakes would take for the lock.
        let start = "use POSIX; POSIX::close(9); $SIG{HUP} = 'DEFAULT';
            POSIX::dup2(0, 9) if $ENV{OPEN_9}; exec @ARGV or die";
        cmd.args(["-e", start, "bash"])
            .arg(script)
            .args(args)
            .env("HOME", &self.home)
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("GH_TOKEN", "a login")
            .env("MAC_LOCAL_STATE", self.home.join("state"))
            .env("MAC_LOCAL_FREE", self.home.join("free"))
            // Git asks this folder instead of GitHub.
            .env("GIT_CONFIG_COUNT", "1")
            .env(
                "GIT_CONFIG_KEY_0",
                format!("url.{}.insteadOf", self.home.join("origin").display()),
            )
            .env(
                "GIT_CONFIG_VALUE_0",
                format!("https://github.com/{repo}.git"),
            );
        cmd
    }
    fn script(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
    /// The news of one look. A look without news ends with 1 and prints no fault.
    fn look(&self) -> String {
        let out = self.script(&["look"]);
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(
            fs::read_to_string(self.home.join("state/fails")).unwrap(),
            "0\n",
            "{error}"
        );
        if !out.status.success() {
            assert_eq!(out.status.code(), Some(1), "{error}");
            return String::new();
        }
        self.seen()
    }
    fn seen(&self) -> String {
        String::from_utf8(self.script(&["seen"]).stdout).unwrap()
    }
    fn writes(&self) -> String {
        fs::read_to_string(self.home.join("writes")).unwrap_or_default()
    }
    fn wait_for(&self, what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn alive(pid: &str) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let stat = String::from_utf8(out.stdout).unwrap();
    !stat.trim().is_empty() && !stat.starts_with('Z')
}

#[test]
fn dropped_job_is_replaced_once_for_the_exact_head() {
    let w = World::plain();
    let (main, sha) = (w.sha("main"), w.sha("change"));
    assert_eq!(w.look(), format!("run {sha}\n"));
    assert_eq!(w.look(), "", "the same news does not come twice");
    let out = w.script(&["run", &sha]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!w.home.join("git-has-lock").exists());
    let called = fs::read_to_string(w.home.join("called")).unwrap();
    assert_eq!(called, format!("{sha}\n"));
    let ran = fs::read_to_string(w.home.join("ran")).unwrap();
    assert_eq!(
        ran,
        format!("aarch64-apple-darwin 4 4 /dev/null none\n{main}\n{sha}\n")
    );
    let writes = w.writes();
    let lines: Vec<_> = writes.lines().collect();
    assert_eq!(lines.len(), 2, "{writes}");
    assert!(
        lines[0].starts_with(&format!("statuses/{sha} ")),
        "{writes}"
    );
    for part in ["state=success", "context=mac-local", "macOS 15.7, Git 2."] {
        assert!(lines[0].contains(part), "{part}: {writes}");
    }
    assert!(
        lines[1].starts_with("actions/jobs/22/rerun ") && lines[1].ends_with("-X POST"),
        "{writes}"
    );
    assert!(!w.home.join("state/work").exists(), "the clone is gone");
    assert!(
        w.home.join(format!("state/{sha}.log")).exists(),
        "the log stays"
    );
}

#[test]
fn builds_that_are_not_ours_to_replace_start_nothing() {
    let w = World::plain();
    let sha = w.sha("change");
    let reset = || {
        w.pull(&sha);
        w.build(&sha, "pull_request", "change");
        w.jobs(vec![w.mac(1, 11), w.mac(2, 12)]);
        w.note(12, DROPPED);
        w.aged(7200);
    };
    let with = |key: &str, value: Value| {
        let mut job = w.mac(2, 12);
        job[key] = value;
        w.jobs(vec![w.mac(1, 11), job]);
    };
    let pulls = |change: &dyn Fn(&mut Value)| w.edit("pulls", |v| change(&mut v[0]));
    let runs = |key: &str, value: Value| {
        w.edit("actions_workflows_slop.yml_runs", |v| {
            v["workflow_runs"][100][key] = value.clone()
        })
    };
    let cases: [(&str, &dyn Fn()); 15] = [
        ("a branch whose name is the same number", &|| {
            pulls(&|p| p["head"]["ref"] = "01".into());
            runs("head_branch", "1".into())
        }),
        ("a fork with the same commit and branch name", &|| {
            runs("head_repository", json!({"id": 2}))
        }),
        ("a hotfix that got another name later", &|| {
            runs("head_branch", "hotfix/a".into())
        }),
        ("a fork", &|| pulls(&|p| p["head"]["repo"]["id"] = 2.into())),
        ("a deleted fork", &|| {
            pulls(&|p| p["head"]["repo"] = Value::Null)
        }),
        ("a draft", &|| pulls(&|p| p["draft"] = true.into())),
        ("a hotfix", &|| {
            pulls(&|p| p["head"]["ref"] = "hotfix/a".into())
        }),
        ("a newer push", &|| {
            pulls(&|p| p["head"]["sha"] = "b".repeat(40).into())
        }),
        ("a tag", &|| w.build(&w.sha("main"), "push", "v1.0.0")),
        ("a build that still runs", &|| {
            runs("status", "in_progress".into())
        }),
        ("a build that is green again", &|| {
            runs("conclusion", "success".into())
        }),
        ("a job that GitHub still runs", &|| {
            with("status", "queued".into())
        }),
        ("a job that passed", &|| {
            with("conclusion", "success".into())
        }),
        ("a job that ran and failed", &|| {
            let mut job = w.mac(1, 11);
            job["conclusion"] = "failure".into();
            job["runner_id"] = 5.into();
            w.jobs(vec![job]);
            w.aged(7200)
        }),
        ("a build that a person stopped", &|| {
            w.note(12, "The run was canceled by @someone.")
        }),
    ];
    for (why, case) in cases {
        reset();
        case();
        assert_eq!(w.look(), "", "{why}");
        let out = w.script(&["run", &sha]);
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(1), "{why}: {error}");
        assert_eq!(
            error, "GitHub shows no dropped build for this head\n",
            "{why}"
        );
    }
    reset();
    w.edit("actions_runs_7_jobs", |v| {
        let jobs = v["jobs"].as_array_mut().unwrap();
        let build = jobs.iter_mut().find(|j| j["name"] == "build").unwrap();
        build["conclusion"] = "failure".into()
    });
    assert_eq!(w.look(), "", "a red Linux build stays red");
    // The first try found a fault, so a green run here would hide it.
    reset();
    let mut failed = w.mac(1, 11);
    failed["conclusion"] = "failure".into();
    failed["runner_id"] = 5.into();
    w.jobs(vec![failed, w.mac(2, 12)]);
    w.aged(7200);
    assert_eq!(w.look(), format!("wait {sha} failed-before\n"));
    assert!(!w.script(&["run", &sha]).status.success());
    // The failure is in an older build, for example before the pull request was opened again.
    let w = World::plain();
    let sha = w.sha("change");
    w.earlier(&sha, "failure");
    w.aged(7200);
    assert_eq!(w.look(), format!("wait {sha} failed-before\n"));
    assert!(!w.script(&["run", &sha]).status.success());
    // A person stopped the first try, then GitHub dropped the second.
    let w = World::plain();
    let sha = w.sha("change");
    w.note(11, "The run was canceled by @someone.");
    assert_eq!(w.look(), format!("run {sha}\n"));
    // Somebody already ran this head by hand.
    let w = World::plain();
    let sha = w.sha("change");
    w.status(&sha, "mac-local");
    w.aged(7200);
    assert_eq!(w.look(), format!("wait {sha} status-set\n"));
    assert!(!w.script(&["run", &sha]).status.success());
    assert!(!w.home.join("ran").exists() && w.writes().is_empty());
    // Main has another change of the same line.
    let w = World::plain();
    let sha = w.sha("change");
    w.git(&["checkout", "-q", "main"]);
    w.put("origin/a", "3\n");
    w.commit();
    w.answer("commits_main", json!({"sha": w.sha("main")}));
    w.aged(7200);
    assert_eq!(w.look(), format!("wait {sha} conflict\n"));
    assert!(!w.script(&["run", &sha]).status.success());
    assert!(!w.home.join("ran").exists() && w.writes().is_empty());
}

#[test]
fn finished_main_is_replaced_too() {
    let w = World::plain();
    w.git(&["checkout", "-q", "main"]);
    w.git(&["merge", "-q", "--ff-only", "change"]);
    let sha = w.sha("main");
    w.answer("commits_main", json!({"sha": sha}));
    w.answer("pulls", json!([]));
    w.build(&sha, "push", "main");
    assert_eq!(w.look(), format!("run {sha}\n"));
}

#[test]
fn a_file_9_that_the_caller_left_open_is_not_the_lock() {
    let w = World::plain();
    let out = w.command(&["look"]).env("OPEN_9", "1").output().unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    assert_eq!(w.seen(), format!("run {}\n", w.sha("change")), "{error}");
}

#[test]
fn busy_mac_waits_and_tells_once_after_an_hour() {
    let w = World::plain();
    let sha = w.sha("change");
    w.put("busy", "");
    assert_eq!(w.look(), "");
    w.aged(3700);
    // Orca can lose a wake, so unread news wakes again after 30 minutes and not before.
    assert!(w.script(&["look"]).status.success());
    assert!(!w.script(&["look"]).status.success());
    let old = Command::new("touch")
        .args(["-t", "202001010000", "state/woke", "state/news"])
        .current_dir(&w.home)
        .status();
    assert!(old.unwrap().success());
    assert!(w.script(&["look"]).status.success());
    assert_eq!(w.seen(), format!("wait {sha} busy\n"));
    assert_eq!(w.look(), "", "exactly one message");
    fs::remove_file(w.home.join("busy")).unwrap();
    assert_eq!(w.look(), format!("run {sha}\n"), "it still starts later");
    // The computer got busy again before the bot started the run.
    w.put("busy", "");
    assert_eq!(w.script(&["run", &sha]).status.code(), Some(75));
    fs::remove_file(w.home.join("busy")).unwrap();
    // A broken program is not a busy computer.
    w.program("faulty", "exit 3");
    let mut broken = w.command(&["run", &sha]);
    broken.env("MAC_LOCAL_FREE", w.home.join("faulty"));
    assert_eq!(broken.output().unwrap().status.code(), Some(3));
    let said = fs::File::open(w.home.join(format!("state/{sha}.said"))).unwrap();
    for (minutes, news) in [(20, String::new()), (31, format!("run {sha}\n"))] {
        let then = SystemTime::now() - Duration::from_secs(minutes * 60);
        said.set_modified(then).unwrap();
        let before = said.metadata().unwrap().modified().unwrap();
        assert_eq!(w.look(), news, "{minutes} minutes later");
        let same = said.metadata().unwrap().modified().unwrap() == before;
        assert_eq!(
            same,
            news.is_empty(),
            "a quiet look must not start the time again"
        );
    }
    let w = World::plain();
    w.aged(3700);
    w.program("free", "exit 3");
    let sha = w.sha("change");
    assert_eq!(w.look(), format!("wait {sha} free-failed\n"));
}

#[test]
fn one_dropped_job_is_enough() {
    let w = World::plain();
    let sha = w.sha("change");
    w.jobs(vec![w.mac(1, 11)]);
    assert_eq!(w.look(), format!("run {sha}\n"));
    // The test ends only when the process that it leaves behind ignores the usual signal.
    w.put(
        "during",
        r#"(trap '' TERM; : > "$HOME/ready"; exec sleep 300) &
echo $! > "$HOME/pid"
while [ ! -e "$HOME/ready" ]; do sleep 0.05; done
"#,
    );
    let out = w.script(&["run", &sha]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(w.writes().lines().count(), 2);
    let left = fs::read_to_string(w.home.join("pid")).unwrap();
    w.wait_for("a green test leaves nothing running", || {
        !alive(left.trim())
    });
}

#[test]
fn looks_that_fail_wake_the_bot_after_an_hour() {
    let w = World::plain();
    w.put("broken", "");
    for _ in 0..12 {
        assert!(!w.script(&["look"]).status.success());
        assert_eq!(w.seen(), "");
    }
    assert!(w.script(&["look"]).status.success());
    assert_eq!(w.seen(), "the last 12 looks failed\n");
}

#[test]
fn status_needs_a_green_run_and_an_unchanged_github() {
    for (why, during) in [
        ("a red command", "false"),
        ("a busy computer", "touch \"$HOME/busy\"; exit 75"),
        (
            "the head moved",
            r#"sed -i.old "s/$(git rev-parse HEAD^2)/$(git rev-parse HEAD^1)/" "$HOME/api/pulls""#,
        ),
        (
            "GitHub found a Mac",
            r#"sed -i.old 's/"completed"/"in_progress"/g' "$HOME/api/actions_workflows_slop.yml_runs""#,
        ),
        (
            "the build was started anew",
            r#"cd "$HOME/api" && cp actions_runs_7_jobs actions_runs_9_jobs
sed -i.old 's/"id":7/"id":9/' actions_workflows_slop.yml_runs"#,
        ),
        (
            "the tests job was started again",
            r#"sed -i.old 's/"id":22/"id":23/' "$HOME/api/actions_runs_7_jobs""#,
        ),
        (
            "GitHub dropped another try",
            r#"cd "$HOME/api" && cp check-runs_12_annotations check-runs_13_annotations
sed -i.old 's/"id":12/"id":13/' actions_runs_7_jobs"#,
        ),
        (
            "somebody set the status meanwhile",
            r#"echo '{"statuses":[{"context":"mac-local","state":"success"}]}' > "$HOME/api/commits_$(git rev-parse HEAD^2)_status""#,
        ),
        (
            "main moved",
            r#"cd "$HOME/origin" && git checkout -q main && git -c user.name=t -c user.email=t@example.test commit -q --allow-empty -m next
echo "{\"sha\":\"$(git rev-parse HEAD)\"}" > "$HOME/api/commits_main""#,
        ),
        (
            "main moved and a tag with its name shows the old one",
            r#"old=$(git rev-parse HEAD^1)
cd "$HOME/origin" && git checkout -q main && git -c user.name=t -c user.email=t@example.test commit -q --allow-empty -m next
git tag main $old && echo "{\"sha\":\"$(git rev-parse HEAD)\"}" > "$HOME/api/commits_main""#,
        ),
        (
            "main moved and a tag with the name of our own branch shows the old one",
            r#"old=$(git rev-parse HEAD^1)
cd "$HOME/origin" && git checkout -q main && git -c user.name=t -c user.email=t@example.test commit -q --allow-empty -m next
git -C "$HOME/state/git" tag main-run $old && echo "{\"sha\":\"$(git rev-parse HEAD)\"}" > "$HOME/api/commits_main""#,
        ),
        (
            "main moved and a look of the timer writes the old one again",
            r#"old=$(git rev-parse HEAD^1)
cat > "$HOME/git-hook" <<END
case "\$*" in '-C git rev-parse '*)
    for ref in main main-look; do PATH=\${PATH#*:} command git -C git update-ref refs/heads/\$ref $old; done ;;
esac
END
cd "$HOME/origin" && git checkout -q main && git -c user.name=t -c user.email=t@example.test commit -q --allow-empty -m next
echo "{\"sha\":\"$(git rev-parse HEAD)\"}" > "$HOME/api/commits_main""#,
        ),
    ] {
        let w = World::plain();
        w.put("during", &format!("{during}\n"));
        let out = w.script(&["run", &w.sha("change")]);
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(
            !out.status.success() && error.contains("no status"),
            "{why}: {error}"
        );
        assert!(w.home.join("ran").exists(), "{why}: {error}");
        assert_eq!(w.writes(), "", "{why}");
        assert!(!w.home.join("state/work").exists(), "{why}");
        if why == "a busy computer" {
            assert_eq!(out.status.code(), Some(75));
            w.aged(7200);
            let sha = w.sha("change");
            assert_eq!(w.look(), format!("wait {sha} busy\n"), "it is told later");
        }
        if why == "a red command" {
            let red = format!("state/{}.red", w.sha("change"));
            assert!(w.home.join(red).exists());
            assert_eq!(w.look(), "", "a red run does not come again");
        }
    }
}

#[test]
fn missing_program_is_named_and_is_no_red_test() {
    let w = World::plain();
    let sha = w.sha("change");
    // Only what this folder holds is in the PATH of the job, as with a timer that starts without a login.
    w.put(
        "free-hook",
        r#"case $1 in bash)
    PATH=${PATH#*:}; rm -rf "$HOME/few"; mkdir "$HOME/few"
    for p in sh bash git; do printf '#!/bin/sh\nexec "%s" "$@"\n' "$(command -v $p)" > "$HOME/few/$p"; done
    for p in cargo rustc rustdoc node npm; do [ "$p" = "$(cat "$HOME/missing")" ] || cp "$HOME/fake/$p" "$HOME/few/"; done
    chmod 755 "$HOME/few/"*; PATH=$HOME/few ;;
esac
"#,
    );
    w.put("during", "cargo && rustc && rustdoc && node && npm\n");
    for tool in JOB_TOOLS {
        w.put("missing", tool);
        let out = w.script(&["run", &sha]);
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(
            error.starts_with(&format!("not in the PATH: {tool}\nnothing started")),
            "{error}"
        );
        assert_eq!(out.status.code(), Some(69), "{error}");
        for left in ["red", "log"] {
            assert!(!w.home.join(format!("state/{sha}.{left}")).exists());
        }
        assert!(!w.home.join("state/work").exists() && !w.home.join("ran").exists());
    }
    assert_eq!(w.look(), format!("run {sha}\n"), "the head stays in sight");
    w.put("missing", "");
    let out = w.script(&["run", &sha]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(w.writes().lines().count(), 2);
}

#[test]
fn killed_run_leaves_no_status_and_no_test_behind() {
    for signal in ["TERM", "HUP", "KILL"] {
        let w = World::plain();
        let sha = w.sha("change");
        let wait = "echo $$ > \"$HOME/pid\"\nwhile [ -e \"$HOME/api\" ] && [ ! -e \"$HOME/end\" ]; do sleep 0.05; done\n";
        w.put("during", wait);
        let mut shell = w
            .command(&["run", &sha])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = w.home.join("pid");
        w.wait_for("the test starts", || {
            fs::read_to_string(&pid).is_ok_and(|p| p.ends_with('\n'))
        });
        let job = fs::read_to_string(&pid).unwrap().trim().to_owned();
        let killed = Command::new("kill")
            .args(["-s", signal, &shell.id().to_string()])
            .status();
        assert!(killed.unwrap().success());
        w.wait_for("the script ends", || shell.try_wait().unwrap().is_some());
        if signal == "KILL" {
            // Nobody can clean up now. The test keeps the Mac until it ends and reports nothing.
            assert!(alive(&job));
            w.put("busy", "");
            assert_eq!(w.look(), "");
            assert!(w.home.join("state/work").exists());
            w.put("end", "");
            fs::remove_file(w.home.join("busy")).unwrap();
        } else {
            assert!(!w.home.join("state/work").exists(), "{signal}");
        }
        w.wait_for("the test ends", || !alive(&job));
        assert_eq!(w.writes(), "", "{signal}");
        assert_eq!(
            w.look(),
            format!("run {sha}\n"),
            "{signal}: the head comes again"
        );
        assert!(!w.home.join("state/work").exists(), "{signal}");
    }
}

#[test]
fn second_run_at_the_same_time_is_refused_and_no_look_clears_the_clone_of_the_first() {
    let w = World::plain();
    let sha = w.sha("change");
    // A killed run left its clone. The next run stands still before it has done anything.
    fs::create_dir_all(w.home.join("state/work")).unwrap();
    w.put("state/work/other", "");
    // A second run that gets as far as the test ends red. Without the home of this test nothing waits.
    w.put(
        "free-hook",
        r#"mkdir "$HOME/first" 2> /dev/null && while [ -e "$HOME/api" ] && [ ! -e "$HOME/go" ]; do sleep 0.05; done
"#,
    );
    w.put(
        "during",
        r#"echo x >> "$HOME/runs"
[ -e "$HOME/go" ] && [ "$(wc -l < "$HOME/runs")" -eq 1 ]
while [ -e "$HOME/api" ] && [ ! -e "$HOME/end" ]; do sleep 0.05; done
"#,
    );
    let mut first = w.command(&["run", &sha]).spawn().unwrap();
    w.wait_for("the first run", || w.home.join("first").exists());
    let refused = |when: &str| {
        let out = w.script(&["run", &sha]);
        assert_eq!(out.status.code(), Some(75), "{when}: {out:?}");
        w.script(&["look"]);
        assert!(w.home.join("state/work").exists(), "{when}");
    };
    refused("before its clone");
    assert!(w.home.join("state/work/other").exists());
    w.put("go", "");
    w.wait_for("the test", || w.home.join("runs").exists());
    refused("during its test");
    w.put("end", "");
    assert!(first.wait().unwrap().success());
    assert_eq!(w.writes().lines().count(), 2);
    // A link in place of the lock is refused and not written.
    let lock = w.home.join("state/lock");
    fs::remove_file(&lock).unwrap();
    std::os::unix::fs::symlink(w.home.join("elsewhere"), &lock).unwrap();
    assert_eq!(w.script(&["run", &sha]).status.code(), Some(75));
    assert!(!w.home.join("elsewhere").exists());
    assert_eq!(fs::read_to_string(w.home.join("runs")).unwrap(), "x\n");
}

#[test]
fn computer_that_is_no_mac_sets_no_status() {
    // Another system can have a program with the name sw_vers.
    for (tool, body) in [("sw_vers", "exit 127"), ("uname", "echo Linux")] {
        let w = World::plain();
        w.program(&format!("fake/{tool}"), body);
        assert!(!w.script(&["run", &w.sha("change")]).status.success());
        assert!(!w.home.join("ran").exists() && w.writes().is_empty());
    }
}

#[test]
fn status_without_a_new_tests_job_is_told() {
    let w = World::plain();
    let sha = w.sha("change");
    w.aged(7200);
    w.put("no-rerun", "");
    assert!(!w.script(&["run", &sha]).status.success());
    assert!(w.writes().contains("state=success"));
    w.status(&sha, "mac-local");
    assert_eq!(w.look(), format!("wait {sha} status-set\n"));
}

// GitHub ran each step with bash -e, which a called file does not inherit.
#[test]
fn mac_job_stops_at_the_first_red_command() {
    let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
    let home = sandbox.home();
    fs::create_dir(home.join("fake")).unwrap();
    for tool in ["rustc", "rustdoc", "node", "npm"] {
        write_program(&home.join("fake").join(tool), "#!/bin/sh\n", 0o755);
    }
    let cargo = format!(
        "#!/bin/sh\necho \"$1 $PATH\" >> {0}/calls\n[ \"$(wc -l < {0}/calls)\" -ne \"$(cat {0}/red)\" ] || exit 1\n\
         [ \"$1\" != build ] || {{ mkdir -p target/x/release && cp {0}/fake/node target/x/release/slop; }}\n",
        home.display()
    );
    write_program(&home.join("fake/cargo"), cargo, 0o755);
    for (red, calls) in [(1, 1), (3, 3), (6, 6), (0, 6)] {
        fs::write(home.join("red"), red.to_string()).unwrap();
        let _ = fs::remove_file(home.join("calls"));
        let out = sandbox
            .command("bash")
            .arg(Path::new(SCRIPTS).join("mac-job.sh"))
            .current_dir(home)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", home.join("fake").display()),
            )
            .env("TARGET", "x")
            .output()
            .unwrap();
        assert_eq!(out.status.success(), red == 0, "{red}");
        let text = fs::read_to_string(home.join("calls")).unwrap();
        assert_eq!(text.lines().count(), calls, "{text}");
        if red == 0 {
            assert!(
                text.lines().nth(1).unwrap().ends_with(" /usr/bin:/bin"),
                "{text}"
            );
        }
    }
}
