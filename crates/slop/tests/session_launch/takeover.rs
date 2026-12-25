//! A bot on the worker's host takes over a worker whose manager's computer is gone.
use super::*;
use std::{os::unix::fs::MetadataExt, process::Child};

const GONE: &str = "remote_runtime_unavailable";
const TAKE: &[&str] = &["--redispatch", "--take-over"];

/// `control` started the worker as `control:bot:sample`. The decision board has its own host.
struct Pair {
    t: World,
    bots: Bots,
    control: PathBuf,
    worker: PathBuf,
    db: PathBuf,
    board: Child,
    _timer: Lock,
}

impl Drop for Pair {
    fn drop(&mut self) {
        let _ = self.board.kill();
        let _ = self.board.wait();
    }
}

impl Pair {
    fn new(name: &str) -> Self {
        let mut t = World::new(name);
        let bots = Bots::new(&mut t);
        let (worker, control) = (t.home.clone(), t.root.join("control"));
        let hosts = r#"{"agent_hosts":{"hosts":{"worker":{},"control":{}}},"bots":{"hosts":{"control":{}}},"board":{"hosts":{"relay":{}}}}"#;
        for (home, host, peer) in [
            (&worker, "worker", "relay"),
            (&control, "control", "worker"),
        ] {
            put(home.join(".config/slop/host"), host);
            put(home.join(".config/slop/hosts.json"), hosts);
            put(
                home.join(".config/slop/config.toml"),
                "[features]\norca=true\n",
            );
            put(
                home.join(".ssh/slopmeister-remote.conf"),
                format!("Host {peer}\n"),
            );
        }
        release(&control, b"#!/bin/sh\nexec \"$TEST_SLOP\" \"$@\"\n", true);
        let bot = control.join(".orca/bots/sample");
        put(bot.join("bot.json"), r#"{"id":"sample-id"}"#);
        let watch = bot.join(".slopmeister-tmp/worker-watch");
        private_dir(&watch);
        let timer = Lock::acquire(&watch.join("timer-chat")).unwrap();

        let board = t.root.join("board");
        for dir in ["state", "run"] {
            private_dir(&board.join(dir));
        }
        let uid = t.root.metadata().unwrap().uid().to_string();
        let db = board.join("state/board.sqlite");
        let config = board.join("board.json");
        put(
            &config,
            json!({"store":db,"agent_socket":board.join("run/agent.sock"),
                "web_socket":board.join("run/web.sock"),"agent_user":uid,"web_user":uid,
                "operator":"operator@example.invalid","origin":"https://board.invalid"})
            .to_string(),
        );
        fs::remove_file(t.tools.join("ssh")).unwrap();
        executable(
            t.tools.join("ssh"),
            "#!/bin/sh\nunset ORCA_AGENT_SESSION_ID TEST_BOT\ncase \"$*\" in *relay*) export SLOP_BOARD_CONFIG=\"$TEST_BOARD\";; *) HOME=\"$TEST_WORKER_HOME\";; esac\ncd \"$HOME\"\nexec \"$TEST_SLOP\" remote-stdio\n",
        );
        t.env.insert("TEST_BOARD", path(&config).into());
        t.env.insert("TEST_WORKER_HOME", path(&worker).into());
        let mut server = t.cmd(&worker, SLOP);
        server.args(["serve", "board", "--config", path(&config)]);
        let mut pair = Self {
            board: server.spawn().unwrap(),
            t,
            bots,
            control,
            worker,
            db,
            _timer: timer,
        };
        for _ in 0..3000 {
            if board.join("run/agent.sock").exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let fresh = ["--tool", "codex", "--model", "fixture-model"];
        let started = pair.old("bot:sample", &fresh);
        assert_eq!(started["ok"], true, "{started}");
        assert_eq!(pair.state()["manager_run"], "control:bot:sample");
        pair
    }
    /// A command of the old manager, which reaches the worker's host through SSH.
    fn old(&mut self, manager: &str, action: &[&str]) -> Value {
        act_as(&mut self.t, "sample");
        self.t.env.insert("HOME", path(&self.control).into());
        let bot = self.control.join(".orca/bots/sample");
        call(
            &self.t,
            &bot,
            manager,
            &[action, &["--host", "worker"]].concat(),
        )
    }
    /// A command of a bot on the worker's host.
    fn bot(&mut self, bot: &str, action: &[&str]) -> Value {
        self.near(bot, &format!("bot:{bot}"), action)
    }
    fn near(&mut self, bot: &str, manager: &str, action: &[&str]) -> Value {
        act_as(&mut self.t, bot);
        self.t.env.insert("HOME", path(&self.worker).into());
        let cwd = self.worker.join(".orca/bots").join(bot);
        call(&self.t, &cwd, manager, action)
    }
    /// The timer of the worker's host names no manager and has no chat.
    fn timer(&mut self) -> Value {
        self.t.env.remove("ORCA_AGENT_SESSION_ID");
        self.t.env.insert("HOME", path(&self.worker).into());
        self.t.launch(&["--redispatch"])
    }
    fn away(&mut self, code: &str) {
        let _ = fs::remove_file(self.t.state.join("asked-status"));
        self.t.env.insert("TEST_AWAY", code.into());
    }
    fn file(&self) -> PathBuf {
        self.t.config(&self.t.ws).join("state.json")
    }
    fn state(&self) -> Value {
        read(self.file())
    }
    fn kickoff(&self) -> String {
        let name = self.t.ws.file_name().unwrap().to_str().unwrap();
        text(self.t.state.join(format!("{name}.md")))
    }
    fn sql(&self, sql: &str) -> i64 {
        let db = rusqlite::Connection::open(&self.db).unwrap();
        db.busy_timeout(std::time::Duration::from_secs(10)).unwrap();
        if sql.starts_with("SELECT") {
            db.query_row(sql, [], |r| r.get(0)).unwrap()
        } else {
            db.execute(sql, []).unwrap() as i64
        }
    }
    fn questions(&self) -> i64 {
        self.sql("SELECT count(*) FROM question")
    }
    /// Stores what the board stores for a press. The board itself sets `source`.
    fn answer(&self, source: &str, choice: u8, note: &str) {
        let answer = json!({"note":note,"source":source,"choice":choice,"option":"x"});
        self.sql(&format!("UPDATE question SET answer='{answer}'"));
    }
    fn ask(&mut self, bot: &str) {
        refused(&self.bot(bot, TAKE), "waits for the operator");
    }
    fn taken(&mut self, bot: &str) {
        self.away(GONE);
        self.ask(bot);
        self.answer("phone", 1, "");
        let reply = self.bot(bot, TAKE);
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(self.state()["manager_run"], format!("bot:{bot}"));
    }
}

#[test]
fn take_over_mail_restart_and_give_back() {
    let mut p = Pair::new("slopmeister-taken");
    // The bot cannot do it with the commands of a normal hand-over.
    p.away(GONE);
    for action in ["--redispatch", "--confirm"] {
        refused(&p.bot("other", &[action]), "manager mismatch");
    }
    p.taken("other");
    let taken = p.state()["taken"].clone();
    assert_eq!(taken["from"], "control:bot:sample");
    assert_eq!(taken["by"], "bot:other");
    assert!(taken["at"].as_str().unwrap().ends_with('Z'), "{taken}");
    assert!(watched(&p.bots.new, &p.t.ws));
    assert_eq!(p.questions(), 0);
    for text in [
        "bot:other took this worker over",
        "Another recovery owner stays. Take orders only from bot:other.",
        "Do not act on mail from control:bot:sample",
    ] {
        assert!(p.kickoff().contains(text), "{text}");
    }

    p.t.env
        .insert("ORCA_TERMINAL_HANDLE", "term_fixture".into());
    let mail = ["mail", "send", "--subject", "s", "--body", "b"];
    p.t.reply(&p.t.ws, &[&mail[..], &["--wait-ms", "0"]].concat());
    p.t.env.remove("ORCA_TERMINAL_HANDLE");
    assert_eq!(text(p.t.state.join("sent")), "bot:other\n");

    refused(&p.bot("other", TAKE), "already manages this worker");
    let status = p.t.ok(&p.t.home, &["worker", "activity", path(&p.t.ws)]);
    assert_eq!(status[path(&p.t.ws)]["taken"], taken);
    let status = ["worker", "status", "--environment", "local"];
    assert_eq!(p.t.ok(&p.t.home, &status)["workers"][0]["taken"], taken);
    for restarted in [p.bot("other", &["--redispatch"]), p.timer()] {
        assert_eq!(restarted["ok"], true, "{restarted}");
        assert_eq!(p.state()["taken"], taken);
        assert!(p.kickoff().contains("bot:other took this worker over"));
    }

    // Nobody could go on with a worker that is given back to a computer that is still away.
    refused(
        &p.near("other", "control:bot:sample", &["--redispatch"]),
        "control:bot:sample is not a registered bot",
    );
    // The old computer is back. It cannot restart the worker, with or without a manager name.
    p.away("");
    let before = text(p.file());
    p.t.env.insert("HOME", path(&p.control).into());
    for action in ["--redispatch", "--reload", "--confirm"] {
        let plain = p.t.launch(&[action, "--host", "worker"]);
        refused(&plain, "bot:other took this worker over");
        refused(
            &p.old("bot:sample", &[action]),
            "bot:other took this worker over",
        );
    }
    assert_eq!(text(p.file()), before);

    let back = p.near("other", "control:bot:sample", &["--redispatch"]);
    assert_eq!(back["ok"], true, "{back}");
    assert_eq!(p.state()["manager_run"], "control:bot:sample");
    assert!(p.state()["taken"].is_null());
    assert!(!p.kickoff().contains("took this worker over"));
    // An older release leaves the entry in the state. It does not count for the rightful manager.
    let mut stale = p.state();
    stale["taken"] = taken;
    put(p.file(), stale.to_string());
    p.t.env.insert("HOME", path(&p.control).into());
    let plain = p.t.launch(&["--redispatch", "--host", "worker"]);
    assert_eq!(plain["ok"], true, "{plain}");
    assert!(p.state()["taken"].is_null());
    assert!(!p.kickoff().contains("took this worker over"));
    for reply in [
        p.old("bot:sample", &["--confirm"]),
        p.old("bot:sample", &["--redispatch"]),
        p.timer(),
    ] {
        assert_eq!(reply["ok"], true, "{reply}");
    }

    // A second hand-over on the worker's host does not open the door for the old computer.
    p.taken("other");
    let moved = p.near("other", "bot:third", &["--redispatch"]);
    assert_eq!(moved["ok"], true, "{moved}");
    p.away("");
    p.t.env.insert("HOME", path(&p.control).into());
    refused(
        &p.t.launch(&["--redispatch", "--host", "worker"]),
        "only bot:third can do this",
    );
}

#[test]
fn a_manager_that_may_answer_keeps_its_worker() {
    let mut p = Pair::new("slopmeister-answers");
    let before = text(p.file());
    for (code, reason) in [
        ("", "control answers"),
        ("invalid_argument", "cannot tell"),
        ("unauthorized", "cannot tell"),
    ] {
        p.away(code);
        refused(&p.bot("other", TAKE), reason);
    }
    p.away(GONE);
    for (name, value) in [
        ("TEST_CLIENT", "sample"),
        ("TEST_CLIENT", "more"),
        ("TEST_NO_CLIENTS", "1"),
    ] {
        p.t.env.insert(name, value.into());
        refused(&p.bot("other", TAKE), "is not gone");
        p.t.env.remove(name);
    }
    // No question reaches the operator for a manager that may still answer.
    assert_eq!(p.questions(), 0);
    refused(&p.old("bot:sample", TAKE), "--take-over");
    refused(
        &p.near("other", "bot:other", &["--take-over"]),
        "--take-over",
    );
    // The question names no other change, so the command makes none.
    for extra in [
        &["--allow-shipping"][..],
        &["--upgrade"],
        &["--repin"],
        &["--resume", "x"],
        &["--push-branch", ".", "x"],
    ] {
        refused(&p.bot("other", &[TAKE, extra].concat()), "no other change");
    }

    // It comes back after the operator said yes and before the bot repeats the command.
    p.ask("other");
    p.answer("phone", 1, "");
    p.away("");
    refused(&p.bot("other", TAKE), "control answers");
    // It is gone again. The yes from before its return is void.
    p.away(GONE);
    p.ask("other");
    p.answer("phone", 1, "");
    // It comes back while the command runs.
    p.away(&format!("{GONE},"));
    refused(&p.bot("other", TAKE), "control answers");
    assert_eq!(p.questions(), 0);
    assert_eq!(text(p.file()), before);
    assert!(!text(p.t.state.join("calls")).contains("terminal close"));
}

#[test]
fn only_a_yes_from_the_phone_is_the_order() {
    let mut p = Pair::new("slopmeister-order");
    p.away(GONE);
    // A preflight checks and asks nothing.
    let ready = p.bot("other", &[TAKE, &["--preflight"]].concat());
    assert_eq!(ready["ok"], true, "{ready}");
    assert_eq!(p.questions(), 0);
    // Each code of a computer that does not answer.
    for code in ["timeout", "runtime_timeout", GONE] {
        p.away(code);
        p.ask("other");
        assert_eq!(p.questions(), 1);
    }
    for (source, choice, note) in [
        ("mac", 1, ""),
        ("local", 1, ""),
        ("phone", 2, ""),
        ("phone", 1, "Not yet."),
    ] {
        p.answer(source, choice, note);
        let next = if choice == 1 {
            "The next run asks again"
        } else {
            "stays with its manager"
        };
        refused(&p.bot("other", TAKE), next);
        // A wrong press can be repeated. A "no" stays.
        assert_eq!(p.questions(), i64::from(choice != 1));
        if choice == 1 {
            p.ask("other");
        }
    }
    // The answer belongs to the launch command. A normal pickup would delete it.
    p.answer("phone", 1, "");
    let number = p.sql("SELECT number FROM question").to_string();
    for once in [&[][..], &["--once"]] {
        let pickup = [
            "board",
            "pickup",
            "--board",
            "remote",
            "--run",
            "bot:other",
            "--number",
            &number,
        ];
        p.t.error(&p.worker, &[&pickup[..], once].concat(), "--take-over");
    }
    assert_eq!(p.questions(), 1);
    // The yes is for this bot only.
    p.ask("sample");
    p.sql("DELETE FROM question WHERE run='bot:sample'");
    // Mail can start a new turn after the yes.
    p.t.env.insert("TEST_TURN", "done,working".into());
    refused(&p.bot("other", TAKE), "turn has not ended");
    p.t.env.remove("TEST_TURN");
    // An added picture could say something else than the text.
    p.sql("UPDATE question SET details=json_set(details,'$.key','other')");
    p.ask("other");
    assert_eq!(p.questions(), 2);
    p.sql("DELETE FROM question WHERE answer IS NULL");
    // The same text with a past or a far end does not count, also with a yes.
    p.sql("UPDATE question SET answer=NULL");
    let board = ["--board", "remote", "--run", "bot:other"];
    let list =
        p.t.ok(&p.worker, &[&["board", "list"][..], &board].concat());
    let row = &list["questions"][0];
    p.sql("DELETE FROM question");
    for century in ["until 19", "until 29"] {
        let context = row["context"].as_str().unwrap();
        let post = json!({"title":row["title"],"options":row["options"],
            "context":context.replace("until 20", century)});
        let mut cmd = p.t.cmd(&p.worker, SLOP);
        let out = run_with_input(cmd.args(["board", "post"]).args(board), post.to_string());
        assert!(out.status.success(), "{out:?}");
    }
    p.answer("phone", 1, "");
    p.ask("other");
    assert_eq!(p.questions(), 3);
    // The same yes does not fit after the worker was started again.
    p.sql("DELETE FROM question");
    p.ask("other");
    p.answer("phone", 1, "");
    let before = text(p.file());
    let again = p.old("bot:sample", &["--redispatch"]);
    assert_eq!(again["ok"], true, "{again}");
    p.ask("other");
    p.sql("UPDATE question SET answer='{\"removed\": true, \"note\": \"\"}'");
    refused(&p.bot("other", TAKE), "removed the question");
    // Without the board nobody can give the order.
    p.board.kill().unwrap();
    refused(&p.bot("other", TAKE), "cannot ask the operator");
    assert_eq!(text(p.file()), before);
    let calls = text(p.t.state.join("calls"));
    assert_eq!(calls.matches("terminal close").count(), 1);
}

#[test]
fn the_printed_retry_goes_on_from_where_it_stopped() {
    let mut p = Pair::new("slopmeister-retry");
    p.away(GONE);
    p.ask("other");
    p.answer("phone", 1, "");
    // The worker is stopped, but its new manager cannot be saved.
    let dir = p.file().parent().unwrap().to_owned();
    let mode = |mode| fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    refused(&p.bot("other", TAKE), "--take-over");
    mode(0o700);
    assert_eq!(p.state()["manager_run"], "control:bot:sample");
    // The new manager is saved, but the worker does not start.
    p.t.env
        .insert("TEST_ORCA_CREATE_FAIL", "unreadable_reply".into());
    let failed = p.bot("other", TAKE);
    refused(&failed, "--managed-by bot:other");
    assert!(!failed["error"].as_str().unwrap().contains("--take-over"));
    p.t.env.remove("TEST_ORCA_CREATE_FAIL");
    assert_eq!(p.bot("other", &["--redispatch"])["ok"], true);
}

#[test]
fn one_of_two_bots_wins() {
    let mut p = Pair::new("slopmeister-race");
    p.away(GONE);
    p.ask("other");
    p.ask("sample");
    p.answer("phone", 1, "");
    let replies = std::thread::scope(|s| {
        let runs = ["other", "sample"].map(|bot| {
            act_as(&mut p.t, bot);
            p.t.env.insert("HOME", path(&p.worker).into());
            let name = p.t.ws.file_name().unwrap().to_str().unwrap();
            let mut cmd = p.t.cmd(&p.worker.join(".orca/bots").join(bot), SLOP);
            cmd.args(["--json", "launch", path(&p.t.repo), "slopmeister", name]);
            cmd.args(["--confirm-timeout", "3", "--managed-by"]);
            cmd.arg(format!("bot:{bot}")).args(TAKE);
            let kickoff = p.t.kickoff;
            s.spawn(move || {
                let out = run_with_input(&mut cmd, kickoff);
                (bot, serde_json::from_slice::<Value>(&out.stdout).unwrap())
            })
        });
        runs.map(|run| run.join().unwrap())
    });
    let (won, lost): (Vec<_>, Vec<_>) = replies.iter().partition(|(_, v)| v["ok"] == true);
    assert_eq!((won.len(), lost.len()), (1, 1), "{replies:?}");
    let (winner, loser) = (won[0].0, lost[0].0);
    assert_eq!(p.state()["manager_run"], format!("bot:{winner}"));
    let only = format!("only bot:{winner} can do this");
    let error = lost[0].1["error"].as_str().unwrap();
    assert!(
        error.contains(&only) || error.contains("repeat this command"),
        "{error}"
    );
    // Its own yes does not help the second bot any more.
    refused(&p.bot(loser, TAKE), &only);
    let calls = text(p.t.state.join("calls"));
    assert_eq!(calls.matches("terminal create").count(), 2, "{calls}");
}

#[test]
fn a_break_at_any_step_leaves_one_manager_and_the_same_command_goes_on() {
    for (step, saved) in [
        ("worktree ps", false),
        ("terminal close", false),
        ("terminal create", true),
    ] {
        let mut p = Pair::new("slopmeister-break");
        p.away(GONE);
        p.ask("other");
        p.answer("phone", 1, "");
        p.t.env.insert("TEST_KILL", step.into());
        act_as(&mut p.t, "other");
        p.t.env.insert("HOME", path(&p.worker).into());
        let mut cmd = p.t.cmd(&p.worker.join(".orca/bots/other"), SLOP);
        cmd.args(["launch", path(&p.t.repo), "slopmeister"]);
        cmd.arg("slopmeister-break")
            .args(["--managed-by", "bot:other"]);
        let out = run_with_input(cmd.args(TAKE), p.t.kickoff);
        assert_eq!(out.status.code(), None, "{step} {out:?}");
        p.t.env.remove("TEST_KILL");
        let state = p.state();
        assert_eq!(state["taken"].is_object(), saved, "{step}");
        let manager = if saved {
            "bot:other"
        } else {
            "control:bot:sample"
        };
        assert_eq!(state["manager_run"], manager, "{step}");
        // The new manager's watch knows the worker as soon as the state names it.
        assert_eq!(watched(&p.bots.new, &p.t.ws), saved, "{step}");
        let next = if saved {
            p.bot("other", &["--redispatch"])
        } else {
            p.bot("other", TAKE)
        };
        assert_eq!(next["ok"], true, "{step} {next}");
        assert_eq!(p.state()["manager_run"], "bot:other");
    }
}

#[test]
fn an_older_opencode_workspace_is_restarted_before_the_take_over() {
    let mut p = Pair::new("slopmeister-older");
    executable(p.t.tools.join("opencode"), OPENCODE);
    p.t.env.insert("TEST_TOOL", "opencode".into());
    let model = ["--tool", "opencode", "--model", "p/m"];
    let moved = p.old(
        "bot:sample",
        &[&["--redispatch", "--repin"], &model[..]].concat(),
    );
    assert_eq!(moved["ok"], true, "{moved}");
    installed(&p.worker, OLDER);
    let older = p.old("bot:sample", &["--redispatch", "--upgrade"]);
    assert_eq!(older["ok"], true, "{older}");
    put(p.worker.join("older"), "");
    installed(&p.worker, "# newer");

    p.away(GONE);
    refused(&p.bot("other", TAKE), "without --managed-by");
    assert_eq!(p.questions(), 0);
    assert!(p.t.state.join("live").exists());
    // The named way works while the old manager is gone, and the take-over goes on after it.
    // A busy computer needs more than the usual three seconds here.
    let name = p.t.ws.file_name().unwrap().to_str().unwrap();
    let launch = ["launch", path(&p.t.repo), "slopmeister", name];
    let wait = ["--redispatch", "--upgrade", "--confirm-timeout", "30"];
    let restarted = p.t.reply(&p.t.home, &[launch, wait].concat());
    assert_eq!(restarted["ok"], true, "{restarted}");
    assert_eq!(p.state()["manager_run"], "control:bot:sample");
    p.taken("other");
}
