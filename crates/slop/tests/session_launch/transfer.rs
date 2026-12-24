use super::*;
use slop_core::api::lock::Lock;

#[path = "takeover.rs"]
mod takeover;

/// Two bots on one host. Each holds the lease of its own watch timer.
struct Bots {
    old: PathBuf,
    new: PathBuf,
    _timers: [Lock; 2],
}

impl Bots {
    fn new(t: &mut World) -> Self {
        let (old, first) = manager(t);
        let new = t.home.join(".orca/bots/other");
        put(new.join("bot.json"), r#"{"id":"other-id"}"#);
        put(
            t.home.join(".orca/bots/third/bot.json"),
            r#"{"id":"third-id"}"#,
        );
        let watch = new.join(".slopmeister-tmp/worker-watch");
        private_dir(&watch);
        let second = Lock::acquire(&watch.join("timer-chat-other")).unwrap();
        Self {
            old,
            new,
            _timers: [first, second],
        }
    }
}

fn act_as(t: &mut World, bot: &str) {
    let chat = if bot == "sample" {
        "chat".into()
    } else {
        format!("chat-{bot}")
    };
    t.env.insert("ORCA_AGENT_SESSION_ID", chat);
    t.env.insert("TEST_BOT", bot.into());
}

fn call(t: &World, cwd: &Path, manager: &str, action: &[&str]) -> Value {
    let name = t.ws.file_name().unwrap().to_str().unwrap();
    let base = ["launch", path(&t.repo), "slopmeister", name];
    let manager = ["--managed-by", manager, "--confirm-timeout", "3"];
    t.reply(cwd, &[&base[..], &manager, action].concat())
}

fn start(t: &World, bots: &Bots, extra: &[&str]) {
    let fresh = ["--tool", "codex", "--model", "fixture-model"];
    let reply = call(t, &bots.old, "bot:sample", &[&fresh[..], extra].concat());
    assert_eq!(reply["ok"], true, "{reply}");
}

fn watched(bot: &Path, ws: &Path) -> bool {
    let roster = bot.join(".slopmeister-tmp/worker-watch/roster.json");
    roster.exists()
        && read(roster)["workers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["workspace"] == json!(ws))
}

fn session(bot: &Path) -> Value {
    read(bot.join(".slopmeister-tmp/worker-watch/roster.json"))["workers"][0]["session"].clone()
}

fn unconfirmed(t: &mut World, on: bool) {
    for (name, value) in [("TEST_SESSION", "3"), ("TEST_SILENT", "1")] {
        match on {
            true => t.env.insert(name, value.into()),
            false => t.env.remove(name),
        };
    }
}

fn refused(reply: &Value, reason: &str) {
    assert!(
        reply["ok"] == false && reply["error"].as_str().unwrap().contains(reason),
        "{reason:?} {reply}"
    );
}

#[test]
fn transfer_moves_mail_restart_and_watch() {
    let mut t = World::new("slopmeister-transfer");
    let bots = Bots::new(&mut t);
    let second = t.target("companion");
    start(&t, &bots, &["--repository", path(&second)]);
    let companion = t.ws.join(".slopmeister-repos/companion");

    let moved = call(&t, &bots.old, "bot:other", &["--redispatch"]);
    assert_eq!(moved["ok"], true, "{moved}");
    // The old manager watches until the new one has taken the worker over.
    assert!(watched(&bots.old, &t.ws) && !watched(&bots.new, &t.ws));

    // A worker can write from its own workspace and from a companion checkout.
    t.env.insert("ORCA_TERMINAL_HANDLE", "term_fixture".into());
    for tree in [&t.ws, &companion] {
        assert_eq!(
            read(t.config(tree).join("state.json"))["manager_run"],
            "bot:other"
        );
        let mail = ["mail", "send", "--subject", "s", "--body", "b"];
        t.reply(tree, &[&mail[..], &["--wait-ms", "0"]].concat());
    }
    t.env.remove("ORCA_TERMINAL_HANDLE");
    assert_eq!(text(t.state.join("sent")), "bot:other\nbot:other\n");

    for action in ["--redispatch", "--confirm"] {
        refused(
            &call(&t, &bots.old, "bot:sample", &[action]),
            "manager mismatch",
        );
    }
    // Repeating the finished transfer names the bot that can go on.
    refused(
        &call(&t, &bots.old, "bot:other", &["--redispatch"]),
        "only bot:other can do this",
    );
    act_as(&mut t, "other");
    let taken = call(&t, &bots.new, "bot:other", &["--confirm"]);
    assert_eq!(taken["ok"], true, "{taken}");
    assert!(watched(&bots.new, &t.ws));
    let again = call(&t, &bots.new, "bot:other", &["--redispatch"]);
    assert_eq!(again["ok"], true, "{again}");
}

#[test]
fn refused_transfer_writes_nothing() {
    let mut t = World::new("slopmeister-refuse");
    let bots = Bots::new(&mut t);
    start(&t, &bots, &[]);
    let files = [
        t.config(&t.ws).join("state.json"),
        bots.old.join(".slopmeister-tmp/worker-watch/roster.json"),
    ];
    let before = files.each_ref().map(text);
    for extra in [&["--redispatch"][..], &["--redispatch", "--preflight"]] {
        // Neither the receiving bot nor any third bot can take the worker.
        for bot in ["other", "third"] {
            act_as(&mut t, bot);
            let cwd = t.home.join(".orca/bots").join(bot);
            refused(
                &call(&t, &cwd, &format!("bot:{bot}"), extra),
                "manager mismatch",
            );
        }
        act_as(&mut t, "sample");
        refused(
            &call(&t, &bots.old, "bot:absent", extra),
            "not a registered bot",
        );
        for absent in [
            "control:bot:absent",
            "control:bot:other",
            "nowhere:bot:away",
        ] {
            refused(&call(&t, &bots.old, absent, extra), "not a registered bot");
        }
        t.env.insert("TEST_TURN", "working".into());
        refused(
            &call(&t, &bots.old, "bot:other", extra),
            "turn has not ended",
        );
        // The client can work from another folder, where the process scan does not see it.
        t.env.insert("TEST_CWD_ELSEWHERE", "1".into());
        refused(
            &call(&t, &bots.old, "bot:other", extra),
            "turn has not ended",
        );
        t.env.remove("TEST_CWD_ELSEWHERE");
        // Orca lists this bot, but its host cannot send launches to this one.
        refused(
            &call(&t, &bots.old, "elsewhere:bot:lost", extra),
            "cannot manage workers on this host",
        );
        t.env.remove("TEST_TURN");
    }
    // A mail can start a new turn while the launcher prepares the restart.
    t.env.insert("TEST_TURN", "done,working".into());
    refused(
        &call(&t, &bots.old, "bot:other", &["--redispatch"]),
        "turn has not ended",
    );
    t.env.remove("TEST_TURN");
    assert_eq!(files.each_ref().map(text), before);
    assert!(t.state.join("live").exists());
    let calls = text(t.state.join("calls"));
    assert_eq!(calls.matches("terminal create").count(), 1);
    assert!(!calls.contains("terminal close"));
}

#[test]
fn half_done_transfer_stays_watched_and_any_restart_keeps_the_new_manager() {
    for timer in [false, true] {
        let mut t = World::new("slopmeister-half");
        let bots = Bots::new(&mut t);
        put(
            t.home.join(".config/slop/config.toml"),
            "permissions.codex.slopmeister.mode='ask-first'\n",
        );
        // With a human reviewer the saved command also carries the manager, for permission prompts.
        start(&t, &bots, &["--", "-c", r#"approvals_reviewer="user""#]);
        let command = t.state.join("slopmeister-half.command");
        let old_command = text(&command);
        assert!(old_command.contains("SLOPMEISTER_PROMPT_ROUTE=bot:sample"));
        let state = t.config(&t.ws).join("state.json");

        t.env
            .insert("TEST_ORCA_CREATE_FAIL", "unreadable_reply".into());
        let failed = call(&t, &bots.old, "bot:other", &["--redispatch"]);
        refused(&failed, "orca terminal create failed");
        t.env.remove("TEST_ORCA_CREATE_FAIL");
        assert!(!t.state.join("live").exists());
        assert_eq!(read(&state)["manager_run"], "bot:other");
        assert!(watched(&bots.old, &t.ws));
        // An earlier failure leaves the old command in place.
        executable(&command, old_command);

        let restarted = if timer {
            // The host timer starts a worker with these arguments and without a bot chat.
            t.env.remove("ORCA_AGENT_SESSION_ID");
            t.launch(&["--redispatch", "--tool", "codex"])
        } else {
            act_as(&mut t, "other");
            call(&t, &bots.new, "bot:other", &["--redispatch"])
        };
        assert_eq!(restarted["ok"], true, "{restarted}");
        assert_eq!(watched(&bots.new, &t.ws), !timer);
        let identity = t.home.join(format!(
            ".local/state/slop/launch/{}.json",
            sha256(path(&t.ws))
        ));
        for file in [&state, &identity] {
            assert_eq!(read(file)["manager_run"], "bot:other");
        }
        let command = text(&command);
        assert!(command.contains("SLOPMEISTER_PROMPT_ROUTE=bot:other"));
        assert!(!command.contains("bot:sample"));
    }
}

#[test]
fn unconfirmed_transfer_keeps_the_running_worker_on_the_old_watch() {
    let mut t = World::new("slopmeister-silent");
    let bots = Bots::new(&mut t);
    start(&t, &bots, &[]);
    let first = session(&bots.old);
    unconfirmed(&mut t, true);
    let failed = call(&t, &bots.old, "bot:other", &["--redispatch"]);
    assert_eq!(failed["ok"], false, "{failed}");
    assert!(t.state.join("live").exists());
    let state = t.config(&t.ws).join("state.json");
    assert_eq!(read(state)["manager_run"], "bot:other");
    assert_ne!(session(&bots.old), first);
    assert_eq!(session(&bots.old), "00000000-0000-4000-8000-000000000003");
}

#[test]
fn any_restart_after_a_half_saved_transfer_names_one_manager() {
    let mut t = World::new("slopmeister-split");
    let bots = Bots::new(&mut t);
    let (one, two) = (t.target("one"), t.target("two"));
    start(
        &t,
        &bots,
        &["--repository", path(&one), "--repository", path(&two)],
    );
    let state = |tree: &str| t.config(&t.ws.join(tree)).join("state.json");
    let last = state(".slopmeister-repos/two");
    let mode = |mode| fs::set_permissions(last.parent().unwrap(), fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    refused(
        &call(&t, &bots.old, "bot:other", &["--redispatch"]),
        "cannot save companion manager",
    );
    mode(0o700).unwrap();
    assert!(watched(&bots.old, &t.ws));
    let restarted = t.launch(&["--redispatch", "--tool", "codex"]);
    assert_eq!(restarted["ok"], true, "{restarted}");
    let manager = |tree| read(state(tree))["manager_run"].clone();
    for companion in [".slopmeister-repos/one", ".slopmeister-repos/two"] {
        assert_eq!(manager(companion), manager(""), "{companion}");
    }
}

#[test]
fn stopped_worker_moves_to_a_bot_on_another_host() {
    let mut t = World::new("slopmeister-away");
    let bots = Bots::new(&mut t);
    put(
        t.home.join(".config/slop/hosts.json"),
        r#"{"bots":{"hosts":{"control":{}}}}"#,
    );
    start(&t, &bots, &[]);
    fs::remove_file(t.state.join("live")).unwrap();
    let moved = call(&t, &bots.old, "control:bot:away", &["--redispatch"]);
    assert_eq!(moved["ok"], true, "{moved}");
    let state = read(t.config(&t.ws).join("state.json"));
    assert_eq!(state["manager_run"], "control:bot:away");
    assert!(watched(&bots.old, &t.ws));
}

#[test]
fn plot_with_a_fixed_manager_refuses_a_transfer() {
    let mut t = World::new("slopmeister-fixed");
    let bots = Bots::new(&mut t);
    let config = t.home.join(".config/slop");
    put(config.join("host"), "worker");
    put(
        config.join("hosts.json"),
        r#"{"agent_hosts":{"hosts":{"worker":{},"control":{}}},"bots":{"hosts":{"control":{}}}}"#,
    );
    let plot = json!({"plot":"slopmeister","from":"control","to":"worker","manager":"bot:sample",
        "generation":1,"returning":false});
    put(
        t.home.join(".local/state/slop/roster.json"),
        json!({"drained":null,"plots":{"slopmeister":plot},"active":{"slopmeister":1}}).to_string(),
    );
    start(&t, &bots, &[]);
    let state = t.config(&t.ws).join("state.json");
    let before = text(&state);
    let reply = call(&t, &bots.old, "bot:other", &["--redispatch"]);
    refused(&reply, "planet owner held or changed");
    assert_eq!(text(&state), before);
    assert!(t.state.join("live").exists());
}

#[test]
fn paired_host_transfer_is_checked_on_the_sender_and_saved_on_the_worker_host() {
    let mut t = World::new("slopmeister-paired");
    let _bots = Bots::new(&mut t);
    let worker = t.home.clone();
    let hosts =
        r#"{"agent_hosts":{"hosts":{"worker":{},"control":{}}},"bots":{"hosts":{"control":{}}}}"#;
    put(worker.join(".config/slop/host"), "worker");
    put(worker.join(".config/slop/hosts.json"), hosts);
    put(
        worker.join(".config/slop/config.toml"),
        "[features]\norca=true\n",
    );

    // The managers work on the control host and reach the worker host through SSH.
    let control = t.root.join("control");
    put(control.join(".config/slop/host"), "control");
    put(control.join(".config/slop/hosts.json"), hosts);
    put(
        control.join(".ssh/slopmeister-remote.conf"),
        "Host worker\n",
    );
    release(&control, b"#!/bin/sh\nexec \"$TEST_SLOP\" \"$@\"\n", true);
    let mut timers = Vec::new();
    for (bot, chat) in [("sample", "chat"), ("other", "chat-other")] {
        let folder = control.join(".orca/bots").join(bot);
        put(
            folder.join("bot.json"),
            json!({"id":format!("{bot}-id")}).to_string(),
        );
        let watch = folder.join(".slopmeister-tmp/worker-watch");
        private_dir(&watch);
        timers.push(Lock::acquire(&watch.join(format!("timer-{chat}"))).unwrap());
    }
    fs::remove_file(t.tools.join("ssh")).unwrap();
    executable(
        t.tools.join("ssh"),
        "#!/bin/sh\nunset ORCA_AGENT_SESSION_ID TEST_BOT\nHOME=\"$TEST_WORKER_HOME\"\ncd \"$HOME\"\nexec \"$TEST_SLOP\" remote-stdio\n",
    );
    t.env.insert("TEST_WORKER_HOME", path(&worker).into());
    t.env.insert("HOME", path(&control).into());
    let bot = |name: &str| control.join(".orca/bots").join(name);
    let on = |t: &World, from: &str, manager: &str, action: &[&str]| {
        call(
            t,
            &bot(from),
            manager,
            &[action, &["--host", "worker"]].concat(),
        )
    };
    let fresh = ["--tool", "codex", "--model", "fixture-model"];
    let started = on(&t, "sample", "bot:sample", &fresh);
    assert_eq!(started["ok"], true, "{started}");
    let state = t.config(&t.ws).join("state.json");
    assert_eq!(read(&state)["manager_run"], "control:bot:sample");

    let before = text(&state);
    for extra in [&["--redispatch"][..], &["--redispatch", "--preflight"]] {
        act_as(&mut t, "other");
        refused(&on(&t, "other", "bot:other", extra), "manager mismatch");
        act_as(&mut t, "sample");
        refused(
            &on(&t, "sample", "bot:absent", extra),
            "not a registered bot",
        );
        // The worker host could not send its mail to a host that it does not know.
        refused(
            &on(&t, "sample", "elsewhere:bot:lost", extra),
            "cannot manage workers on this host",
        );
        t.env.insert("TEST_TURN", "working".into());
        refused(&on(&t, "sample", "bot:other", extra), "turn has not ended");
        t.env.remove("TEST_TURN");
    }
    assert_eq!(text(&state), before);

    unconfirmed(&mut t, true);
    let moved = on(&t, "sample", "bot:other", &["--redispatch"]);
    refused(&moved, "retry:");
    assert_eq!(
        session(&bot("sample")),
        "00000000-0000-4000-8000-000000000003"
    );
    unconfirmed(&mut t, false);
    // The rest starts from a worker that the old manager still has.
    put(&state, &before);
    let moved = on(&t, "sample", "bot:other", &["--redispatch"]);
    assert_eq!(moved["ok"], true, "{moved}");
    assert_eq!(read(&state)["manager_run"], "control:bot:other");
    refused(
        &on(&t, "sample", "bot:sample", &["--redispatch"]),
        "manager mismatch",
    );
    // Naming the saved manager does not make another bot the manager.
    let before = text(&state);
    refused(
        &on(&t, "sample", "bot:other", &["--redispatch"]),
        "manager mismatch",
    );
    assert_eq!(text(&state), before);
    act_as(&mut t, "other");
    let taken = on(&t, "other", "bot:other", &["--confirm"]);
    assert_eq!(taken["ok"], true, "{taken}");
    assert!(watched(&bot("other"), &t.ws));

    // A bot on the worker host is saved as that host sees it.
    let home = on(&t, "other", "worker:bot:near", &["--redispatch"]);
    assert_eq!(home["ok"], true, "{home}");
    assert_eq!(read(&state)["manager_run"], "bot:near");
}
