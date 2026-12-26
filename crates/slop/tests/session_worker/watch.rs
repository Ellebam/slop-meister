use super::*;
use std::os::unix::net::UnixListener;
use std::{thread, time::Duration};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const SESSION: &str = "00000000-0000-0000-0000-000000000001";
const WATCH: &[&str] = &["watch", "--run", "bot:Demo"];

// A red run names the wait that ended.
#[track_caller]
fn wait(mut predicate: impl FnMut() -> bool) {
    for _ in 0..1200 {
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

fn old_notes(work: &Path, text: &str) {
    let name = work.file_name().unwrap().to_str().unwrap();
    let path = work.join(format!("{name}-NOTES.md"));
    fs::write(&path, text).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(3 * 60 * 60))
        .unwrap();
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
        // The real lsof reads every process of the host, which takes seconds on a busy one.
        write_file(&home.join("fake-bin/lsof"), "#!/bin/sh\n", 0o700);
        // macOS checks new program files one at a time on first start. Start the copies in turn, so that no test waits behind several.
        static FIRST_START: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let turn = FIRST_START.lock().unwrap_or_else(|e| e.into_inner());
        let installed = home.join(".local/share/slop/current/slop");
        let first = world
            .command(installed.to_str().unwrap())
            .arg("--version")
            .status();
        drop(turn);
        assert!(first.unwrap().success());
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
fn installed_timer_wakes_without_the_board_and_harvests() {
    let w = World::new();
    let mut timer = Timer::new(&w);
    let home = &w.home;
    let cfg = home.join(".config/slop");
    private_dir(&cfg);
    write_file(&cfg.join("host"), "mybox\n", 0o600);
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
    listener.set_nonblocking(true).unwrap();
    assert_eq!(timer.arm(&ms(16)), json!({"watch":"armed","active":1}));
    let due = timer.due();
    // A worker that stands still past the second limit wakes its manager. The board stays empty.
    assert_eq!(due["workers"][0]["review"], "still-stalled");
    wait(|| {
        load::<Value>(&timer.folder.join("stalls.json"))
            .is_ok_and(|v| v["workers"][0]["stall"][3] == 2)
    });
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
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
    assert_eq!(timer.activity(), json!({"retired":true}));
    timer.arm("1");
    wait(|| roster() == json!([]));
    timer.stop();
}
#[path = "watch/ci.rs"]
mod ci;
#[path = "watch/merged.rs"]
mod merged;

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

#[test]
fn running_local_command_prevents_stall_wake_until_limit() {
    let w = World::new();
    let timer = Timer::new(&w);
    let home = &w.home;
    let bin = home.join("fake-bin");
    fs::create_dir_all(&bin).unwrap();
    let ps_state = home.join("ps-state");
    let ps_args = home.join("ps-args");
    write_file(&ps_args, "", 0o600);
    // Spawn a real idle process only so `signature_if_present` sees a live PID.
    let mut sleeper = Command::new("sleep").arg("60").spawn().unwrap();
    let pid = sleeper.id();
    let ws = timer.work.to_str().unwrap();
    write_file(
        &bin.join("lsof"),
        format!("#!/bin/sh\nprintf 'p{pid}\\ncagy\\nn{ws}\\n'\n"),
        0o700,
    );
    let real_ps = std::env::var_os("PATH")
        .and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join("ps"))
                .find(|c| c.is_file())
        })
        .expect("ps binary on PATH");
    write_file(
        &bin.join("ps"),
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"-axo\" ]; then cat \"{}\"; exit 0; fi\nif [ \"$1 $2\" = \"-ww -o\" ]; then cat \"{}\"; exit 0; fi\nexec \"{}\" \"$@\"\n",
            ps_state.display(),
            ps_args.display(),
            real_ps.display()
        ),
        0o700,
    );
    // 1. Running local command with growing CPU time past 20 minutes: visible in status, suppresses stall wake.
    write_file(
        &ps_state,
        format!(
            "  {pid} 1 Sl 01:00:00 00:01:00 agy\n  999001 {pid} S 10:00 00:00:01 /bin/bash\n  999002 999001 S 10:00 00:00:30 cargo\n"
        ),
        0o600,
    );
    let status = timer.worker(&["status", "--environment", "local"]);
    assert_eq!(
        status["workers"][0]["runningCommand"],
        json!({"name":"cargo","ageMinutes":10,"ageSeconds":600,"cpuMs":31000})
    );
    assert_eq!(timer.arm(&ms(16)), json!({"watch":"armed","active":1}));
    let stalls = timer.folder.join("stalls.json");
    wait(|| stalls.exists());
    assert!(!timer.folder.join("due.json").exists());

    // Long gate past 20 minutes still burning CPU stays quiet (no wake).
    let before_long = fs::read(&stalls).unwrap();
    write_file(
        &ps_state,
        format!(
            "  {pid} 1 Sl 01:00:00 00:01:00 agy\n  999001 {pid} S 25:00 00:00:02 /bin/bash\n  999002 999001 S 25:00 00:05:00 cargo\n"
        ),
        0o600,
    );
    let status_long = timer.worker(&["status", "--environment", "local"]);
    assert_eq!(
        status_long["workers"][0]["runningCommand"],
        json!({"name":"cargo","ageMinutes":25,"ageSeconds":1500,"cpuMs":302000})
    );
    timer.arm(&ms(17));
    wait(|| fs::read(&stalls).unwrap() != before_long);
    assert!(!timer.folder.join("due.json").exists());

    // The long command ends and the next check falls into the gap before the next command.
    let agent = format!("  {pid} 1 Sl 01:00:00 00:01:00 agy\n");
    let before_gap = fs::read(&stalls).unwrap();
    write_file(&ps_state, &agent, 0o600);
    timer.arm(&ms(18));
    wait(|| fs::read(&stalls).unwrap() != before_gap);
    assert!(!timer.folder.join("due.json").exists());

    // A build watch of 25 minutes uses almost no CPU time and is not hung.
    timer.stop();
    fs::remove_file(&stalls).unwrap();
    write_file(
        &ps_state,
        format!(
            "{agent}  999001 {pid} S 25:00 00:00:00 /bin/bash\n  999002 999001 S 25:00 00:00:00 gh\n"
        ),
        0o600,
    );
    write_file(&ps_args, "  999002 gh pr checks 7 --watch\n", 0o600);
    timer.arm(&ms(17));
    wait(|| stalls.exists());
    assert!(!timer.folder.join("due.json").exists());

    // 2. Hung command at 25 minutes with 0ms total CPU wakes and reports command name and age.
    write_file(
        &ps_state,
        format!(
            "  {pid} 1 Sl 01:00:00 00:01:00 agy\n  999001 {pid} S 25:00 00:00:00 /bin/bash\n  999002 999001 S 25:00 00:00:00 sleep\n"
        ),
        0o600,
    );
    write_file(&ps_args, "  999002 sleep 1500\n", 0o600);
    let status2 = timer.worker(&["status", "--environment", "local"]);
    assert_eq!(
        status2["workers"][0]["runningCommand"],
        json!({"name":"sleep","ageMinutes":25,"ageSeconds":1500,"cpuMs":0})
    );
    // Reset saved cmd_cpu by clearing the stall first, then re-arm with past nudge to observe immediate 0-CPU stall.
    timer.stop();
    fs::remove_file(&stalls).unwrap();
    timer.arm(&ms(17));
    let due = timer.due();
    assert_eq!(due["workers"][0]["review"], "still-stalled");
    assert_eq!(
        due["workers"][0]["runningCommand"],
        json!({"name":"sleep","ageMinutes":25,"ageSeconds":1500,"cpuMs":0})
    );
    let calls = fs::read_to_string(home.join("calls")).unwrap();
    assert!(
        calls.contains("demo: second wake, runs `sleep` for 25 minutes."),
        "{calls}"
    );
    timer.stop();
    let _ = sleeper.kill();
    let _ = sleeper.wait();
}

#[test]
fn waiting_notes_and_manager_rearm_prevent_false_wakes() {
    let w = World::new();
    let mut timer = Timer::new(&w);
    // 1. Working worker with recorded `Waiting on:` in notes wakes nobody.
    fs::write(
        timer.work.join("demo-NOTES.md"),
        "Context recovery owner: host:local\n- Waiting on: rate-limit timer\n",
    )
    .unwrap();
    assert_eq!(timer.arm(&ms(16)), json!({"watch":"armed","active":1}));
    let stalls = timer.folder.join("stalls.json");
    wait(|| stalls.exists());
    assert!(!timer.folder.join("due.json").exists());
    timer.stop();

    // A wait whose time has passed wakes the manager once with the line, also after a new arming.
    old_notes(&timer.work, "- Waiting on: build of the pull request\n");
    timer.arm("0");
    let item = timer.due()["workers"][0].clone();
    assert_eq!(item["review"], "wait-over");
    assert_eq!(item["waitingOn"], "build of the pull request");
    let sent = || load::<Value>(&stalls).is_ok_and(|v| v["workers"][0]["wait"]["sent"] == true);
    wait(sent);
    // A manager arms again at each turn. That must not take back a wake that is still on its way.
    timer.arm("0");
    assert_eq!(timer.due()["workers"][0]["review"], "wait-over");
    timer.stop();
    let before = fs::read(&stalls).unwrap();
    timer.arm("0");
    wait(|| fs::read(&stalls).unwrap() != before);
    assert!(sent());
    assert!(!timer.folder.join("due.json").exists());
    timer.stop();

    // 2. Done worker without `Waiting on:` wakes the manager (`nudge`);
    //    manager re-arming with `0` clears the stall notice and `due.json` .
    let notes = timer.work.join("demo-NOTES.md");
    fs::write(&notes, "Context recovery owner: host:local\n").unwrap();
    fs::File::options()
        .write(true)
        .open(&notes)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(25 * 60))
        .unwrap();
    let done_at = ago(25).unix_timestamp_nanos() / 1_000_000;
    timer.record["worktrees"][0]["agents"][0] = json!({
        "agentType": "codex",
        "orcaSessionId": SESSION,
        "hasLivePty": true,
        "state": "done",
        "agentWait": null,
        "stateStartedAt": done_at,
        "lastAssistantMessage": "Ready for review."
    });
    fs::remove_file(&stalls).unwrap();
    // Even with a past nudge timestamp, a done turn wakes the manager first (`nudge`).
    assert_eq!(timer.arm(&ms(16)), json!({"watch":"armed","active":1}));
    let due = timer.due();
    assert_eq!(due["workers"][0]["review"], "nudge");

    // Manager checks worker live and re-arms with `0`: clears `due.json` and resets stall notices to 0.
    assert_eq!(timer.arm("0"), json!({"watch":"armed","active":1}));
    assert!(!timer.folder.join("due.json").exists());
    let saved: Value = load(&stalls).unwrap();
    assert_eq!(saved["workers"][0]["stall"][3], 0, "{saved}");

    // Corrupt or newer-format stalls.json must not make re-arming refuse.
    write_file(&stalls, "{not-valid-json", 0o600);
    assert_eq!(timer.arm("0"), json!({"watch":"armed","active":1}));
    save(
        &stalls,
        &json!({"workers":[{"host":"local","workspace":timer.work,"session":SESSION,
            "stall":[0,0,null,1,1,true,0,0,false,0,1,null,null,null,false,0,null,{"head":"","runs":{}},0,null,"future-field"]}]}),
    )
    .unwrap();
    assert_eq!(timer.arm("0"), json!({"watch":"armed","active":1}));
    timer.stop();

    // 3. A done worker that never wrote notes wakes the manager too.
    fs::remove_file(&notes).unwrap();
    fs::remove_file(&stalls).unwrap();
    timer.arm("0");
    assert_eq!(timer.due()["workers"][0]["review"], "nudge");
    timer.stop();
}

#[test]
fn dated_waits_keep_faults_and_approvals_visible_in_status() {
    let w = World::new();
    let mut timer = Timer::new(&w);
    let future = ago(-3 * 24 * 60).date();
    for time in ["12:00 UTC".to_owned(), format!("{future} 12:00 UTC")] {
        fs::write(
            timer.work.join("demo-NOTES.md"),
            format!("Waiting on: build, look again {time}\n"),
        )
        .unwrap();
        assert_eq!(timer.activity()["waiting"], true);
        for (state, wait) in [
            ("error", Value::Null),
            ("waiting", json!({"kind":"approval"})),
        ] {
            let agent = &mut timer.record["worktrees"][0]["agents"][0];
            agent["state"] = state.into();
            agent["agentWait"] = wait.clone();
            let status = timer.worker(&["status"]);
            let row = &status["workers"][0];
            assert_eq!(row["state"], state);
            assert_eq!(row["wait"], wait["kind"]);
        }
    }
}

#[test]
fn an_ended_sign_in_wakes_once_for_each_host() {
    let w = World::new();
    let mut timer = Timer::new(&w);
    let ids = [1, 2].map(|n| format!("00000000-0000-0000-0000-{n:012}"));
    let works = ["one", "two"].map(|name| w.home.join(name));
    let mut trees = vec![];
    let mut args: Vec<String> = WATCH.iter().map(|s| s.to_string()).collect();
    for (work, id) in works.iter().zip(&ids) {
        private_dir(work);
        identity(work, "claude", id);
        let agent = json!({"agentType":"claude","orcaSessionId":id,"hasLivePty":true,"state":"done","agentWait":null,"lastAssistantMessage":"text","stateStartedAt":ago(1).unix_timestamp() * 1000});
        trees.push(json!({"path":work,"agents":[agent]}));
        args.extend(["--member", "local", work.to_str().unwrap(), id, "0"].map(String::from));
    }
    // Each worker below triggers its own sign-in wake, regardless of the waiting line.
    let later = ago(-60);
    let clock = format!("{:02}:{:02} UTC", later.hour(), later.minute());
    let future = ago(-3 * 24 * 60).date();
    for (name, time) in [("one", format!("{future} {clock}")), ("two", clock)] {
        fs::write(
            w.home.join(name).join(format!("{name}-NOTES.md")),
            format!("Waiting on: build, look again {time}\n"),
        )
        .unwrap();
    }
    timer.record["worktrees"] = json!(trees);
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    // Each row is a minute newer than the one before it.
    let clock = std::cell::Cell::new(90);
    let write = |n: usize, rows: &[&str]| {
        let log = w
            .home
            .join(format!(".claude/projects/demo/{}.jsonl", ids[n]));
        let mut text = fs::read_to_string(&log).unwrap_or_default();
        for kind in rows {
            clock.set(clock.get() - 1);
            let mut row = json!({"type":"assistant","cwd":works[n],"sessionId":ids[n],"timestamp":iso(clock.get()),"message":{"model":"<synthetic>","content":[{"type":"text","text":"Login expired. Please run /login"}]}});
            match *kind {
                "answer" => row["message"]["model"] = "sample".into(),
                "command" => {}
                error => {
                    row["isApiErrorMessage"] = true.into();
                    row["isSidechain"] = (error == "sidechain").into();
                    let auth = matches!(error, "sidechain" | "signed-out");
                    row["error"] = if auth { "authentication_failed" } else { error }.into();
                }
            }
            text.push_str(&format!("{row}\n"));
        }
        write_file(&log, text, 0o600);
    };
    let stalls = timer.folder.join("stalls.json");
    // Runs one whole check. The check drops the mark when it saves its state.
    let wakes = || {
        let mut state: Value = load(&stalls).unwrap();
        state["mark"] = true.into();
        save(&stalls, &state).unwrap();
        let path = timer.folder.join("roster.json");
        let mut roster: Value = load(&path).unwrap();
        let next = roster["workers"][0]["nudged"].as_u64().unwrap() + 1;
        roster["workers"][0]["nudged"] = next.into();
        save(&path, &roster).unwrap();
        wait(|| load::<Value>(&stalls).is_ok_and(|v| v["mark"].is_null()));
        // The manager reads the reminder, so the next wake needs a new one.
        let due: Value = load(&timer.folder.join("due.json")).unwrap_or_default();
        let _ = fs::remove_file(timer.folder.join("due.json"));
        let of = |v: &Value| json!([v["workspace"], v["host"], v["review"]]);
        let due = due["workers"].as_array();
        due.map_or(vec![], |a| a.iter().map(of).collect())
    };
    let none = Vec::<Value>::new();
    let woken = |n: usize| vec![json!([works[n], "local", "claude-login"])];

    // A worker that writes about a sign-in, and an error of a helper.
    write(0, &["answer"]);
    write(1, &["answer", "sidechain", "command"]);
    timer.worker(&args);
    wait(|| stalls.exists());
    assert_eq!(wakes(), none);

    // Without any answer of the model there are no figures, but the reason still shows.
    fs::remove_file(
        w.home
            .join(format!(".claude/projects/demo/{}.jsonl", ids[1])),
    )
    .unwrap();
    write(0, &["signed-out"]);
    write(1, &["signed-out"]);
    assert_eq!(wakes(), woken(0));
    let calls = fs::read_to_string(w.home.join("calls")).unwrap();
    assert!(calls.contains("one on local: the Claude sign-in on this host has ended"));
    let status = timer.worker(&["status", "--environment", "local"]);
    for row in status["workers"].as_array().unwrap() {
        assert_eq!(row["wait"], "claude-login", "{row}");
        assert_eq!(row.get("signedOut"), None);
    }
    // No repeat, not after a new arming, a new try or another error.
    assert_eq!(wakes(), none);
    timer.stop();
    timer.worker(&args);
    wait(|| stalls.exists());
    assert_eq!(wakes(), none);
    write(0, &["signed-out"]);
    write(1, &["server_error"]);
    assert_eq!(wakes(), none);

    // One worker answers again. The old error of the other one stays quiet, a new one wakes.
    write(1, &["answer"]);
    assert_eq!(wakes(), none);
    let status = timer.worker(&["status", "--environment", "local"]);
    assert_eq!(status["workers"][0]["wait"], Value::Null);
    write(1, &["signed-out"]);
    assert_eq!(wakes(), woken(1));
    // The reported worker leaves, then the one with the last answer.
    timer.worker(&args[..WATCH.len() + 5]);
    write(0, &["signed-out"]);
    assert_eq!(wakes(), none);
    timer.worker(&args);
    write(1, &["answer"]);
    assert_eq!(wakes(), none);
    timer.worker(&args[..WATCH.len() + 5]);
    write(0, &["signed-out"]);
    assert_eq!(wakes(), woken(0));
    // Both the answer and the next error can fall between two checks.
    write(0, &["answer", "signed-out"]);
    assert_eq!(wakes(), woken(0));
    timer.stop();
}

#[test]
fn new_wake_drops_handled_entries_and_keeps_unread_ones() {
    let w = World::new();
    let mut timer = Timer::new(&w);
    let session = |n: usize| format!("00000000-0000-0000-0000-{n:012}");
    let works = ["handled", "unread", "new"].map(|name| w.home.join(name));
    let mut rows = vec![];
    let mut args: Vec<String> = WATCH.iter().map(|s| s.to_string()).collect();
    for (i, work) in works.iter().enumerate() {
        private_dir(work);
        rows.push(json!({"path":work,"agents":[{"agentType":"codex","orcaSessionId":session(i),"hasLivePty":true,"state":"working","agentWait":null}]}));
        let path = work.to_str().unwrap();
        args.extend(["--member", "local", path, &session(i), "0"].map(String::from));
    }
    timer.record["worktrees"] = json!(rows);
    old_notes(&works[0], "- Waiting on: build\n");
    old_notes(&works[1], "- Waiting on: review\n");
    fs::write(works[2].join("new-NOTES.md"), "- Waiting on: none\n").unwrap();
    timer.worker(&args.iter().map(String::as_str).collect::<Vec<_>>());
    let mut due = timer.due();
    assert_eq!(due["workers"].as_array().unwrap().len(), 2, "{due}");
    let stalls = timer.folder.join("stalls.json");
    wait(|| load::<Value>(&stalls).is_ok_and(|v| v["workers"][1]["wait"]["sent"] == true));

    // The launcher replaces a restarted worker in the roster only, so its old entries stay here.
    let mut old = due["workers"][1].clone();
    old["orcaSessionId"] = session(9).into();
    due["workers"][1] = old.clone();
    old["review"] = "redispatch".into();
    due["workers"].as_array_mut().unwrap().push(old);
    save(&timer.folder.join("due.json"), &due).unwrap();
    fs::write(works[0].join("handled-NOTES.md"), "- Waiting on: merge\n").unwrap();
    old_notes(&works[2], "- Waiting on: gate\n");
    // A roster written without a new arming starts the next check.
    let path = timer.folder.join("roster.json");
    let mut roster: Value = load(&path).unwrap();
    roster["workers"][2]["nudged"] = 1.into();
    save(&path, &roster).unwrap();
    wait(|| load::<Value>(&stalls).is_ok_and(|v| v["workers"][2]["wait"]["sent"] == true));
    let left: Vec<Value> = timer.due()["workers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| json!([v["review"], v["waitingOn"]]))
        .collect();
    assert_eq!(
        json!(left),
        json!([["wait-over", "review"], ["wait-over", "gate"]])
    );
    timer.stop();
}

#[test]
fn running_timer_switches_only_to_verified_updated_release_and_keeps_state() {
    let w = World::new();
    let timer = Timer::new(&w);
    let home = &w.home;
    let data = home.join(".local/share/slop");
    let nudge_stamp = ms(5);
    assert_eq!(timer.arm(&nudge_stamp), json!({"watch":"armed","active":1}));
    let stalls = timer.folder.join("stalls.json");
    wait(|| stalls.exists());
    let roster_before: Value = load(&timer.folder.join("roster.json")).unwrap();
    let stalls_before: Value = load(&stalls).unwrap();

    // 1. Point `current` at an unverified release (digest mismatch): timer must refuse to exec it.
    let bad_id = "f".repeat(64);
    let bad_dir = data.join("releases").join(&bad_id);
    private_dir(&bad_dir);
    let tampered_marker = home.join("timer-tampered");
    write_file(
        &bad_dir.join("slop"),
        format!(
            "#!/bin/sh\necho bad >> \"{}\"\nexec \"{}\" \"$@\"\n",
            tampered_marker.display(),
            SLOP
        ),
        0o755,
    );
    let swap = |target: &str| {
        let tmp_link = data.join("current.next");
        let _ = fs::remove_file(&tmp_link);
        std::os::unix::fs::symlink(target, &tmp_link).unwrap();
        fs::rename(&tmp_link, data.join("current")).unwrap();
    };
    swap(&format!("releases/{bad_id}"));
    thread::sleep(Duration::from_millis(2500));
    assert!(
        !tampered_marker.exists(),
        "timer executed an unverified release"
    );

    // 2. Install a verified release B (exact SHA-256 digest match) and switch `current` to it
    //    while a launch holds the releases, because a timer never waits for a launch.
    let held = slop_core::api::lock::Lock::releases(&data, true).unwrap();
    let upgraded_marker = home.join("timer-upgraded");
    let wrapper = format!(
        "#!/bin/sh\necho upgraded >> \"{}\"\nexec \"{}\" \"$@\"\n",
        upgraded_marker.display(),
        SLOP
    );
    let digest_b = slop_core::api::hex::sha256(wrapper.as_bytes());
    let dir_b = data.join("releases").join(&digest_b);
    private_dir(&dir_b);
    write_file(&dir_b.join("slop"), &wrapper, 0o755);
    swap(&format!("releases/{digest_b}"));

    // Running timer switches to verified release B automatically and keeps roster and stall state.
    wait(|| {
        upgraded_marker.exists()
            && fs::File::open(timer.folder.join("timer-chat")).is_ok_and(|f| f.try_lock().is_err())
    });
    drop(held);
    assert_eq!(
        timer.worker(&["watch-ensure"]),
        json!({"watch":"alive","active":1})
    );
    let roster_after: Value = load(&timer.folder.join("roster.json")).unwrap();
    let stalls_after: Value = load(&stalls).unwrap();
    assert_eq!(roster_after, roster_before);
    assert_eq!(
        roster_after["workers"][0]["nudged"],
        nudge_stamp.parse::<u64>().unwrap()
    );
    assert_eq!(
        stalls_after["workers"][0]["stall"][3],
        stalls_before["workers"][0]["stall"][3]
    );
    timer.stop();
}
