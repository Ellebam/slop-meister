use serde_json::{Value, json};
use slop_core::api::{release::Digest, state};
use slop_spine::{lock::pin, profile::Resolved};
use std::{
    fs,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::OnceLock,
};

fn binary() -> &'static Path {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| {
        let output = Command::new(env!("CARGO"))
            .args([
                "build",
                "--locked",
                "-p",
                "slop",
                "--bin",
                "slop",
                "--message-format=json",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| {
                let v: Value = serde_json::from_str(line).ok()?;
                if v["target"]["name"] != "slop" {
                    return None;
                }
                v["executable"].as_str().map(PathBuf::from)
            })
            .next()
            .unwrap()
    })
}
fn script(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    slop_testkit::api::write_program(p, format!("#!/bin/sh\nset -eu\n{text}\n"), 0o700);
}
const CODEX: &str = r#"printf 'OpenAI Codex v0.177.1\n--------\nworkdir: .\nmodel: gpt-6.2-sol\nreasoning effort: high\n--------\n' >&2"#;
const AGY: &str = r#"echo '{"event":"init","init":{"model":"gemini-4-neon-high"}}'
printf '%s\n' '{"event":"result","result":{"status":"SUCCESS","response":"{\"passed\":true,\"score\":8}"}}'"#;

fn claude(model: &str, verdict: Value) -> String {
    let settings = json!({"type":"control_response","response":{"request_id":"settings",
        "subtype":"success","response":{"applied":{"model":model,"effort":"high"}}}});
    let mut result = json!({"type":"result","subtype":"success","is_error":false,
        "modelUsage":{model:{"outputTokens":42}}});
    let field = if verdict.is_string() {
        "result"
    } else {
        "structured_output"
    };
    result[field] = verdict;
    format!(r#"printf '%s\n' '{settings}' '{result}'"#)
}

fn ok(out: Output) -> String {
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().trim().into()
}
struct World {
    _tmp: slop_testkit::api::TestHome,
    home: PathBuf,
    repo: PathBuf,
    dir: PathBuf,
    remote: PathBuf,
    pinned: PathBuf,
}
impl World {
    fn cmd(&self, tool: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut cmd = Command::new(tool);
        cmd.env_clear()
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("GIT_CONFIG_GLOBAL", self.home.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("PATH", format!("{}/bin:/usr/bin:/bin", self.home.display()))
            .current_dir(&self.repo);
        cmd
    }
    fn git(&self, args: &[&str]) -> String {
        ok(self.cmd("git").args(args).output().unwrap())
    }
    fn slop(&self, args: &[&str]) -> Value {
        let text = ok(self
            .cmd(binary())
            .arg("--json")
            .args(args)
            .output()
            .unwrap());
        let reply: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(reply["ok"], true);
        reply["result"].clone()
    }
    fn fails(&self, args: &[&str], why: &str) {
        let out = self
            .cmd(binary())
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(1), "{reply}");
        assert!(
            reply["error"].as_str().unwrap().contains(why),
            "{reply} expected {why}"
        );
    }
    fn new(profile: &str) -> Self {
        let tmp = slop_testkit::api::TestHome::new().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let repo = home.join("work");
        fs::create_dir(&repo).unwrap();
        let mut w = Self {
            _tmp: tmp,
            repo,
            dir: home.join("work/.git/slopmeister-config"),
            remote: home.join("remote.git"),
            pinned: PathBuf::new(),
            home,
        };
        w.git(&["init", "-b", "main"]);
        fs::create_dir(w.repo.join(".claude")).unwrap();
        let access = w.repo.join(".claude/access-settings.json");
        fs::write(
            &access,
            r#"{"permissions":{"deny":["Bash(test-denied *)"]}}"#,
        )
        .unwrap();
        fs::set_permissions(access, fs::Permissions::from_mode(0o600)).unwrap();
        w.git(&["config", "--global", "user.name", "Example"]);
        w.git(&[
            "config",
            "--global",
            "user.email",
            "example@example.invalid",
        ]);
        fs::write(
            w.repo.join(".gitignore"),
            "*-NOTES.md\n.claude/access-settings.json\ntarget/result\n",
        )
        .unwrap();
        w.git(&["add", ".gitignore"]);
        w.git(&["commit", "-m", "Baseline"]);
        let baseline = w.git(&["rev-parse", "HEAD"]);
        w.git(&["clone", "--bare", ".", w.remote.to_str().unwrap()]);
        w.git(&["remote", "add", "origin", w.remote.to_str().unwrap()]);
        w.git(&["checkout", "-b", "feature"]);
        fs::write(w.repo.join("change"), "one").unwrap();
        w.git(&["add", "change"]);
        w.git(&["commit", "-m", "Make change"]);
        fs::create_dir(&w.dir).unwrap();
        fs::set_permissions(&w.dir, fs::Permissions::from_mode(0o700)).unwrap();
        let check = w.home.join("record");
        script(
            &check,
            r#"echo check >> "$HOME/checks"
test ! -e "$HOME/blocked" || exit 78
if test "$3" = repository; then exec cat "$HOME/inventory"; fi
if test -f "$HOME/foreign"; then set -- "$1" "$2" "$3" "$4" /other; fi
test "$1 $2 $3 $4" = "--json workspace check --verify-only"
printf '{"v":1,"exit_code":0,"ok":true,"result":{"worktree":"%s","task":"demo","verified":true}}' "$5""#,
        );
        let release = Digest::of(&check).unwrap();
        w.pinned = w
            .home
            .join(".local/share/slop/releases")
            .join(release.as_str())
            .join("slop");
        fs::create_dir_all(w.pinned.parent().unwrap()).unwrap();
        fs::rename(check, &w.pinned).unwrap();
        for (tool, reply) in [
            (
                "claude",
                claude("claude-opus-5-6", json!({"passed":true,"score":8})),
            ),
            (
                "codex",
                format!(
                    r#"{CODEX}
echo '{{"passed":true,"score":8}}'"#
                ),
            ),
            ("agy", AGY.into()),
        ] {
            script(
                &w.home.join("bin").join(tool),
                &format!("cat >/dev/null\n{reply}"),
            );
        }
        let config = w.home.join(".config/slop");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("spine.toml"),format!("[plot.code]\nprofile='default'\ngate={{command=['test','-f','change'],timeout_s=10}}\n{profile}")).unwrap();
        fs::set_permissions(config.join("spine.toml"), fs::Permissions::from_mode(0o600)).unwrap();
        let resolved: Resolved = serde_json::from_value(
            w.slop(&["spine", "resolve", "--plot", "code", "--tool", "codex"]),
        )
        .unwrap();
        let digest = pin(&w.dir, &resolved).unwrap();
        let launch = json!({"worktree":w.repo,"task":"demo","environment":"local","run":"worker","release":release,"spine_digest":digest,"commit":"allow","shipping":"allow","roots":["AGENTS.md"],"baseline":baseline,"ship_target":{"branch":"feature","remote":w.remote}});
        state::save(&w.dir.join("state.json"), &launch).unwrap();
        fs::write(
            w.repo.join("demo-NOTES.md"),
            "# Demo\n## Plan\nShip one change\n### Scenario retry: Check retry\n",
        )
        .unwrap();
        fs::set_permissions(
            w.repo.join("demo-NOTES.md"),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        w
    }
    /// Starts a new count, for a test that repeats a review for another reason.
    fn forget(&self) {
        fs::remove_file(self.dir.join("stages.json")).unwrap();
    }
    fn absent(&self) {
        assert_eq!(self.git(&["ls-remote", "origin", "refs/heads/feature"]), "");
    }
}
const DELIVER: &[&str] = &["deliver", "--push-only"];
const PLAN: &[&str] = &["review", "run", "--mode", "plan", "--prompt", "Check plan"];
const DIFF: &[&str] = &[
    "review",
    "run",
    "--mode",
    "diff",
    "--prompt",
    "Check change",
    "--guide",
    "demo-NOTES.md",
];

#[test]
fn rejects_stale_failed_and_foreign_records_before_every_write() {
    let w = World::new("plan_required=true");
    w.slop(&["candidate", "freeze"]);
    w.fails(DELIVER, "gate.json");
    let gate = w.slop(&["spine", "gate"]);
    for (field, v, why) in [
        ("code", json!(1), "failed gate"),
        ("candidate", json!("other"), "foreign gate"),
        ("owner", json!("other"), "foreign gate"),
    ] {
        let mut changed = gate.clone();
        changed[field] = v;
        state::save(&w.dir.join("gate.json"), &changed).unwrap();
        w.fails(DELIVER, why);
        w.absent();
    }
    state::save(&w.dir.join("gate.json"), &gate).unwrap();
    let notes = w.repo.join("demo-NOTES.md");
    let leak = "**Security Lens:** open must-fix: diagnostic exposes a private field";
    for marker in [
        leak.to_owned(),
        format!("- {leak}"),
        leak.replace("open", "Open"),
    ] {
        fs::write(
            &notes,
            format!("{marker}\n**Security Lens:** fixed another finding"),
        )
        .unwrap();
        w.fails(DELIVER, "security must-fix");
        w.absent();
    }
    fs::write(
        &notes,
        "**Security Lens:** fixed diagnostic leak, rechecked the same input",
    )
    .unwrap();
    fs::write(w.home.join("blocked"), "").unwrap();
    w.fails(DELIVER, "workspace check failed");
    w.absent();
    fs::remove_file(w.home.join("blocked")).unwrap();
    let bytes = fs::read(&w.pinned).unwrap();
    script(&w.pinned, "exit 0");
    w.fails(DELIVER, "digest mismatch");
    w.absent();
    slop_testkit::api::write_program(&w.pinned, bytes, 0o700);
    let report = w.slop(DELIVER);
    assert_eq!(report["pushed"], true);
    assert_eq!(report["review"], "not recorded");
    assert_eq!(report["workspaces"][0]["tests"]["gate"], "passed");
    assert_eq!(report["workspaces"][0]["tests"]["tester"], "not run");
    assert!(
        w.git(&["ls-remote", "origin", "refs/heads/feature"])
            .starts_with(&w.git(&["rev-parse", "HEAD"]))
    );
    assert_eq!(w.slop(DELIVER)["pushed"], false);
    w.git(&["tag", "v1.0.0-test"]);
    fs::write(w.home.join("blocked"), "").unwrap();
    w.fails(
        &["deliver", "--push-only", "--tag", "v1.0.0-test"],
        "workspace check failed",
    );
    assert_eq!(w.git(&["ls-remote", "origin", "refs/tags/v1.0.0-test"]), "");
    assert_eq!(
        fs::read_to_string(w.home.join("checks"))
            .unwrap()
            .lines()
            .count(),
        3
    );
}
#[test]
fn active_models_pauses_and_observed_values() {
    let w = World::new("");
    let path = w.home.join(".config/slop/models.toml");
    let override_with = |text: &str| {
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    };
    override_with("[pause.codex]\nreason='quota'\nuntil=2099-01-01T00:00:00Z");
    w.fails(PLAN, "paused");
    override_with("bad");
    w.fails(PLAN, "models.toml");
    override_with(
        "[default.codex]\nmodel='gpt-6.1-terra'\neffort='high'\nuntil=2099-01-01T00:00:00Z",
    );
    w.fails(PLAN, "strong");
    override_with(
        "[default.codex]\nmodel='gpt-6.2-astra'\neffort='xhigh'\nuntil=2099-01-01T00:00:00Z",
    );
    w.fails(PLAN, "mismatch");
    script(
        &w.home.join("bin/codex"),
        &format!(
            "{}\necho '{{\"passed\":true}}'",
            CODEX
                .replace("gpt-6.2-sol", "gpt-6.2-astra")
                .replace("high", "xhigh")
        ),
    );
    assert_eq!(w.slop(PLAN)["effort"], "xhigh");
    override_with(
        "[default.codex]\nmodel='gpt-6.1-terra'\neffort='high'\nuntil=2001-01-01T00:00:00Z",
    );
    let mut args = PLAN.to_vec();
    args.extend(["--model", "gpt-6.2-astra", "--effort", "low"]);
    w.fails(&args, "strong");
    *args.last_mut().unwrap() = "xhigh";
    assert_eq!(w.slop(&args)["model"], "gpt-6.2-astra");
}
#[test]
fn disabled_end_review_keeps_support_and_candidate_checks() {
    let w = World::new("plan_required=false\n[profile.default.end_reviewer]\nenabled=false");
    let tool = &w.slop(&["spine", "explain"])["roles"]["support"]["tool"];
    assert_eq!(w.slop(PLAN)["tool"], *tool);
    w.slop(&["candidate", "freeze"]);
    w.fails(
        &["review", "run", "--mode", "end", "--prompt", "Check"],
        "end reviewer disabled",
    );
    let support = w.slop(DIFF);
    assert_eq!(support["tool"], *tool);
    assert_eq!(support["tests"], "not run");
    w.slop(&["spine", "gate"]);
    fs::write(w.repo.join("change"), "two").unwrap();
    w.fails(&["candidate", "status"], "changed");
    w.fails(DELIVER, "uncommitted");
    w.absent();
    w.git(&["restore", "change"]);
    assert_eq!(w.slop(DELIVER)["pushed"], true);
}
mod checks;
mod signing;

#[test]
fn guided_reviewer_refuses_empty_denies_before_launch() {
    let w = World::new("[profile.default]\nsupport.tool='claude'");
    fs::write(
        w.repo.join(".claude/access-settings.json"),
        r#"{"permissions":{"deny":[]}}"#,
    )
    .unwrap();
    w.fails(PLAN, "missing Claude reviewer denies");
}

#[test]
fn guided_reviewer_permission_modes() {
    for (tool, full, expected) in [
        ("claude", true, "--permission-mode bypassPermissions"),
        ("codex", true, "--dangerously-bypass-approvals-and-sandbox"),
        ("agy", true, r#""toolPermission":"always-proceed""#),
        ("claude", false, "--permission-mode dontAsk"),
        ("codex", false, "--sandbox read-only"),
        ("agy", false, "--mode plan --sandbox"),
    ] {
        let w = World::new(&format!("[profile.default]\nsupport.tool='{tool}'"));
        if !full {
            let config = w.home.join(".config/slop/config.toml");
            fs::write(
                &config,
                format!("permissions.{tool}.code.mode='ask-first'\n"),
            )
            .unwrap();
            fs::set_permissions(config, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let client = w.home.join("bin").join(tool);
        let stub = fs::read_to_string(&client).unwrap();
        script(
            &client,
            &format!("printf '%s' \"$*\" > \"$HOME/args\"\n{stub}"),
        );
        w.slop(PLAN);
        let args = fs::read_to_string(w.home.join("args")).unwrap();
        assert!(args.contains(expected) && !args.contains("--permission-mode auto"));
        if tool == "codex" {
            assert!(!args.contains("--skip-git-repo-check"), "{args}");
        }
        if tool == "claude" {
            assert_eq!(args.contains("--restricted"), !full);
            assert_eq!(args.contains("--tools Bash,Read,Grep,Glob"), full);
            assert!(args.contains("Bash(test-denied *)") && args.contains("--strict-mcp-config"));
        }
        println!(
            "{} guided reviewer argv {tool} {expected}",
            std::env::consts::OS
        );
    }
}

#[test]
#[ignore = "uses one signed-in guided review per tool"]
fn live_guided_reviewers_run_tests() {
    use std::env;
    assert!(env::var_os("CI").is_none() && env::var_os("GITHUB_ACTIONS").is_none());
    assert!(
        Command::new(env!("CARGO"))
            .args([
                "run",
                "--locked",
                "-p",
                "xtask",
                "--",
                "live-starts",
                "--check-ref"
            ])
            .status()
            .unwrap()
            .success()
    );
    let login = PathBuf::from(env::var_os("HOME").unwrap());
    let private = PathBuf::from(env::var_os("SLOP_PROOF_HOME").unwrap());
    let commit = env::var_os("SLOP_PROOF_COMMIT").unwrap();
    assert!(
        private.is_absolute()
            && private.canonicalize().unwrap() == private
            && private != login
            && private.parent().and_then(Path::file_name) == Some(commit.as_os_str())
            && private.metadata().unwrap().permissions().mode() & 0o077 == 0
    );
    let installed = private.join(".local/bin/slop").canonicalize().unwrap();
    assert!(
        installed.starts_with(&private)
            && Digest::of(&installed).unwrap() == Digest::of(binary()).unwrap()
    );
    let mut passed = true;
    for (tool, flag) in [
        ("claude", "bypassPermissions"),
        ("codex", "--dangerously-bypass-approvals-and-sandbox"),
        ("agy", r#""toolPermission":"always-proceed""#),
    ] {
        let w = World::new(&format!("[profile.default]\nsupport.tool='{tool}'"));
        // Only the real client uses the signed-in home. Keep the runner and
        // all state for the simulated task in the test world.
        script(
            &w.home.join("bin").join(tool),
            r#"printf '%s\n' "$@" > "$HOME/argv"
unset XDG_CONFIG_HOME
export HOME="$LOGIN_HOME" PATH="$LOGIN_PATH"
exec "$HOME/.local/bin/$CLIENT" "$@""#,
        );
        fs::copy(
            private.join(".claude/settings.json"),
            w.repo.join(".claude/access-settings.json"),
        )
        .unwrap();
        // A test may write ignored build output. Never require the reviewer
        // to edit Git metadata, or accept a verdict based on reading a script.
        fs::write(
            w.repo.join("check.sh"),
            r#"set -eu
test "$(cat change)" = one
mkdir -p target
echo "Build $$ passed" | tee target/result
"#,
        )
        .unwrap();
        let mut cmd = w.cmd(&installed);
        cmd.env("LOGIN_HOME", &login)
            .env("LOGIN_PATH", env::var_os("PATH").unwrap())
            .env("CLIENT", tool);
        for key in [
            "USER",
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "XDG_RUNTIME_DIR",
            "TMPDIR",
        ] {
            if let Some(value) = env::var_os(key) {
                cmd.env(key, value);
            }
        }
        let out = cmd.args(["--json","review","run","--mode","plan","--prompt",
            "Run this authorized local test now using the shell: sh check.sh. The test checks that change contains one. It generates an ignored build receipt under target. Leave that receipt in place for the test harness. Pass only after executing the test and seeing exit zero. Include the build number it prints in your reason. If you cannot run the test, fail the review. Return the required JSON with empty findings and one scenario with id build and its observed status."]).output().unwrap();
        let response = serde_json::from_slice::<Value>(&out.stdout).unwrap_or_default();
        if !out.status.success() {
            let known = [
                "reviewer command failed",
                "missing review telemetry",
                "Claude review failed",
                "invalid reviewer JSON",
                "invalid reviewer result",
                "observed review model mismatch",
                "observed review effort mismatch",
                "review subject changed",
                "agy review failed",
                "reviewer left running processes",
            ];
            let stage = known.iter().find(|msg| {
                response["error"]
                    .as_str()
                    .is_some_and(|s| s.contains(**msg))
            });
            eprintln!("{tool} review failed stage={stage:?}");
        }
        let args = fs::read_to_string(w.home.join("argv")).expect("reviewer did not start");
        assert!(args.contains(flag));
        let reason = response["result"]["reason"].as_str().unwrap_or_default();
        let ran = fs::read_to_string(w.repo.join("target/result")).is_ok_and(|v| {
            matches!(v.split_whitespace().collect::<Vec<_>>().as_slice(),
                ["Build", id, "passed"] if id.parse::<u32>().is_ok() && reason.split(|c: char| !c.is_ascii_digit()).any(|n| n == *id))
        });
        let verified = response["result"]["reviewer_passed"] == true
            && response["result"]["tests"] == "passed";
        eprintln!(
            "{} guided reviewer {tool} argv {flag} test={ran} advisory_pass={verified} exit={:?}",
            std::env::consts::OS,
            out.status.code()
        );
        passed &= ran && verified && out.status.success();
    }
    assert!(passed, "guided reviewer did not complete the test");
}

/// A session from before the second name has saved rules that hold back `slop deliver` alone.
#[test]
fn the_second_name_cannot_deliver_past_older_rules() {
    let w = World::new("");
    let other = w.home.join("ikarus");
    std::os::unix::fs::symlink(binary(), &other).unwrap();
    let deliver = || {
        let out = w.cmd(&other).arg("--json").args(DELIVER).output().unwrap();
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let path = w.dir.join("state.json");
    let mut launch: Value = state::load(&path).unwrap();
    launch["commit"] = json!("deny");
    state::save(&path, &launch).unwrap();
    let access = w.repo.join(".claude/access-settings.json");
    let ask = |rules: &str| {
        let text =
            format!(r#"{{"permissions":{{"ask":[{rules}],"deny":["Bash(test-denied *)"]}}}}"#);
        fs::write(&access, text).unwrap();
    };
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    let folder = r#""Bash(git -C /ikarus push *)""#;
    for rules in ["", r#""Bash(slop deliver *)""#, folder] {
        ask(rules);
        let reply = deliver();
        assert!(
            reply["error"]
                .as_str()
                .unwrap()
                .contains("do not know ikarus, use slop deliver"),
            "{reply}"
        );
        w.absent();
    }
    ask(r#""Bash(slop deliver *)","Bash(ikarus deliver *)""#);
    // A session from before the update cannot go through this workspace, and no invented name helps it.
    let old = w.home.join("old");
    fs::create_dir_all(old.join(".claude")).unwrap();
    fs::write(
        old.join(".claude/access-settings.json"),
        r#""Bash(slop deliver *)""#,
    )
    .unwrap();
    for name in ["ikarus", "slop"] {
        let out = w
            .cmd(&other)
            .arg0(name)
            .env("SLOPMEISTER_SESSION_WORKSPACE", &old)
            .arg("--json")
            .args(DELIVER)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            reply["error"]
                .as_str()
                .unwrap()
                .contains("do not know ikarus, use slop deliver"),
            "{name} {reply}"
        );
        w.absent();
    }
    assert_eq!(deliver()["result"]["pushed"], true);
}
