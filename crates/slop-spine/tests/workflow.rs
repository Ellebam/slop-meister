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
        for (tool, model) in [
            ("claude", "claude-opus-5-5"),
            ("codex", "gpt-6.2-sol"),
            ("agy", "gemini-4-neon-high"),
        ] {
            script(
                &w.home.join("bin").join(tool),
                &format!(
                    r#"cat >/dev/null
echo '{{"model":"{model}","effort":"high","passed":true,"score":8}}'"#
                ),
            );
        }
        let config = w.home.join(".config/slop");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("spine.toml"),format!("[plot.code]\nprofile='default'\ngate={{command=['test','-f','change'],timeout_s=10}}\n{profile}")).unwrap();
        fs::set_permissions(config.join("spine.toml"), fs::Permissions::from_mode(0o600)).unwrap();
        let resolved: Resolved =
            serde_json::from_value(w.slop(&["spine", "resolve", "--plot", "code"])).unwrap();
        let digest = pin(&w.dir, &resolved).unwrap();
        let launch = json!({"worktree":w.repo,"task":"demo","environment":"local","run":"worker","release":release,"spine_digest":digest,"commit":"allow","shipping":"allow","roots":["AGENTS.md"],"baseline":baseline,"ship_target":{"branch":"feature","remote":w.remote},"proof_runs":["proof"]});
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
fn review_replay_and_pickup_are_scoped() {
    let w = World::new("");
    assert_eq!(w.slop(PLAN)["round"], 1);
    assert_eq!(w.slop(PLAN)["round"], 1);
    w.slop(REPLACE);
    assert_eq!(w.slop(PLAN)["round"], 2);
    w.fails(REPLACE, "round limit");
    let mut args = REPLACE.to_vec();
    args.extend(["--board-answer", "37"]);
    w.fails(&args, "pickup-37");
    let mut receipt = json!({"number":37,"task":"demo","run":"other","environment":"local","mode":"plan","round":3,"at":1});
    let path = w.dir.join("pickup-37.json");
    state::save(&path, &receipt).unwrap();
    w.fails(&args, "foreign board");
    receipt["run"] = json!("worker");
    state::save(&path, &receipt).unwrap();
    w.slop(&args);
    assert_eq!(w.slop(PLAN)["round"], 3);
    w.fails(&args, "already used");
    assert_eq!(w.slop(&["spine", "timing", "--live"])[2]["round"], 3);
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
        r#"echo '{"model":"gpt-6.2-astra","effort":"xhigh","passed":true}'"#,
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
#[test]
fn generated_roles_agree_on_refusals_and_project_access() {
    for text in [
        include_str!("../../../dist/claude/CLAUDE.md"),
        include_str!("../../../dist/codex/AGENTS.md"),
        include_str!("../../../dist/orca/bots/lead/SOUL.md"),
        include_str!("../../../dist/orca/bots/dispatcher/SOUL.md"),
    ] {
        for rule in [
            "Code gates come first, then hard limits, direct operator orders and other rules, including delegation",
            "A project permission needs a direct order but does not change account security",
            "stop and give the exact manual step once",
            "Never retry it, delegate it or take it over",
            "request approval and wait",
            "Diagnose other errors, take the smallest safe fix and retry",
        ] {
            assert!(text.contains(rule), "{rule}");
        }
    }
}
mod checks;
mod signing;
