use super::*;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::{thread, time::Duration};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const SESSION: &str = "00000000-0000-0000-0000-000000000001";
const WATCH: &[&str] = &["watch", "--run", "bot:Demo"];

fn wait(mut predicate: impl FnMut() -> bool) {
    for _ in 0..240 {
        if predicate() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("worker timer did not reach expected state");
}
fn ago(minutes: i64) -> OffsetDateTime {
    OffsetDateTime::now_utc() - time::Duration::minutes(minutes)
}
fn ms(minutes: i64) -> String {
    (ago(minutes).unix_timestamp_nanos() / 1_000_000).to_string()
}
fn iso(minutes: i64) -> String {
    ago(minutes)
        .replace_nanosecond(0)
        .unwrap()
        .format(&Rfc3339)
        .unwrap()
}

struct Timer<'a> {
    world: &'a World,
    bot: PathBuf,
    folder: PathBuf,
    work: PathBuf,
    record: Value,
}
impl<'a> Timer<'a> {
    fn new(world: &'a World) -> Self {
        let home = &world.home;
        let bot = home.join(".orca/bots/demo");
        write_file(&bot.join("bot.json"), r#"{"id":"demo"}"#, 0o600);
        let work = home.join("demo");
        private_dir(&work);
        let binary = home.join("slop");
        if fs::copy(SLOP, &binary).unwrap() > 128 * 1024 * 1024 {
            assert!(
                world
                    .command("strip")
                    .arg("-S")
                    .arg(&binary)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        release(home, &fs::read(binary).unwrap(), true);
        let agent = json!({"agentType":"codex","orcaSessionId":SESSION,"hasLivePty":true,"state":"working","agentWait":null});
        let record = json!({"truncated":false,"worktrees":[{"path":work,"agents":[agent]}]});
        Self {
            world,
            folder: bot.join(".slopmeister-tmp/worker-watch"),
            bot,
            work,
            record,
        }
    }
    fn worker(&self, args: &[&str]) -> Value {
        let mut cmd = self.world.slop(&["worker"]);
        let home = &self.world.home;
        cmd.current_dir(&self.bot)
            .args(args)
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .env("TEST_WORKERS", self.record.to_string())
            .env(
                "PATH",
                format!(
                    "{}/fake-bin:{}",
                    home.display(),
                    std::env::var("PATH").unwrap()
                ),
            );
        result(&mut cmd, 0)
    }
    fn arm(&self, nudge: &str) -> Value {
        self.worker(
            &[
                WATCH,
                &[
                    "--member",
                    "local",
                    self.work.to_str().unwrap(),
                    SESSION,
                    nudge,
                ],
            ]
            .concat(),
        )
    }
    fn stop(&self) {
        assert_eq!(self.worker(WATCH)["active"], 0);
        let file = fs::File::open(self.folder.join("timer-chat")).unwrap();
        wait(|| file.try_lock().is_ok());
    }
    fn activity(&self) -> Value {
        let path = self.work.to_str().unwrap();
        self.worker(&["activity", path])[path].clone()
    }
    fn due(&self) -> Value {
        let path = self.folder.join("due.json");
        wait(|| path.exists());
        load(&path).unwrap()
    }
}

#[test]
fn installed_timer_board_and_harvest() {
    let w = World::new();
    let mut timer = Timer::new(&w);
    let home = &w.home;
    for (reason, waiting) in [("review", true), ("none", false)] {
        fs::write(
            timer.work.join("demo-NOTES.md"),
            format!("Context recovery owner: host:local\n- Waiting on: {reason}\n"),
        )
        .unwrap();
        assert_eq!(timer.activity()["waiting"], waiting);
    }
    let dir = home.join("state/slopmeister/board");
    private_dir(&dir);
    let listener = UnixListener::bind(dir.join("agent.sock")).unwrap();
    let peer = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&socket).read_line(&mut line).unwrap();
        writeln!(
            socket,
            "{}",
            json!({"number":20,"url":"https://example.invalid"})
        )
        .unwrap();
        serde_json::from_str::<Value>(&line).unwrap()
    });
    assert_eq!(timer.arm(&ms(16)), json!({"watch":"armed","active":1}));
    let due = timer.due();
    assert_eq!(peer.join().unwrap()["run"], "bot:Demo");
    assert_eq!(due["workers"][0]["review"], "escalate");
    assert_eq!(due["workers"][0]["board"]["number"], 20);
    let calls = || fs::read(home.join("calls")).unwrap();
    let before = calls();
    assert_eq!(
        timer.worker(&["watch-ensure"]),
        json!({"watch":"alive","active":1})
    );
    assert_eq!(before, calls());
    timer.stop();
    assert!(!timer.folder.join("due.json").exists());

    // A missing workspace alone cannot distinguish harvest from an unavailable host.
    timer.record["worktrees"] = json!([]);
    fs::rename(&timer.work, home.join("retired")).unwrap();
    let stalls = timer.folder.join("stalls.json");
    let before = fs::read(&stalls).unwrap();
    timer.arm("0");
    wait(|| fs::read(&stalls).unwrap() != before);
    let roster = || load::<Value>(&timer.folder.join("roster.json")).unwrap()["workers"].clone();
    assert_ne!(roster(), json!([]));
    let state = home.join(".local/state/slop");
    private_dir(&state.join("launch-refs"));
    save(
        &state.join("launch-index.json"),
        &json!({"version":1,"refs":{}}),
    )
    .unwrap();
    assert_eq!(timer.activity(), json!({"retired":true}));
    timer.arm("1");
    wait(|| roster() == json!([]));
    timer.stop();
}
#[path = "watch/ci.rs"]
mod ci;

#[test]
fn timer_accepts_only_the_verified_new_home_chat() {
    let w = World::new();
    let t = Timer::new(&w);
    private_dir(&t.folder);
    let path = t.folder.join("roster.json");
    let roster = json!({"owner":{"workspace":t.bot,"run":"bot:Demo","handle":"old"},"workers":[]});
    save(&path, &roster).unwrap();
    t.worker(&["timer"]);
    let refreshed: Value = load(&path).unwrap();
    assert_eq!(refreshed["owner"]["handle"], "chat");
    let stale = result(
        w.slop(&["worker", "timer"])
            .current_dir(&t.bot)
            .env("ORCA_AGENT_SESSION_ID", "old"),
        1,
    );
    assert!(
        stale["error"].as_str().unwrap().contains("owner"),
        "{stale}"
    );
    assert_eq!(load::<Value>(&path).unwrap(), refreshed);
    let mut foreign = roster;
    foreign["owner"]["run"] = json!("bot:Other");
    save(&path, &foreign).unwrap();
    result(
        w.slop(&["worker", "timer"])
            .current_dir(&t.bot)
            .env("ORCA_AGENT_SESSION_ID", "chat"),
        1,
    );
    assert_eq!(load::<Value>(&path).unwrap(), foreign);

    // The timer inherits the saved bot. An explicit watch can name a different one.
    foreign["owner"]["handle"] = json!("chat");
    save(&path, &foreign).unwrap();
    let refused = result(
        w.slop(&["worker"])
            .args(WATCH)
            .current_dir(&t.bot)
            .env("ORCA_AGENT_SESSION_ID", "chat"),
        1,
    );
    assert_eq!(refused["error"], "different watch owner");
    assert_eq!(load::<Value>(&path).unwrap(), foreign);
}
