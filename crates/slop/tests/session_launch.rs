mod session_common;
use serde_json::{Value, json};
use session_common::*;
use slop_core::api::hex::sha256;
use slop_testkit::api::{run_with_input, text_for};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
};

#[path = "session_launch/claims.rs"]
mod claims;
#[path = "session_launch/clients.rs"]
mod clients;
#[path = "session_launch/gates.rs"]
mod gates;
/// An OpenCode whose every session holds the kickoff.
const OPENCODE: &str = r#"#!/bin/sh
case "$1 $2" in
'--help ') echo '  --standalone' ;;
'session export') exec node -e '
const {readFileSync} = require("node:fs"), {basename} = require("node:path"), directory = process.cwd()
const text = readFileSync(process.env.PLOT_SESSION_STATE_DIR+"/"+basename(directory)+".md","utf8").trimEnd()
console.log(JSON.stringify({info:{id:process.argv[1],location:{directory}},messages:[
  {type:"user",text},{type:"assistant",time:{created:1,completed:2},model:{providerID:"p",id:"m"}}]}))' "$3" ;;
esac
"#;
/// A program whose OpenCode start does not take the options of today, as soon as the file is there.
const OLDER: &str = r#"[ -e "$HOME/older" ] && [ "$*" = "opencode start --help" ] && { echo "  --restore"; exit; }"#;

/// Makes a program with this line in it the installed one.
fn installed(home: &Path, line: &str) {
    fs::remove_file(home.join(".local/share/slop/current")).unwrap();
    let program = format!("#!/bin/sh\n{line}\nexec \"$TEST_SLOP\" \"$@\"\n");
    release(home, program.as_bytes(), true);
}

#[path = "session_launch/live.rs"]
mod live;
#[path = "session_launch/notes.rs"]
mod notes;
#[path = "session_launch/older.rs"]
mod older;
#[path = "session_launch/recovery.rs"]
mod recovery;
#[path = "session_launch/shipping.rs"]
mod shipping;
#[path = "session_launch/signing.rs"]
mod signing;
#[path = "session_launch/stopped.rs"]
mod stopped;
#[path = "session_launch/tiers.rs"]
mod tiers;
#[path = "session_launch/transfer.rs"]
mod transfer;

const SLOP: &str = env!("CARGO_BIN_EXE_slop");
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const PLOT: &str = include_str!("../../../assets/plots/slopmeister/plot.toml");

fn text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}
fn read(path: impl AsRef<Path>) -> Value {
    serde_json::from_str(&text(path)).unwrap()
}
fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}
fn put(p: impl AsRef<Path>, s: impl AsRef<[u8]>) {
    write_file(p.as_ref(), s, 0o600);
}
fn executable(p: impl AsRef<Path>, s: impl AsRef<[u8]>) {
    write_file(p.as_ref(), s, 0o700);
}
/// A base whose next two ports are free. Each call in this process gets its own pair.
fn free_ports() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    // Linux and macOS assign no port below 32768 by themselves, so a free pair stays free.
    let free = |port: u32| {
        ["0.0.0.0", "127.0.0.1", "::", "::1"].iter().all(|ip| {
            !std::net::TcpListener::bind((*ip, port as u16))
                .is_err_and(|e| e.kind() == std::io::ErrorKind::AddrInUse)
        })
    };
    (0..5000)
        .map(|_| {
            let n = std::process::id() * 16 + NEXT.fetch_add(1, Ordering::Relaxed);
            20100 + n % 5000 * 2
        })
        .find(|base| free(base + 1) && free(base + 2))
        .unwrap()
}
struct World {
    _sandbox: slop_testkit::api::Sandbox,
    root: PathBuf,
    home: PathBuf,
    tools: PathBuf,
    repo: PathBuf,
    ws: PathBuf,
    state: PathBuf,
    env: BTreeMap<&'static str, String>,
    kickoff: &'static str,
}

impl World {
    fn new(name: &str) -> Self {
        let sandbox = slop_testkit::api::Sandbox::new(Path::new("/usr/bin/false")).unwrap();
        let root = sandbox.home().canonicalize().unwrap();
        let home = root.join("home");
        let tools = root.join("tools");
        let repo = root.join("repo");
        let ws = repo.join(".worktrees").join(name);
        let state = root.join("state");
        for name in ["vault", "claude", "codex"] {
            private_dir(&root.join(name));
        }
        executable(home.join(".local/bin/codex"), "#!/bin/sh\nexit 0\n");
        executable(
            tools.join("claude"),
            "#!/bin/sh\n[ \"$1\" = agents ] && echo '[]'\nexit 0\n",
        );
        executable(tools.join("pgrep"), "#!/bin/sh\nexit 1\n");
        for name in ["gh", "glab", "az", "rclone", "tailscale", "ssh"] {
            symlink("/usr/bin/false", tools.join(name)).unwrap();
        }
        executable(
            tools.join("lsof"),
            r#"#!/bin/sh
if test -f "$PLOT_SESSION_STATE_DIR/live" -o -n "$TEST_AGENT_LEFT" && test -z "$TEST_CWD_ELSEWHERE" && ! grep -qs idle "$PLOT_SESSION_STATE_DIR/live"; then
    pid=$(cat "$PLOT_SESSION_STATE_DIR/window" 2>/dev/null || echo "$TEST_PID")
    printf 'p%s\nc%s\nn%s\n' "$pid" "${TEST_TOOL:-codex}" "$TEST_WS"
fi
# A second worker is there for as many looks as this file has lines.
if test -s "$HOME/second"; then
    printf 'p1\nc%s\nn%s\n' "${TEST_TOOL:-codex}" "$TEST_WS"
    tail -n +2 "$HOME/second" >"$HOME/second.new"
    mv "$HOME/second.new" "$HOME/second"
fi
exit 0
"#,
        );
        executable(
            tools.join("orca"),
            "#!/bin/sh\nexec node \"$TEST_ORCA\" \"$@\"\n",
        );
        let mut env = BTreeMap::new();
        for (k, v) in [
            ("HOME", &home),
            ("TEST_WS", &ws),
            ("PLOT_SESSION_STATE_DIR", &state),
            ("CODEX_HOME", &root.join("codex")),
            ("CLAUDE_CONFIG_DIR", &root.join("claude")),
            ("PLOT_SESSION_ROOT", &root.join("sessions")),
            ("PLOT_SESSION_ORCA", &tools.join("orca")),
            ("SLOPMEISTER_VAULT", &root.join("vault")),
            (
                "TEST_ORCA",
                &Path::new(ROOT).join("fixtures/session/launch.cjs"),
            ),
            ("XDG_STATE_HOME", &root.join("xdg")),
        ] {
            env.insert(k, path(v).to_owned());
        }
        let paths = std::env::join_paths(
            [home.join(".local/bin"), tools.clone()]
                .into_iter()
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        env.insert("PATH", paths.into_string().unwrap());
        env.insert("TEST_PID", std::process::id().to_string());
        env.insert("TEST_SLOP", SLOP.into());
        env.insert("GIT_CONFIG_NOSYSTEM", "1".into());
        env.insert("LANG", "C".into());
        put(
            home.join(".gitconfig"),
            "[user]\nname=Test\nemail=test@example.test\n",
        );
        release(&home, b"#!/bin/sh\nexec \"$TEST_SLOP\" \"$@\"\n", true);
        let t = Self {
            _sandbox: sandbox,
            root,
            home,
            tools,
            repo,
            ws,
            state,
            env,
            kickoff: "Mode: freeform\n\nCheck it.",
        };
        t.target("repo");
        t
    }
    fn cmd(&self, cwd: &Path, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.env_clear().envs(&self.env).current_dir(cwd);
        cmd
    }
    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let out = self.cmd(cwd, "git").args(args).output().unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }
    fn target(&self, name: &str) -> PathBuf {
        let repo = self.root.join(name);
        private_dir(&repo);
        self.git(&repo, &["init", "-b", "main"]);
        self.git(&repo, &["commit", "--allow-empty", "-m", "init"]);
        repo
    }
    fn origin(&self, repo: &Path) -> PathBuf {
        let remote = repo.with_extension("git");
        self.git(repo, &["clone", "-q", "--bare", ".", path(&remote)]);
        self.git(repo, &["remote", "add", "origin", path(&remote)]);
        remote
    }
    fn reply(&self, cwd: &Path, args: &[&str]) -> Value {
        let out = run_with_input(
            self.cmd(cwd, SLOP).arg("--json").args(args),
            text_for(args, self.kickoff),
        );
        let v: Value =
            serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{args:?} {out:?}"));
        assert_eq!(v["ok"], out.status.success(), "{args:?} {v}");
        v
    }
    fn ok(&self, cwd: &Path, args: &[&str]) -> Value {
        let v = self.reply(cwd, args);
        assert_eq!(v["ok"], true, "{args:?} {v}");
        v["result"].clone()
    }
    fn error(&self, cwd: &Path, args: &[&str], error: &str) -> Value {
        let v = self.reply(cwd, args);
        assert!(
            v["ok"] == false && v["error"].as_str().is_some_and(|s| s.contains(error)),
            "{args:?} {v}"
        );
        v
    }
    /// The text waits on stdin before the command starts, because the command looks only once.
    fn refuses_text(&self, args: &[&str], error: &str) {
        let (stdin, mut text) = std::io::pipe().unwrap();
        text.write_all(b"Orders that would be lost.\n").unwrap();
        let mut cmd = self.cmd(&self.home, SLOP);
        let out = cmd.arg("--json").args(args).stdin(stdin).output().unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            v["ok"] == false && v["error"].as_str().is_some_and(|s| s.contains(error)),
            "{args:?} {v}"
        );
    }
    fn launch(&self, args: &[&str]) -> Value {
        self.reply(
            &self.home,
            &[
                &[
                    "launch",
                    path(&self.repo),
                    "slopmeister",
                    self.ws.file_name().unwrap().to_str().unwrap(),
                    "--confirm-timeout",
                    "3",
                ][..],
                args,
            ]
            .concat(),
        )
    }
    fn config(&self, ws: &Path) -> PathBuf {
        PathBuf::from(self.git(ws, &["rev-parse", "--absolute-git-dir"])).join("slopmeister-config")
    }
}

/// Launches as an older program did, which did not look for workspaces with the same name.
fn unseen<T>(home: &Path, launch: impl FnOnce() -> T) -> T {
    let state = home.join(".local/state/slop");
    let rows = ["launch-refs", "launch"].map(|name| (state.join(name), home.join(name)));
    for (dir, aside) in &rows {
        fs::rename(dir, aside).unwrap();
    }
    let result = launch();
    for (dir, aside) in &rows {
        for entry in aside.read_dir().unwrap() {
            let entry = entry.unwrap();
            fs::rename(entry.path(), dir.join(entry.file_name())).unwrap();
        }
        fs::remove_dir(aside).unwrap();
    }
    result
}

fn manager(t: &mut World) -> (PathBuf, slop_core::api::lock::Lock) {
    let bot = t.home.join(".orca/bots/sample");
    put(bot.join("bot.json"), r#"{"id":"sample-id"}"#);
    let watch = bot.join(".slopmeister-tmp/worker-watch");
    private_dir(&watch);
    let lock = slop_core::api::lock::Lock::acquire(&watch.join("timer-chat")).unwrap();
    t.env.insert("ORCA_AGENT_SESSION_ID", "chat".into());
    (bot, lock)
}

#[test]
fn launch_waits_for_another_render() {
    let t = World::new("slopmeister-render");
    let args = ["--tool", "codex", "--model", "fixture-model", "--preflight"];
    let first = t.launch(&args);
    assert_eq!(first["ok"], true, "{first}");
    let file = t.home.join(".local/share/slop/dist/render.lock");
    let guard = slop_core::api::lock::Lock::acquire(&file).unwrap();
    std::thread::scope(|s| {
        let second = s.spawn(|| t.launch(&args));
        std::thread::sleep(std::time::Duration::from_secs(1));
        drop(guard);
        let second = second.join().unwrap();
        assert_eq!(second["ok"], true, "{second}");
    });
}

#[test]
fn only_claude_workers_omit_unused_tools() {
    let mut t = World::new("slopmeister-tools");
    t.env.insert("TEST_TOOL", "claude".into());
    private_dir(&t.root.join("claude/projects"));
    let reply = t.launch(&["--tool", "claude", "--model", "fixture-model"]);
    assert_eq!(reply["ok"], true, "{reply}");

    let paths = slop_core::api::paths::Paths::new(&t.home).unwrap();
    let digest = slop_core::api::release::Digest::try_from("0".repeat(64)).unwrap();
    let dist = slop_setup::api::workspace_tree(&paths, &digest).unwrap();
    for (file, worker) in [
        (dist.join("claude/settings.json"), false),
        (dist.join("claude/bots/bot-settings.json.tmpl"), false),
        (t.ws.join(".claude/access-settings.json"), true),
    ] {
        let settings = read(&file);
        let deny = settings["permissions"]["deny"].as_array().unwrap();
        for tool in ["ListAgents", "ReadNotifications", "ReportFindings"] {
            assert_eq!(deny.contains(&json!(tool)), worker, "{file:?} {tool}");
        }
        assert!(!deny.contains(&json!("ScheduleWakeup")), "{file:?}");
    }
}
