use serde_json::{Value, json};
use slop_core::api::{release::Digest, state};
use slop_spine::{lock::pin, profile::Resolved};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::OnceLock,
};
use tempfile::TempDir;

fn binary() -> &'static Path {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| {
        let output = Command::new(env!("CARGO"))
            .args(["build", "--locked", "-p", "slop", "--message-format=json"])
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
    fs::write(p, format!("#!/bin/sh\nset -eu\n{text}\n")).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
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
    _tmp: TempDir,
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
        let tmp = tempfile::tempdir().unwrap();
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
        w.git(&["config", "--global", "user.name", "Example"]);
        w.git(&[
            "config",
            "--global",
            "user.email",
            "example@example.invalid",
        ]);
        fs::write(w.repo.join(".gitignore"), "*-NOTES.md\n").unwrap();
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
                claude("claude-opus-5-5", json!({"passed":true,"score":8})),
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
        let resolved: Resolved =
            serde_json::from_value(w.slop(&["spine", "resolve", "--plot", "code"])).unwrap();
        let digest = pin(&w.dir, &resolved).unwrap();
        let policy = json!({
            "permissions":{"deny":["Bash(blocked)"],"ask":["Bash(confirm *)"]},
            "autoMode":{"soft_deny":["Keep checks local"]}
        })
        .to_string();
        let file = ".claude/access-settings.json";
        fs::create_dir(w.repo.join(".claude")).unwrap();
        fs::write(w.repo.join(file), &policy).unwrap();
        fs::set_permissions(w.repo.join(file), fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(w.repo.join(".git/info/exclude"), "/.claude/\n").unwrap();
        let launch = json!({"files":{file:[slop_core::api::hex::sha256(policy),420]},"worktree":w.repo,"task":"demo","environment":"local","run":"worker","release":release,"spine_digest":digest,"commit":"allow","shipping":"allow","roots":["AGENTS.md"],"baseline":baseline,"ship_target":{"branch":"feature","remote":w.remote}});
        state::save(&w.dir.join("state.json"), &launch).unwrap();
        fs::write(
            w.repo.join("demo-NOTES.md"),
            "# Demo\n## Plan\nShip one change\n",
        )
        .unwrap();
        fs::set_permissions(
            w.repo.join("demo-NOTES.md"),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        w
    }
    fn absent(&self) {
        assert_eq!(self.git(&["ls-remote", "origin", "refs/heads/feature"]), "");
    }
}
const DELIVER: &[&str] = &["deliver", "--push-only"];
const PLAN: &[&str] = &["review", "run", "--mode", "plan", "--prompt", "Check plan"];
const REPLACE: &[&str] = &["review", "replace", "--mode", "plan"];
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
    w.slop(PLAN);
    w.slop(&["candidate", "freeze"]);
    w.fails(DELIVER, "missing diff");
    w.slop(DIFF);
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
    let old = fs::read(&notes).unwrap();
    fs::write(&notes, "# Demo\n## Plan\nDifferent\n").unwrap();
    w.fails(DELIVER, "foreign plan");
    fs::write(&notes, old).unwrap();
    fs::write(w.home.join("blocked"), "").unwrap();
    w.fails(DELIVER, "workspace check failed");
    w.absent();
    fs::remove_file(w.home.join("blocked")).unwrap();
    let bytes = fs::read(&w.pinned).unwrap();
    script(&w.pinned, "exit 0");
    w.fails(DELIVER, "digest mismatch");
    w.absent();
    fs::write(&w.pinned, bytes).unwrap();
    let report = w.slop(DELIVER);
    assert_eq!(report["pushed"], true);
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
    w.slop(REPLACE);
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
fn disabled_review_and_candidate_drift() {
    let w = World::new("[profile.default.end_reviewer]\nenabled=false");
    w.slop(&["candidate", "freeze"]);
    w.fails(DIFF, "disabled");
    w.slop(&["spine", "gate"]);
    fs::write(w.repo.join("change"), "two").unwrap();
    w.fails(&["candidate", "status"], "changed");
    w.fails(DELIVER, "uncommitted");
    w.absent();
    w.git(&["restore", "change"]);
    assert_eq!(w.slop(DELIVER)["end_review"], "disabled");
}
mod checks;
mod signing;

#[test]
fn guided_claude_runs_bash_only_for_diff_and_rejects_an_unstaged_primary_edit() {
    let w = World::new("[profile.default]\nsupport.tool='claude'\nsecurity='high'");
    w.slop(&["candidate", "freeze"]);
    let tool = w.home.join("bin/claude");
    let reply = claude("claude-opus-5-5", json!({"passed":true}));
    script(
        &tool,
        &format!(
            r#"
grep -q 'Review read-only'
case " $* " in *' --tools Read,Grep,Glob '*) ;; *) exit 1 ;; esac
{reply}"#
        ),
    );
    for mode in ["plan", "security", "end"] {
        let mut args = DIFF.to_vec();
        args[3] = mode;
        w.slop(&args);
    }
    w.fails(&[DIFF, &["--read-dir", "."]].concat(), "read-dir");
    let monitor = w.home.join("monitor");
    script(&monitor, "touch \"$0-ran\"\nexit 1");
    script(
        &tool,
        &format!("cat >/dev/null\ngit config core.fsmonitor \"$HOME/monitor\"\n{reply}"),
    );
    w.fails(DIFF, "review subject changed");
    assert!(!w.home.join("monitor-ran").exists());
    script(
        &tool,
        &format!(
            r#"
grep -q 'Use Bash.*Ship one change'
test "$PWD" != "$HOME/work"
test "$(ls -ld . | cut -c1-10)" = drwx------
test "$SLOPMEISTER_SESSION_WORKSPACE" = /dev/null
bash -c 'grep -qx one change'
if test ! -f "$HOME/args"; then echo edit >> change; fi
printf '%s\n' "$@" > "$HOME/args"
{reply}"#
        ),
    );
    w.fails(DIFF, "review subject changed");
    w.slop(DIFF);
    let args = fs::read_to_string(w.home.join("args")).unwrap();
    assert!(args.contains("--tools\nBash,Read,Grep,Glob\n"));
    assert!(args.contains("Bash(blocked)") && args.contains("Bash(confirm *)"));
    assert_eq!(fs::read_to_string(w.repo.join("change")).unwrap(), "one");
}
