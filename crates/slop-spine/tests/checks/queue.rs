use super::*;
use rustix::process::{Pid, Signal, kill_process, test_kill_process_group};
use std::{fs::File, os::unix::process::CommandExt, process::Child, time::Duration};

// Every repository here belongs to the same user, so all share the home of the first one.
const BOTH: &str = "";
const ONE: &str = "'env','SLOP_FULL_TEST_PLACES=1',";

fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..1500 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out: {what}");
}
/// A repository whose gate writes `start NAME`, waits while `hold-NAME` exists and writes `end NAME`.
fn repository(name: &str, env: &str, limit: u32, first: Option<&World>) -> World {
    let mut w = World::new(&format!(
        r#"mutation={{command=[{env}'sh','-c','. "$HOME/gate"'],timeout_s={limit}}}
[profile.default]
stability='high'
"#
    ));
    if let Some(first) = first {
        w.home = first.home.clone();
    }
    let body = r#"name=$(cat change)
echo "$$" > "$HOME/pid-$name"
echo "${SLOP_FULL_TEST:-}" > "$HOME/inside-$name"
echo "start $name" >> "$HOME/log"
while test -e "$HOME/hold-$name"; do sleep 0.05; done
if test -e "$HOME/slow"; then sleep 0.5; fi
echo "end $name" >> "$HOME/log"
"#;
    fs::write(w.home.join("gate"), body).unwrap();
    fs::write(w.repo.join("change"), name).unwrap();
    w.git(&["commit", "-am", "Name the repository"]);
    w.slop(&["candidate", "freeze"]);
    w
}
fn hold(w: &World, name: &str) {
    fs::write(w.home.join(format!("hold-{name}")), "").unwrap();
}
fn release(w: &World, name: &str) {
    fs::remove_file(w.home.join(format!("hold-{name}"))).unwrap();
}
fn log(w: &World) -> Vec<String> {
    let text = fs::read_to_string(w.home.join("log")).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}
fn has(w: &World, line: &str) -> bool {
    log(w).iter().any(|l| l == line)
}
/// Whether the test was told that it already has its places.
fn inside(w: &World, name: &str) -> bool {
    fs::read_to_string(w.home.join(format!("inside-{name}"))).unwrap() == "1\n"
}
fn told(w: &World, name: &str) -> String {
    fs::read_to_string(w.home.join(format!("err-{name}"))).unwrap_or_default()
}
fn waits(w: &World, name: &str) -> bool {
    told(w, name).contains("Waiting for a place")
}
fn gate(w: &World, name: &str) -> Child {
    let mut cmd = w.cmd(binary());
    cmd.args(["--json", "spine", "gate"]);
    cmd.stdout(File::create(w.home.join(format!("out-{name}"))).unwrap());
    cmd.stderr(File::create(w.home.join(format!("err-{name}"))).unwrap());
    cmd.spawn().unwrap()
}
fn passes(w: &World, name: &str, mut gate: Child) {
    let status = gate.wait().unwrap();
    let out = fs::read_to_string(w.home.join(format!("out-{name}"))).unwrap();
    assert!(status.success(), "{name}: {out} {}", told(w, name));
}
fn group(w: &World, name: &str) -> Pid {
    let text = fs::read_to_string(w.home.join(format!("pid-{name}"))).unwrap();
    Pid::from_raw(text.trim().parse().unwrap()).unwrap()
}
fn running(group: Pid) -> bool {
    test_kill_process_group(group).is_ok()
}

#[test]
fn full_tests_of_two_repositories_run_one_after_the_other_and_the_wait_is_not_counted() {
    let a = repository("a", BOTH, 601, None);
    let b = repository("b", BOTH, 601, Some(&a));
    let short = repository("short", BOTH, 600, Some(&a));
    hold(&a, "a");
    let first = gate(&a, "a");
    until("first test", || has(&a, "start a"));
    passes(&a, "short", gate(&short, "short"));
    assert!(!inside(&a, "short"));
    let second = gate(&b, "b");
    until("second gate", || waits(&a, "b") || has(&a, "start b"));
    assert_eq!(log(&a), ["start a", "start short", "end short"]);
    assert!(told(&a, "b").contains("the full test of work"));
    // The record counts whole seconds.
    std::thread::sleep(Duration::from_millis(1100));
    release(&a, "a");
    passes(&a, "a", first);
    passes(&a, "b", second);
    assert_eq!(log(&a)[3..], ["end a", "start b", "end b"]);
    let cost = fs::read_to_string(a.home.join(".local/state/slop/cost.jsonl")).unwrap();
    let rows: Vec<Value> = cost
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows.len(), 3);
    assert!(rows[2]["start"].as_i64() >= rows[1]["end"].as_i64());
}

#[test]
fn two_gates_for_one_place_run_together_and_none_passes_a_waiting_gate_for_both() {
    let a = repository("a", ONE, 601, None);
    let [b, late] = ["b", "late"].map(|n| repository(n, ONE, 601, Some(&a)));
    let full = repository("full", BOTH, 601, Some(&a));
    let gates = [(&a, "a"), (&b, "b")].map(|(w, name)| {
        hold(&a, name);
        (name, gate(w, name))
    });
    until("two tests", || has(&a, "start a") && has(&a, "start b"));
    let full = gate(&full, "full");
    until("gate for both", || waits(&a, "full"));
    let late = gate(&late, "late");
    until("late gate", || waits(&a, "late"));
    release(&a, "a");
    until("free place", || has(&a, "end a"));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(log(&a).len(), 3, "{:?}", log(&a));
    release(&a, "b");
    for (name, gate) in gates {
        passes(&a, name, gate);
    }
    passes(&a, "full", full);
    passes(&a, "late", late);
    let end = ["end b", "start full", "end full", "start late", "end late"];
    assert_eq!(log(&a)[3..], end);
}

#[test]
fn gates_of_both_kinds_started_together_all_end() {
    let first = repository("both1", BOTH, 601, None);
    let rest = [("one1", ONE), ("both2", BOTH), ("one2", ONE), ("one3", ONE)]
        .map(|(name, env)| (name, repository(name, env, 601, Some(&first))));
    fs::write(first.home.join("slow"), "").unwrap();
    let mut gates = vec![("both1", gate(&first, "both1"))];
    gates.extend(rest.iter().map(|(name, w)| (*name, gate(w, name))));
    for (name, gate) in gates {
        passes(&first, name, gate);
    }
    let mut open: Vec<String> = vec![];
    for line in log(&first) {
        let (what, name) = line.split_once(' ').unwrap();
        if what == "end" {
            open.retain(|n| n != name);
            continue;
        }
        open.push(name.into());
        let both = open.iter().any(|n| n.starts_with("both"));
        assert!(open.len() <= if both { 1 } else { 2 }, "{:?}", log(&first));
    }
}

#[test]
fn a_killed_gate_blocks_nobody_and_its_test_ends_before_the_next_one_starts() {
    let a = repository("a", BOTH, 601, None);
    let [b, c] = [("b", BOTH), ("c", ONE)].map(|(n, env)| repository(n, env, 601, Some(&a)));
    hold(&a, "a");
    hold(&a, "c");
    let mut first = gate(&a, "a");
    until("first test", || has(&a, "start a"));
    let mut second = gate(&b, "b");
    until("second gate", || waits(&a, "b"));
    // The third gate already waits when the first one dies.
    let third = gate(&c, "c");
    until("third gate", || waits(&a, "c"));
    let place = a.home.join(".local/state/slop/full-test-1.lock");
    until("record", || {
        fs::read_to_string(&place).unwrap().contains(r#""group":["#)
    });
    let left = group(&a, "a");
    assert!(running(left));
    let record: Value = serde_json::from_slice(&fs::read(&place).unwrap()).unwrap();
    let session = rustix::process::getsid(Some(left)).unwrap();
    assert_eq!(record["session"], session.as_raw_nonzero().get());
    for gate in [&mut second, &mut first] {
        kill_process(Pid::from_child(gate), Signal::KILL).unwrap();
        gate.wait().unwrap();
    }
    until("third test", || has(&a, "start c"));
    assert!(!running(left));
    release(&a, "c");
    passes(&a, "c", third);
    assert_eq!(log(&a), ["start a", "start c", "end c"]);
}

#[test]
fn only_the_leftover_of_an_ended_gate_is_ended() {
    let w = repository("a", BOTH, 601, None);
    let place = w.home.join(".local/state/slop/full-test-1.lock");
    fs::create_dir_all(place.parent().unwrap()).unwrap();
    let start = |pid: u32| {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let fields = stat.rsplit_once(") ").unwrap().1;
        fields.split(' ').nth(19).unwrap().to_owned()
    };
    let mut test = Command::new("sleep")
        .arg("300")
        .process_group(0)
        .spawn()
        .unwrap();
    let (me, id) = (std::process::id(), test.id());
    let session = rustix::process::getsid(Some(Pid::from_child(&test))).unwrap();
    let session = session.as_raw_nonzero().get();
    let old = "1";
    // The number of the test belongs to another process now, its gate still runs, no gate is known.
    for (gate, test_start) in [
        (json!([me, old]), old.into()),
        (json!([me, start(me)]), start(id)),
        (Value::Null, start(id)),
    ] {
        let row = json!({"test":"x","gate":gate,"group":[id, test_start],"session":session});
        fs::write(&place, row.to_string()).unwrap();
        fs::set_permissions(&place, fs::Permissions::from_mode(0o600)).unwrap();
        w.slop(&["spine", "gate"]);
        assert!(test.try_wait().unwrap().is_none(), "{row}");
    }
    let row = json!({"test":"x","gate":[me, old],"group":[id, start(id)]});
    fs::write(&place, row.to_string()).unwrap();
    // The stop waits until the group is gone, and only this test can reap it.
    let next = gate(&w, "a");
    assert!(!test.wait().unwrap().success());
    passes(&w, "a", next);
}

#[test]
fn a_leftover_whose_first_process_is_gone_is_ended_too() {
    let w = repository("a", BOTH, 601, None);
    let place = w.home.join(".local/state/slop/full-test-1.lock");
    fs::create_dir_all(place.parent().unwrap()).unwrap();
    let mut test = Command::new("sh")
        .args(["-c", "sleep 300 >/dev/null 2>&1 & echo $!; wait"])
        .stdout(std::process::Stdio::piped())
        .process_group(0)
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(test.stdout.take().unwrap()),
        &mut line,
    )
    .unwrap();
    let id = test.id();
    let stat = fs::read_to_string(format!("/proc/{id}/stat")).unwrap();
    let fields: Vec<_> = stat.rsplit_once(") ").unwrap().1.split(' ').collect();
    let (session, start): (i32, _) = (fields[3].parse().unwrap(), fields[19]);
    kill_process(Pid::from_child(&test), Signal::KILL).unwrap();
    test.wait().unwrap();
    let left = Pid::from_raw(id.try_into().unwrap()).unwrap();
    // The number could belong to a later group of another session, and an older gate records no session.
    for session in [json!(session + 1), Value::Null, json!(session)] {
        assert!(running(left), "{session}");
        let row = json!({"test":"x","gate":[std::process::id(), "1"],"group":[id, start],"session":session});
        fs::write(&place, row.to_string()).unwrap();
        fs::set_permissions(&place, fs::Permissions::from_mode(0o600)).unwrap();
        w.slop(&["spine", "gate"]);
    }
    assert!(!running(left), "{line} still runs");
}

#[test]
fn a_place_file_open_to_others_stops_the_gate_instead_of_a_wait_without_end() {
    let w = repository("a", BOTH, 601, None);
    let place = w.home.join(".local/state/slop/full-test-1.lock");
    fs::create_dir_all(place.parent().unwrap()).unwrap();
    fs::write(&place, "").unwrap();
    fs::set_permissions(&place, fs::Permissions::from_mode(0o666)).unwrap();
    let mut gate = gate(&w, "a");
    until("refusal", || {
        let out = fs::read_to_string(w.home.join("out-a")).unwrap();
        out.contains("no place for the full test")
    });
    assert!(!gate.wait().unwrap().success());
    assert!(log(&w).is_empty());
}

#[test]
fn a_test_that_cannot_be_ended_keeps_the_next_one_away() {
    let w = repository("a", BOTH, 601, None);
    let place = w.home.join(".local/state/slop/full-test-1.lock");
    fs::create_dir_all(place.parent().unwrap()).unwrap();
    // It ends at once, but its number stays until this test reaps it, like a process in a dead drive.
    let mut test = Command::new("sleep")
        .arg("300")
        .process_group(0)
        .spawn()
        .unwrap();
    let id = test.id();
    let stat = fs::read_to_string(format!("/proc/{id}/stat")).unwrap();
    let start = stat.rsplit_once(") ").unwrap().1.split(' ').nth(19);
    let row = json!({"test":"x","gate":[std::process::id(), "1"],"group":[id, start]});
    fs::write(&place, row.to_string()).unwrap();
    fs::set_permissions(&place, fs::Permissions::from_mode(0o600)).unwrap();
    w.fails(&["spine", "gate"], "cannot be ended");
    assert!(log(&w).is_empty());
    assert_eq!(fs::read_to_string(&place).unwrap(), row.to_string());
    test.wait().unwrap();
    passes(&w, "a", gate(&w, "a"));
}

#[test]
fn a_link_in_place_of_a_queue_file_is_refused_and_not_written() {
    let w = repository("a", BOTH, 601, None);
    let state = w.home.join(".local/state/slop");
    fs::create_dir_all(&state).unwrap();
    let mine = w.home.join("mine");
    fs::write(&mine, "text").unwrap();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../taskfiles/full-test.sh");
    for name in ["full-test.lock", "full-test-1.lock", "full-test-2.lock"] {
        std::os::unix::fs::symlink(&mine, state.join(name)).unwrap();
        w.fails(&["spine", "gate"], "no place for the full test");
        let out = w.cmd("sh").args([script, "touch", "ran"]).output().unwrap();
        assert!(!out.status.success(), "{name}");
        assert!(!w.repo.join("ran").exists() && log(&w).is_empty());
        assert_eq!(fs::read_to_string(&mine).unwrap(), "text", "{name}");
        fs::remove_file(state.join(name)).unwrap();
    }
    // A second name for a file of yours is as bad as a link.
    fs::set_permissions(&mine, fs::Permissions::from_mode(0o600)).unwrap();
    for name in ["full-test-1.lock", "full-test-2.lock"] {
        let _ = fs::remove_file(state.join(name));
        fs::hard_link(&mine, state.join(name)).unwrap();
        w.fails(&["spine", "gate"], "no place for the full test");
        let out = w.cmd("sh").args([script, "touch", "ran"]).output().unwrap();
        assert!(!out.status.success(), "{name}");
        assert!(!w.repo.join("ran").exists() && log(&w).is_empty());
        assert_eq!(fs::read_to_string(&mine).unwrap(), "text", "{name}");
        fs::remove_file(state.join(name)).unwrap();
    }
}

#[test]
fn a_gate_on_github_does_not_wait() {
    let a = repository("a", BOTH, 601, None);
    let b = repository("b", BOTH, 601, Some(&a));
    hold(&a, "a");
    let first = gate(&a, "a");
    until("first test", || has(&a, "start a"));
    let mut cmd = b.cmd(binary());
    cmd.args(["spine", "gate"]).env("GITHUB_ACTIONS", "true");
    let mut second = cmd
        .stdout(File::create(a.home.join("out-b")).unwrap())
        .spawn()
        .unwrap();
    until("second test", || has(&a, "end b"));
    assert!(!has(&a, "end a"));
    assert!(second.wait().unwrap().success());
    release(&a, "a");
    passes(&a, "a", first);
}

#[test]
fn a_version_that_changed_during_the_wait_is_not_tested() {
    let a = repository("a", BOTH, 601, None);
    let b = repository("b", BOTH, 601, Some(&a));
    hold(&a, "a");
    let first = gate(&a, "a");
    until("first test", || has(&a, "start a"));
    let mut second = gate(&b, "b");
    until("second gate", || waits(&a, "b"));
    fs::write(b.repo.join("change"), "other").unwrap();
    release(&a, "a");
    passes(&a, "a", first);
    assert!(!second.wait().unwrap().success());
    let out = fs::read_to_string(a.home.join("out-b")).unwrap();
    assert!(out.contains("candidate"), "{out}");
    assert_eq!(log(&a), ["start a", "end a"]);
}

#[test]
fn the_portable_task_takes_the_same_places_but_never_inside_a_gate_or_on_github() {
    let tasks = include_str!("../../../../taskfiles/check.yml");
    let task = tasks.split_once("  test:portable:\n").unwrap().1;
    let body = task.split_once("      - |\n").unwrap().1;
    let body: String = body
        .lines()
        .take_while(|l| l.is_empty() || l.starts_with("        "))
        .map(|l| format!("{}\n", l.trim_start_matches("        ")))
        .collect();
    let a = repository("a", ONE, 601, None);
    let test = r#"echo "start $NAME" >> "$HOME/log"
while test -e "$HOME/hold-$NAME"; do sleep 0.05; done
echo "end $NAME" >> "$HOME/log""#;
    script(&a.home.join("bin/cargo"), test);
    let portable = |name: &str, key: &str, value: &str| {
        let mut cmd = a.cmd("sh");
        cmd.current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        cmd.args(["-euc", &format!("umask 002\n{body}")]);
        cmd.env("NAME", name).env(key, value);
        cmd.stdout(File::create(a.home.join(format!("out-{name}"))).unwrap());
        cmd.stderr(File::create(a.home.join(format!("err-{name}"))).unwrap());
        cmd.spawn().unwrap()
    };
    // It comes first on a new computer, and a gate can use its files afterwards.
    passes(&a, "new", portable("new", "UNUSED", ""));
    hold(&a, "a");
    let first = gate(&a, "a");
    until("first test", || has(&a, "start a"));
    // A gate in the test of another gate does not wait for that one.
    let nested = repository("nested", BOTH, 601, Some(&a));
    let mut cmd = nested.cmd(binary());
    let out = cmd.args(["spine", "gate"]).env("SLOP_FULL_TEST", "1");
    ok(out.output().unwrap());
    assert!(inside(&a, "a") && inside(&a, "nested"));
    passes(&a, "inner", portable("inner", "SLOP_FULL_TEST", "1"));
    passes(&a, "ci", portable("ci", "GITHUB_ACTIONS", "true"));
    hold(&a, "hand");
    // Both kinds stand in one line, so the one that came first runs first.
    let early = repository("early", BOTH, 601, Some(&a));
    let early = gate(&early, "early");
    until("early gate", || waits(&a, "early"));
    let hand = portable("hand", "SLOP_FULL_TEST", "");
    until("test by hand", || {
        waits(&a, "hand") || has(&a, "start hand")
    });
    std::thread::sleep(Duration::from_millis(300));
    assert!(!has(&a, "start hand"), "{:?}", log(&a));
    release(&a, "a");
    passes(&a, "a", first);
    passes(&a, "early", early);
    until("test by hand", || has(&a, "start hand"));
    let order: Vec<_> = log(&a).into_iter().rev().take(3).collect();
    assert_eq!(order, ["start hand", "end early", "start early"]);
    let next = gate(&a, "next");
    until("gate behind it", || waits(&a, "next"));
    assert!(told(&a, "next").contains("test:portable"));
    release(&a, "hand");
    passes(&a, "hand", hand);
    passes(&a, "next", next);
    // It starts nothing beside the test of a killed gate and leaves the end of that test to a gate.
    hold(&a, "a");
    let mut killed = gate(&a, "a");
    let starts = || log(&a).iter().filter(|l| *l == "start a").count();
    until("test of the next gate", || starts() == 3);
    let left = group(&a, "a");
    let place = a.home.join(".local/state/slop/full-test-1.lock");
    until("record", || {
        fs::read_to_string(&place).unwrap().contains(r#""group":["#)
    });
    kill_process(Pid::from_child(&killed), Signal::KILL).unwrap();
    killed.wait().unwrap();
    let mut refused = portable("refused", "SLOP_FULL_TEST", "");
    assert!(!refused.wait().unwrap().success());
    assert!(told(&a, "refused").contains("test of a killed gate still runs"));
    assert!(running(left) && !has(&a, "start refused"));
    passes(&a, "nested", gate(&nested, "nested"));
    assert!(!running(left));
}
