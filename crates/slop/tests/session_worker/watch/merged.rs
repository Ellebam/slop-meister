use super::super::{
    mail::number,
    recovery::{FAKE, prepare},
};
use super::*;
use std::collections::BTreeSet;

const GH: &[u8] = br#"#!/bin/sh
set -eu
cd "$HOME"
case "$5 $6" in
    "GET repos/Demo/shop/pulls/7") echo "$6" >>reads; cat pull ;;
    *) echo "$*" >>others; exit 1 ;;
esac
"#;

/// Runs the watch of `bot:Demo` over a worker on `host`, which knows its manager as `manager`.
fn one_mail(host: &str, manager: &str, address: &str) {
    let w = World::new();
    let home = &w.home;
    let paired = (host != "local").then(World::new);
    let place = paired.as_ref().unwrap_or(&w);
    let ws = place.home.join("demo");
    private_dir(&ws);
    let state = prepare(place, &ws, FAKE);
    // The watch runs the built program as the installed one.
    fs::remove_file(place.home.join(".local/share/slop/current")).unwrap();
    let mut timer = Timer::new(&w);
    timer.record["worktrees"][0]["path"] = json!(ws);
    identity(&ws, "codex", SESSION);
    write_file(&home.join("fake-bin/gh"), GH, 0o700);
    let ssh = format!(
        "#!/bin/sh\nHOME='{}' exec '{SLOP}' remote-stdio\n",
        place.home.display()
    );
    write_file(&home.join("fake-bin/ssh"), ssh, 0o700);
    write_file(
        &home.join(".ssh/slopmeister-remote.conf"),
        "Host far\n",
        0o600,
    );
    write_file(&home.join(".config/slop/host"), "mybox\n", 0o600);
    if paired.is_some() {
        let config = place.home.join(".config/slop");
        write_file(&config.join("host"), "far\n", 0o600);
        let hosts = json!({"agent_hosts":{"hosts":{"far":{}}},"bots":{"hosts":{}}});
        save(&config.join("hosts.json"), &hosts).unwrap();
    }
    let managed_by = |name: &str| {
        let mut saved: Value = load(&state).unwrap();
        saved["manager_run"] = name.into();
        save(&state, &saved).unwrap();
    };
    let merged = |yes: bool| {
        save(&home.join("pull"), &json!({"number":7,"merged":yes})).unwrap();
    };
    let notes = |line: &str| {
        let text = format!("Context recovery owner: host:local\n- Waiting on: {line}\n");
        fs::write(ws.join("demo-NOTES.md"), text).unwrap();
    };
    let line = "merge of https://github.com/Demo/shop/pull/7";
    let mails = || {
        let calls = fs::read_to_string(home.join("calls")).unwrap_or_default();
        let sent = calls
            .lines()
            .filter(|l| l.starts_with("orchestration send"));
        sent.map(String::from).collect::<Vec<_>>()
    };
    let reads = || fs::read_to_string(home.join("reads")).map_or(0, |t| t.lines().count());
    let stalls = timer.folder.join("stalls.json");
    let path = ws.to_str().unwrap();
    // A changed nudge time starts the next check, and the check drops the mark when it saves its state.
    // The second one starts only after the first has ended.
    let nudge = std::cell::Cell::new(0);
    let checks = || {
        for _ in 0..2 {
            let mut saved: Value = load(&stalls).unwrap_or_else(|_| json!({"workers":[]}));
            saved["mark"] = true.into();
            save(&stalls, &saved).unwrap();
            nudge.set(nudge.get() + 1);
            let time = nudge.get().to_string();
            timer.worker(&[WATCH, &["--member", host, path, SESSION, &time]].concat());
            wait(|| load::<Value>(&stalls).is_ok_and(|v| v["mark"].is_null()));
        }
    };

    // Open: read, but no mail.
    private_dir(&timer.folder);
    managed_by(manager);
    merged(false);
    notes(line);
    checks();
    assert!(reads() > 0);
    assert_eq!(mails(), Vec::<String>::new());

    // Merged, but the worker belongs to another manager.
    managed_by("bot:Other");
    merged(true);
    checks();
    assert_eq!(mails(), Vec::<String>::new());

    // One mail, also after more checks, a new line and a restart of the watch.
    managed_by(manager);
    wait(|| {
        checks();
        load::<Value>(&stalls).is_ok_and(|v| v["workers"][0]["told"][0] == "demo/shop#7")
    });
    let before = reads();
    timer.stop();
    notes(&format!("review after {line}"));
    checks();
    // A slow answer repeats a mail with its number, and Orca delivers a number once.
    let sent = mails();
    let arguments = sent.iter().map(|call| call.split('\t').next().unwrap());
    let numbers: BTreeSet<_> = arguments.map(number).collect();
    assert_eq!(numbers.len(), 1, "{sent:?}");
    assert!(sent.iter().all(|call| *call == sent[0]), "{sent:?}");
    assert!(sent[0].contains(address), "{sent:?}");
    assert!(
        sent[0].contains("--type handoff --subject Merged: Demo/shop#7 "),
        "{sent:?}"
    );
    let calls = fs::read_to_string(home.join("calls")).unwrap();
    assert!(calls.contains("no order and no approval"), "{calls}");

    // A told merge needs no more reads. The watch wrote nothing on GitHub and woke no manager.
    assert_eq!(reads(), before);
    assert!(!home.join("others").exists());
    assert!(!timer.folder.join("due.json").exists());
    timer.stop();
}

#[test]
fn a_merge_gives_the_waiting_worker_one_mail() {
    one_mail("local", "bot:Demo", " --to run:run_abcdef ");
}

#[test]
fn a_merge_gives_a_worker_on_a_paired_host_one_mail() {
    // Orca takes a Run only on its own host.
    one_mail("far", "mybox:bot:Demo", " --on far --to term_demo ");
}
