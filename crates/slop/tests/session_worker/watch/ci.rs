use super::*;

const PROVIDER: &[u8] = br#"#!/bin/sh
set -eu
cd "$HOME"
case "$5 $6" in
    "GET "*"/actions/runs?"*) printf '{"workflow_runs":[%s]}\n' "$(cat ci-run)" ;;
    "GET "*"/pipelines?"*) cat pipelines ;;
    "GET "*"/jobs"*) cat jobs ;;
    "GET "*"/actions/runs/"*)
        if [ -f preflight ]; then mv preflight ci-run; fi
        cat ci-run ;;
    "POST "*"/cancel"|"POST "*"/rerun")
        op=${6##*/}
        prefix=${6%/*}
        # The test goes on when it sees this line, so move the file first.
        mv "$op" ci-run
        echo "$op ${prefix##*/}" >> writes
        echo '{}' ;;
    *) echo "$*" >> writes; exit 1 ;;
esac
"#;
fn repo(timer: &mut Timer, name: &str, shipping: &str, remote: &str) -> String {
    let w = timer.world;
    let path = w.home.join(name);
    private_dir(&path);
    let git = |args: &[&str]| {
        let out = w
            .command("git")
            .current_dir(&path)
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-b", "task-1"]);
    git(&["remote", "add", "origin", remote]);
    if shipping == "deny" {
        git(&["remote", "set-url", "origin", "../upstream.git"]);
        git(&["remote", "set-url", "--push", "origin", remote]);
    }
    fs::write(path.join("README.md"), "hi\n").unwrap();
    git(&["add", "README.md"]);
    git(&["commit", "-m", "init"]);
    let head = git(&["rev-parse", "HEAD"]);
    fs::write(
        path.join(format!("{name}-NOTES.md")),
        "Context recovery owner: host:local\n- Waiting on: CI\n",
    )
    .unwrap();
    let config = path.join(".git/slopmeister-config");
    private_dir(&config);
    save(&config.join("state.json"),&json!({"version":3,"worktree":path,"directory":false,"proof_owner":null,"shipping":shipping,"ship_target":{"branch":"task-1","remote":remote}})).unwrap();
    timer.work = path;
    timer.record = json!({"truncated":false,"worktrees":[{"path":timer.work,"agents":[{"agentType":"codex","orcaSessionId":SESSION,"hasLivePty":true,"state":"done","agentWait":null,"lastAssistantMessage":"waiting on CI","stateStartedAt":ms(1).parse::<u64>().unwrap()}]}]});
    head
}
fn github(home: &Path, id: u64, head: &str, started: bool, attempt: u32) {
    let ts = iso(if attempt == 2 && started { 1 } else { 12 });
    let mut run = json!({"id":id,"status":if started && attempt==2{"in_progress"}else{"queued"},"conclusion":null,"run_attempt":attempt,"head_branch":"task-1","head_sha":head,"created_at":iso(17),"run_started_at":ts,"repository":{"full_name":"Ellebam/slop-meister"},"head_repository":{"full_name":"Ellebam/slop-meister"}});
    save(&home.join("ci-run"), &run).unwrap();
    let job = if started {
        json!({"status":"in_progress","created_at":ts,"started_at":ts,"runner_id":9,"runner_name":"r1","steps":[{"name":"test"}]})
    } else {
        json!({"status":"queued","created_at":ts,"started_at":ts,"runner_id":0,"runner_name":null,"steps":[]})
    };
    save(&home.join("jobs"), &json!({"total_count":1,"jobs":[job]})).unwrap();
    run["status"] = "completed".into();
    run["conclusion"] = "cancelled".into();
    save(&home.join("cancel"), &run).unwrap();
    run["status"] = "queued".into();
    run["conclusion"] = Value::Null;
    run["run_attempt"] = 2.into();
    run["run_started_at"] = iso(1).into();
    save(&home.join("rerun"), &run).unwrap();
}

#[test]
fn restart_once_then_alert_and_clear() {
    let w = World::new();
    let home = &w.home;
    let mut timer = Timer::new(&w);
    for tool in ["gh", "glab"] {
        write_file(&home.join("fake-bin").join(tool), PROVIDER, 0o700);
    }
    let remote = "git@github.com:Ellebam/slop-meister.git";
    let head = repo(&mut timer, "ci-gh", "allow", remote);
    let activity = timer.activity();
    assert_eq!(activity["waiting"], true);
    assert_eq!(activity["ci"]["shipping"], true);
    assert_eq!(activity["ci"]["head"], head);
    let stalls = timer.folder.join("stalls.json");
    let due = timer.folder.join("due.json");
    let writes = || fs::read_to_string(home.join("writes")).unwrap_or_default();
    let expected = "cancel 1001\nrerun 1001\n";
    github(home, 1001, &head, false, 1);
    timer.arm("0");
    wait(|| writes() == expected);
    assert!(!due.exists());
    let index = |v: &Value| {
        v["workers"][0]["stall"]
            .as_array()
            .and_then(|a| a.iter().position(|e| e.get("runs").is_some()))
    };
    wait(|| {
        let v = load::<Value>(&stalls).unwrap_or_default();
        index(&v).is_some_and(|i| {
            v["workers"][0]["stall"][i]["runs"]["1001"]["restarted_at"].is_number()
        })
    });
    let mut data: Value = load(&stalls).unwrap();
    let i = index(&data).unwrap();
    data["workers"][0]["stall"][i]["runs"]["1001"]["restarted_at"] =
        ms(11).parse::<u64>().unwrap().into();
    save(&stalls, &data).unwrap();
    github(home, 1001, &head, false, 2);
    timer.arm("1");
    let alert = timer.due();
    assert_eq!(alert["workers"].as_array().unwrap().len(), 1);
    assert_eq!(alert["workers"][0]["review"], "ci-stalled");
    assert_eq!(alert["workers"][0]["runs"][0]["id"], 1001);
    assert_eq!(
        alert["workers"][0]["runs"][0]["reason"],
        "restarted-stalled"
    );
    assert_eq!(writes(), expected);
    github(home, 1001, &head, true, 2);
    timer.arm("2");
    wait(|| !due.exists());
    timer.stop();
    fs::write(home.join("writes"), "").unwrap();
    github(home, 2001, &head, true, 1);
    let before = fs::read(&stalls).unwrap();
    timer.arm("0");
    wait(|| fs::read(&stalls).unwrap() != before);
    assert!(!due.exists());
    timer.stop();

    // A job starting during preflight and an external cancellation grant no retry.
    github(home, 2003, &head, false, 1);
    let mut running: Value = load(&home.join("ci-run")).unwrap();
    running["status"] = "in_progress".into();
    let preflight = home.join("preflight");
    save(&preflight, &running).unwrap();
    timer.arm("0");
    wait(|| !preflight.exists());
    fs::rename(home.join("cancel"), home.join("ci-run")).unwrap();
    timer.arm("1");
    thread::sleep(Duration::from_secs(2));
    timer.stop();
    assert_eq!(writes(), "");

    let denied = repo(&mut timer, "ci-deny", "deny", remote);
    github(home, 2002, &denied, false, 1);
    timer.arm("0");
    let row = &timer.due()["workers"][0];
    assert_eq!(row["review"], "ci-stalled");
    assert_eq!(row["runs"][0]["reason"], "shipping-denied");
    timer.stop();
    let gitlab = repo(
        &mut timer,
        "ci-gl",
        "allow",
        "https://gitlab.example.test/team/repo.git",
    );
    save(
        &home.join("pipelines"),
        &json!([{"id":3001,"ref":"task-1","sha":gitlab,"status":"pending","created_at":iso(12)}]),
    )
    .unwrap();
    save(
        &home.join("jobs"),
        &json!([{"id":4001,"status":"pending","started_at":null}]),
    )
    .unwrap();
    timer.arm("0");
    let row = &timer.due()["workers"][0];
    assert_eq!(row["review"], "ci-stalled");
    assert_eq!(row["runs"][0]["reason"], "gitlab");
    timer.stop();
    assert_eq!(writes(), "");
}
