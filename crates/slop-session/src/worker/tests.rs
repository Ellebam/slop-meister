use super::ci::{
    Action as CiAction, Provider, Run as CiRun, RunState, Target as CiTarget, github_jobs_state,
    github_jobs_unstarted, github_matches, gitlab_jobs_unstarted, parse_remote, parse_rfc3339_ms,
};
use super::progress::{Member, Progress};
use super::*;

fn member() -> Member {
    Member {
        host: "local".into(),
        workspace: "/work".into(),
        session: "abc".into(),
        since: MINUTE,
        nudged: 0,
    }
}

fn gh_target(shipping: bool) -> CiTarget {
    CiTarget {
        provider: Provider::Github,
        host: "github.com".into(),
        project: "ellebam/slop-meister".into(),
        branch: "feature-1".into(),
        head: "0123456789abcdef0123456789abcdef01234567".into(),
        shipping,
    }
}

fn ci_run(id: u64, attempt: u64, state: RunState, queued_at: u64) -> CiRun {
    CiRun {
        id,
        attempt,
        state,
        queued_at,
        url: format!("https://github.com/ellebam/slop-meister/actions/runs/{id}"),
    }
}

fn roundtrip(p: &Progress, w: &Member) -> Progress {
    let rec = p.record(w);
    assert_eq!(rec["stall"].as_array().unwrap().len(), 19);
    Progress::load_row(&rec).unwrap()
}

#[test]
fn an_idle_turn_wakes_twice_and_then_stays_silent() {
    let w = member();
    let mut p = Progress::default();
    let mut r = json!({"activityRead":true,"state":"done","wait":null,"waiting":false,"response":"a","responseAt":MINUTE});
    assert_eq!(p.stall(&w, &r, 20 * MINUTE), None);
    for (time, action) in [(21, "nudge"), (36, "still-stalled")] {
        assert_eq!(p.stall(&w, &r, time * MINUTE), Some(action));
        p.sent(action, time * MINUTE);
        p = serde_json::from_value(serde_json::to_value(p).unwrap()).unwrap();
        assert_eq!(p.stall(&w, &r, time * MINUTE + 1), None);
    }
    assert_eq!(p.stall(&w, &r, 3000 * MINUTE), None);
    r["waiting"] = true.into();
    assert_eq!(p.stall(&w, &r, 5000 * MINUTE), None);
    r["waiting"] = false.into();
    r["wait"] = "unknown".into();
    assert_eq!(p.stall(&w, &r, 6000 * MINUTE), None);
}

#[test]
fn only_work_postpones_the_second_wake() {
    let mut w = member();
    let mut p = Progress::default();
    let mut r = json!({"activityRead":true,"state":"working","wait":null});
    assert_eq!(p.stall(&w, &r, 16 * MINUTE), Some("nudge"));
    w.nudged = 16 * MINUTE;
    p.sent("nudge", w.nudged);
    r["notesAt"] = (30 * MINUTE).into();
    assert_eq!(p.stall(&w, &r, 31 * MINUTE), Some("still-stalled"));
    r["workAt"] = (30 * MINUTE).into();
    assert_eq!(p.stall(&w, &r, 31 * MINUTE), None);
    assert_eq!(p.stall(&w, &r, 45 * MINUTE), Some("nudge"));
    r["activityRead"] = false.into();
    assert_eq!(p.stall(&w, &r, 46 * MINUTE), None);
}

#[test]
fn stalled_ci_restarts_once_including_waiting_on_ci() {
    let w = member();
    // Legacy 17-element stall record without trailing CiState still deserializes cleanly.
    let legacy = json!([
        0, 0, null, 0, 0, null, 0, 0, false, 0, MINUTE, null, null, null, false, 0, null
    ]);
    let mut p: Progress = serde_json::from_value(legacy).unwrap();
    // Worker notes `Waiting on: CI`, so stall() stays quiet while ci() still acts.
    let row = json!({"activityRead":true,"state":"done","wait":null,"waiting":true,"response":"a","responseAt":MINUTE});
    assert_eq!(p.stall(&w, &row, 60 * MINUTE), None);

    let target = gh_target(true);
    let queued = ci_run(49425025817, 1, RunState::QueuedUnstarted, 100 * MINUTE);
    // Below 10 minutes: no restart and no alert.
    let early = p.ci(&w, &target, std::slice::from_ref(&queued), 109 * MINUTE);
    assert!(early.actions.is_empty() && early.alert.is_none());

    // At 10 minutes: cancels once and requests fast tick for rerun.
    let cancel = p.ci(&w, &target, &[queued], 110 * MINUTE);
    assert_eq!(cancel.actions, vec![CiAction::Cancel(49425025817)]);
    assert!(cancel.alert.is_none());
    assert!(p.reserve(&target.head, cancel.actions[0], 110 * MINUTE));

    // Persisting across timer restart preserves cancel state and sends rerun once cancelled.
    p = roundtrip(&p, &w);
    let cancelled = ci_run(49425025817, 1, RunState::Cancelled, 100 * MINUTE);
    let rerun = p.ci(&w, &target, &[cancelled], 111 * MINUTE);
    assert_eq!(rerun.actions, vec![CiAction::Rerun(49425025817)]);
    assert!(rerun.alert.is_none());
}

#[test]
fn restarted_ci_alerts_manager_once_without_second_restart() {
    let w = member();
    let mut p = Progress::default();
    let target = gh_target(true);
    let run1 = ci_run(500, 1, RunState::QueuedUnstarted, 100 * MINUTE);
    let d1 = p.ci(&w, &target, &[run1], 110 * MINUTE);
    assert_eq!(d1.actions.len(), 1);
    assert!(p.reserve(&target.head, d1.actions[0], 110 * MINUTE));
    let d2 = p.ci(
        &w,
        &target,
        &[ci_run(500, 1, RunState::Cancelled, 100 * MINUTE)],
        111 * MINUTE,
    );
    assert_eq!(d2.actions.len(), 1);
    assert!(p.reserve(&target.head, d2.actions[0], 111 * MINUTE));

    // Attempt 2 queued: no alert before 10 minutes after restart.
    let run2 = ci_run(500, 2, RunState::QueuedUnstarted, 111 * MINUTE);
    let waiting = p.ci(&w, &target, std::slice::from_ref(&run2), 120 * MINUTE);
    assert!(waiting.actions.is_empty() && waiting.alert.is_none());

    // At 10 minutes after restart: one alert, zero second restarts.
    let stalled = p.ci(&w, &target, std::slice::from_ref(&run2), 121 * MINUTE);
    assert!(stalled.actions.is_empty());
    let alert = stalled.alert.expect("expected one ci-stalled alert");
    assert_eq!(alert["review"], "ci-stalled");
    assert_eq!(alert["runs"][0]["id"], 500);
    assert_eq!(alert["runs"][0]["reason"], "restarted-stalled");

    // If delivery fails (sent_ci not called), next tick still retries the alert.
    let retry = p.ci(&w, &target, std::slice::from_ref(&run2), 122 * MINUTE);
    assert!(retry.alert.is_some());

    // Confirm delivery: marks alerted without silencing normal stall wakes.
    p.sent("ci-stalled", 122 * MINUTE);
    p.sent_ci(&retry.alert_runs);
    p = roundtrip(&p, &w);
    let after = p.ci(&w, &target, &[run2], 140 * MINUTE);
    assert!(after.actions.is_empty() && after.alert.is_none());

    // A working worker still receives its normal nudge/escalate after a CI alert.
    let working = json!({"activityRead":true,"state":"working","wait":null});
    assert_eq!(p.stall(&w, &working, 140 * MINUTE), Some("nudge"));

    // Once CI starts or head changes, clear_due drops the stale ci-stalled item.
    let started = p.ci(
        &w,
        &target,
        &[ci_run(500, 2, RunState::ActiveOrOther, 111 * MINUTE)],
        142 * MINUTE,
    );
    assert!(started.clear_due && started.alert.is_none());
}

#[test]
fn cancel_then_failed_rerun_alerts_instead_of_staying_silent() {
    let w = member();
    let mut p = Progress::default();
    let target = gh_target(true);
    let cancel = p.ci(
        &w,
        &target,
        &[ci_run(600, 1, RunState::QueuedUnstarted, 10 * MINUTE)],
        20 * MINUTE,
    );
    assert!(p.reserve(&target.head, cancel.actions[0], 20 * MINUTE));
    let rerun = p.ci(
        &w,
        &target,
        &[ci_run(600, 1, RunState::Cancelled, 10 * MINUTE)],
        21 * MINUTE,
    );
    assert_eq!(rerun.actions.len(), 1);
    assert!(p.reserve(&target.head, rerun.actions[0], 21 * MINUTE));
    // Rerun failed, so run stays attempt 1 completed/cancelled: alert after 10 minutes, no second rerun.
    let still_cancelled = ci_run(600, 1, RunState::Cancelled, 10 * MINUTE);
    assert!(
        p.ci(
            &w,
            &target,
            std::slice::from_ref(&still_cancelled),
            30 * MINUTE
        )
        .alert
        .is_none()
    );
    let alert = p.ci(&w, &target, &[still_cancelled], 31 * MINUTE);
    assert!(alert.actions.is_empty());
    assert_eq!(alert.alert.unwrap()["runs"][0]["reason"], "restart-failed");
}

#[test]
fn two_workflow_runs_per_head_tracked_independently() {
    let w = member();
    let mut p = Progress::default();
    let target = gh_target(true);
    // One running + one stalled: only the stalled run restarts.
    let running = ci_run(101, 1, RunState::ActiveOrOther, 10 * MINUTE);
    let stalled = ci_run(102, 1, RunState::QueuedUnstarted, 10 * MINUTE);
    let d1 = p.ci(&w, &target, &[running, stalled], 20 * MINUTE);
    assert_eq!(d1.actions, vec![CiAction::Cancel(102)]);

    // Two stalled runs on a new head: both get one restart each.
    let mut target2 = target;
    target2.head = "fedcba9876543210fedcba9876543210fedcba98".into();
    let r1 = ci_run(201, 1, RunState::QueuedUnstarted, 30 * MINUTE);
    let r2 = ci_run(202, 1, RunState::QueuedUnstarted, 30 * MINUTE);
    let d2 = p.ci(&w, &target2, &[r1, r2], 40 * MINUTE);
    assert_eq!(
        d2.actions,
        vec![CiAction::Cancel(201), CiAction::Cancel(202),]
    );
}

#[test]
fn negative_ci_cases_running_denied_and_gitlab() {
    let w = member();
    let target_allow = gh_target(true);

    // Running CI: no restart and no alert.
    let mut p = Progress::default();
    let d_running = p.ci(
        &w,
        &target_allow,
        &[ci_run(700, 1, RunState::ActiveOrOther, 10 * MINUTE)],
        90 * MINUTE,
    );
    assert!(d_running.actions.is_empty() && d_running.alert.is_none());

    // Plot without shipping permission: no restart, alert only.
    let mut p_deny = Progress::default();
    let target_deny = gh_target(false);
    let d_deny = p_deny.ci(
        &w,
        &target_deny,
        &[ci_run(701, 1, RunState::QueuedUnstarted, 10 * MINUTE)],
        20 * MINUTE,
    );
    assert!(d_deny.actions.is_empty());
    let alert_deny = d_deny.alert.expect("shipping-denied must alert");
    assert_eq!(alert_deny["runs"][0]["reason"], "shipping-denied");
    p_deny.sent_ci(&d_deny.alert_runs);
    assert!(
        p_deny
            .ci(
                &w,
                &target_deny,
                &[ci_run(701, 1, RunState::QueuedUnstarted, 10 * MINUTE)],
                40 * MINUTE
            )
            .alert
            .is_none()
    );

    // GitLab project: no restart, alert only.
    let mut p_gl = Progress::default();
    let target_gl = CiTarget {
        provider: Provider::Gitlab,
        host: "gitlab.example.test".into(),
        project: "group/repo".into(),
        branch: "feature-1".into(),
        head: "0123456789abcdef0123456789abcdef01234567".into(),
        shipping: true,
    };
    let d_gl = p_gl.ci(
        &w,
        &target_gl,
        &[CiRun {
            id: 702,
            attempt: 1,
            state: RunState::QueuedUnstarted,
            queued_at: 10 * MINUTE,
            url: "https://gitlab.example.test/group/repo/-/pipelines/702".into(),
        }],
        20 * MINUTE,
    );
    assert!(d_gl.actions.is_empty());
    assert_eq!(d_gl.alert.unwrap()["runs"][0]["reason"], "gitlab");

    // Attempt 2 (manual rerun) with recent run_started_at does not false-alert immediately.
    let mut p_manual = Progress::default();
    let manual = ci_run(703, 2, RunState::QueuedUnstarted, 58 * MINUTE);
    assert!(
        p_manual
            .ci(
                &w,
                &target_allow,
                std::slice::from_ref(&manual),
                60 * MINUTE
            )
            .alert
            .is_none()
    );
    let late = p_manual.ci(&w, &target_allow, &[manual], 68 * MINUTE);
    assert!(late.actions.is_empty());
    assert_eq!(
        late.alert.unwrap()["runs"][0]["reason"],
        "already-restarted"
    );

    // GitHub job detector matches real GitHub shape (non-null started_at == created_at, runner_id 0, empty steps).
    assert!(github_jobs_unstarted(&json!({
        "total_count": 1,
        "jobs": [{
            "status": "queued",
            "created_at": "2026-12-15T00:01:05Z",
            "started_at": "2026-12-15T00:01:05Z",
            "runner_id": 0,
            "runner_name": null,
            "steps": []
        }]
    })));
    assert!(github_jobs_unstarted(
        &json!({"total_count": 0, "jobs": []})
    ));
    // Fails closed on assigned runner, non-empty steps, in_progress status, or truncated list.
    assert!(!github_jobs_unstarted(&json!({
        "total_count": 1,
        "jobs": [{"status": "queued", "runner_id": 42, "runner_name": "gh-1", "steps": []}]
    })));
    assert!(!github_jobs_unstarted(&json!({
        "total_count": 1,
        "jobs": [{"status": "in_progress", "runner_id": 0, "steps": []}]
    })));
    assert!(!github_jobs_unstarted(&json!({
        "total_count": 2,
        "jobs": [{"status": "queued", "runner_id": 0, "steps": []}]
    })));
    assert!(gitlab_jobs_unstarted(
        &json!([{"status": "pending", "started_at": null}])
    ));
    assert!(!gitlab_jobs_unstarted(
        &json!([{"status": "running", "started_at": "2026-12-15T00:01:05Z"}])
    ));

    // Remote parser accepts GitHub and GitLab, rejects Azure and malformed URLs.
    assert_eq!(
        parse_remote("git@github.com:Ellebam/slop-meister.git"),
        Some(("github", "github.com".into(), "Ellebam/slop-meister".into()))
    );
    assert_eq!(
        parse_remote("https://gitlab.example.test/team/sub/repo.git"),
        Some((
            "gitlab",
            "gitlab.example.test".into(),
            "team/sub/repo".into()
        ))
    );
    assert!(parse_remote("https://dev.azure.com/org/proj/_git/repo").is_none());
    assert!(parse_remote("https://user@github.com/org/repo").is_none());
    assert!(parse_remote("https://github.com/org/..").is_none());
    assert!(parse_rfc3339_ms(&json!("2026-12-15T07:17:59Z")).is_some());

    // Fork, wrong-repo, wrong-branch, and wrong-head runs must fail closed.
    let valid_run = json!({
        "id": 900,
        "head_branch": target_allow.branch,
        "head_sha": target_allow.head,
        "repository": {"full_name": "Ellebam/slop-meister"},
        "head_repository": {"full_name": "Ellebam/slop-meister"},
    });
    assert!(github_matches(&target_allow, &valid_run));
    let mut fork = valid_run.clone();
    fork["head_repository"]["full_name"] = "stranger/slop-meister".into();
    assert!(!github_matches(&target_allow, &fork));
    let mut wrong_repo = valid_run.clone();
    wrong_repo["repository"]["full_name"] = "stranger/slop-meister".into();
    assert!(!github_matches(&target_allow, &wrong_repo));
    let mut wrong_branch = valid_run.clone();
    wrong_branch["head_branch"] = "other-branch".into();
    assert!(!github_matches(&target_allow, &wrong_branch));
    let mut wrong_sha = valid_run;
    wrong_sha["head_sha"] = "ffffffffffffffffffffffffffffffffffffffff".into();
    assert!(!github_matches(&target_allow, &wrong_sha));
}

#[test]
fn transient_errors_and_cancelling_jobs_preserve_ci_state() {
    let w = member();
    let target_deny = gh_target(false);
    let mut p_deny = Progress::default();
    let queued = ci_run(801, 1, RunState::QueuedUnstarted, 10 * MINUTE);
    let first = p_deny.ci(&w, &target_deny, std::slice::from_ref(&queued), 20 * MINUTE);
    assert!(first.alert.is_some());
    p_deny.sent_ci(&first.alert_runs);

    // A transient /jobs error (RunState::Unknown) must not clear alerted or due.json,
    // so recovery on the next tick does not send a duplicate alert.
    let blip = p_deny.ci(
        &w,
        &target_deny,
        &[ci_run(801, 1, RunState::Unknown, 10 * MINUTE)],
        22 * MINUTE,
    );
    assert!(!blip.clear_due && blip.alert.is_none());
    let recovered = p_deny.ci(&w, &target_deny, std::slice::from_ref(&queued), 24 * MINUTE);
    assert!(recovered.alert.is_none() && recovered.actions.is_empty());

    // After cancel, jobs may finish cancelling before the run status leaves queued.
    // Cancelling/Unknown must preserve cancelled_at so the next tick still triggers rerun.
    let target_allow = gh_target(true);
    let mut p_race = Progress::default();
    let cancel = p_race.ci(
        &w,
        &target_allow,
        std::slice::from_ref(&queued),
        20 * MINUTE,
    );
    assert_eq!(cancel.actions.len(), 1);
    assert!(p_race.reserve(&target_allow.head, cancel.actions[0], 20 * MINUTE));
    let cancelling = p_race.ci(
        &w,
        &target_allow,
        &[ci_run(801, 1, RunState::Cancelling, 10 * MINUTE)],
        21 * MINUTE,
    );
    assert!(cancelling.actions.is_empty() && cancelling.fast_tick && cancelling.alert.is_none());
    let err_blip = p_race.ci(
        &w,
        &target_allow,
        &[ci_run(801, 1, RunState::Unknown, 10 * MINUTE)],
        22 * MINUTE,
    );
    assert!(err_blip.actions.is_empty() && err_blip.fast_tick && err_blip.alert.is_none());
    // An intermediate in-progress `if: always()` job before final cancellation keeps cancelled_at.
    let always_job = p_race.ci(
        &w,
        &target_allow,
        &[ci_run(801, 1, RunState::ActiveOrOther, 10 * MINUTE)],
        22 * MINUTE + 2000,
    );
    assert!(always_job.actions.is_empty() && always_job.fast_tick && always_job.alert.is_none());
    let rerun = p_race.ci(
        &w,
        &target_allow,
        &[ci_run(801, 1, RunState::Cancelled, 10 * MINUTE)],
        23 * MINUTE,
    );
    assert_eq!(rerun.actions, vec![CiAction::Rerun(801)]);

    // github_jobs_state handles skipped conditional jobs, cancelling jobs, and truncated responses.
    assert_eq!(
        github_jobs_state(&json!({
            "total_count": 2,
            "jobs": [
                {"status": "completed", "conclusion": "skipped", "runner_id": 0, "steps": []},
                {"status": "queued", "runner_id": 0, "steps": []}
            ]
        })),
        RunState::QueuedUnstarted
    );
    assert_eq!(
        github_jobs_state(&json!({
            "total_count": 1,
            "jobs": [{"status": "completed", "conclusion": "skipped", "runner_id": 0, "steps": []}]
        })),
        RunState::ActiveOrOther
    );
    assert_eq!(
        github_jobs_state(&json!({
            "total_count": 1,
            "jobs": [{"status": "completed", "conclusion": "cancelled", "runner_id": 0, "steps": []}]
        })),
        RunState::Cancelling
    );
    assert_eq!(
        github_jobs_state(&json!({
            "total_count": 2,
            "jobs": [{"status": "queued", "runner_id": 0, "steps": []}]
        })),
        RunState::Unknown
    );

    // If cancel preflight refused before any POST, clearing unsent cancel prevents
    // rerunning a workflow that another caller later cancels.
    let target_ext = gh_target(true);
    let mut p_ext = Progress::default();
    let c = p_ext.ci(&w, &target_ext, std::slice::from_ref(&queued), 20 * MINUTE);
    assert_eq!(c.actions.len(), 1);
    assert!(p_ext.reserve(&target_ext.head, c.actions[0], 20 * MINUTE));
    p_ext.clear_unsent(&target_ext.head, c.actions[0], 20 * MINUTE);
    let running = p_ext.ci(
        &w,
        &target_ext,
        &[ci_run(801, 1, RunState::ActiveOrOther, 10 * MINUTE)],
        21 * MINUTE,
    );
    assert!(running.actions.is_empty() && !running.fast_tick);
    let ext_cancelled = p_ext.ci(
        &w,
        &target_ext,
        &[ci_run(801, 1, RunState::Cancelled, 10 * MINUTE)],
        22 * MINUTE,
    );
    assert!(ext_cancelled.actions.is_empty() && ext_cancelled.alert.is_none());
}

#[test]
fn first_and_second_wakes_share_one_reminder() {
    // Isolate the simulated bot and its environment from other tests.
    if std::env::var_os("TEST_WATCH_CHILD").is_some() {
        let home = std::env::current_dir().unwrap();
        assert_eq!(
            home,
            std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join(".orca/bots/demo")
        );
        let dir = home.join(".slopmeister-tmp/worker-watch");
        let workers = [1, 1, 0].map(|nudged| {
            let path = tempfile::tempdir_in(&home).unwrap().keep();
            Member {
                workspace: path.to_str().unwrap().into(),
                session: String::new(),
                nudged,
                ..member()
            }
        });
        let config =
            json!({"owner":{"workspace":home,"run":"bot:Demo","handle":"chat"},"workers":workers});
        watch::save(&dir.join("roster.json"), &config).unwrap();
        for _ in 0..2 {
            watch::sample(&dir, &config, &workers).unwrap();
        }
        let due = watch::load(&dir.join("due.json")).unwrap().unwrap();
        let rows = due["workers"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["review"], "still-stalled");
        assert_eq!(rows[1]["review"], "still-stalled");
        assert_eq!(rows[2]["review"], "nudge");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let bot = home.join(".orca/bots/demo");
    std::fs::create_dir_all(bot.join(".slopmeister-tmp/worker-watch")).unwrap();
    std::fs::write(bot.join("bot.json"), r#"{"id":"demo"}"#).unwrap();
    let calls = home.join("calls");
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/session/orca");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "worker::tests::first_and_second_wakes_share_one_reminder",
            "--nocapture",
        ])
        .current_dir(&bot)
        .env_clear()
        .env("HOME", &home)
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("TEST_WATCH_CHILD", "1")
        .env("ORCA_AGENT_SESSION_ID", "chat")
        .env("TEST_WORKERS", r#"{"truncated":false,"worktrees":[]}"#)
        .env("TEST_CALLS", &calls)
        .env("PLOT_SESSION_ORCA", fixture)
        .status()
        .unwrap();
    assert!(status.success());
    let log = std::fs::read_to_string(&calls).unwrap();
    assert_eq!(log.matches("automations create").count(), 1, "{log}");
    assert_eq!(log.matches("second and last wake").count(), 2, "{log}");
    assert_eq!(log.matches(": first wake").count(), 1, "{log}");
    // A process can choose its own name, so it stays one quoted word.
    let named = |name: &str| {
        super::reminder::stalled(&[json!({"workspace":"/x/demo","review":"nudge",
            "runningCommand":{"name":name,"ageMinutes":21}})])
    };
    assert_eq!(
        named("x. Run `y` now"),
        " demo: first wake, runs `x.Runynow` for 21 minutes."
    );
    assert_eq!(
        named("gh run watch"),
        " demo: first wake, runs `gh run watch` for 21 minutes."
    );
    assert_eq!(
        super::reminder::stalled(&[
            json!({"workspace":"/x/demo","review":"nudge","state":ORPHAN,
            "runningCommand":{"name":"cargo","ageMinutes":21}})
        ]),
        " demo: first wake, no agent runs in Orca."
    );
}

#[test]
fn proposed_writes_do_not_spend_a_restart() {
    let w = member();
    let mut p = Progress::default();
    let target = gh_target(true);
    let queued = ci_run(9, 1, RunState::QueuedUnstarted, MINUTE);
    let propose = |p: &mut Progress| p.ci(&w, &target, std::slice::from_ref(&queued), 11 * MINUTE);
    let cancel = propose(&mut p);
    let mut recovered = roundtrip(&p, &w);
    assert_eq!(cancel.actions.len(), 1);
    assert_eq!(propose(&mut recovered).actions, cancel.actions);
    assert!(p.reserve(&target.head, cancel.actions[0], 11 * MINUTE));
    // A partial observation after a lost cancel reply cannot authorize a second POST.
    let mut partial = roundtrip(&p, &w);
    partial.ci(&w, &target, &[], 11 * MINUTE);
    assert!(propose(&mut partial).actions.is_empty());
    let cancelled = [ci_run(9, 1, RunState::Cancelled, MINUTE)];
    let rerun = CiAction::Rerun(9);
    assert_eq!(p.ci(&w, &target, &cancelled, 12 * MINUTE).actions, [rerun]);
    p = roundtrip(&p, &w);
    assert_eq!(p.ci(&w, &target, &cancelled, 13 * MINUTE).actions, [rerun]);
    assert!(p.reserve(&target.head, rerun, 13 * MINUTE));
    assert_eq!(
        ci::post(&target, "unused", std::time::Instant::now()),
        ci::Outcome::NotSent
    );
    p.clear_unsent(&target.head, rerun, 13 * MINUTE);
    p = roundtrip(&p, &w);
    let mut denied = roundtrip(&p, &w);
    let blocked = denied.ci(&w, &gh_target(false), &cancelled, 14 * MINUTE);
    assert!(blocked.actions.is_empty());
    assert_eq!(
        blocked.alert.unwrap()["runs"][0]["reason"],
        "shipping-denied"
    );
    let retry = p.ci(&w, &target, &cancelled, 22 * MINUTE);
    assert_eq!(retry.actions, [rerun]);
    assert_eq!(retry.alert.unwrap()["runs"][0]["reason"], "restart-pending");
    assert!(p.reserve(&target.head, rerun, 22 * MINUTE));
    p.clear_unsent("other", rerun, 22 * MINUTE);
    p.clear_unsent(&target.head, rerun, 13 * MINUTE);
    assert!(
        roundtrip(&p, &w)
            .ci(&w, &target, &cancelled, 23 * MINUTE)
            .actions
            .is_empty()
    );
}

#[test]
fn single_store_read_for_ten_agy_workers() {
    use std::os::unix::fs::PermissionsExt;
    if std::env::var_os("TEST_LOCAL_CACHE_CHILD").is_some() {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let launch = home.join(".local/state/slop/launch");
        std::fs::create_dir_all(&launch).unwrap();
        std::fs::set_permissions(&launch, std::fs::Permissions::from_mode(0o700)).unwrap();
        let agy_root = home.join(".gemini/antigravity-cli/brain");
        let checkpoint = r##"{"type":"CHECKPOINT","source":"SYSTEM","status":"DONE","content":"# Resuming from a compaction"}"##;
        let mut workspaces = Vec::new();
        let mut bindings = Vec::new();
        for i in 0..10usize {
            let name = format!("demo-{i}");
            let ws = home.join(&name);
            std::fs::create_dir_all(&ws).unwrap();
            std::fs::write(
                ws.join(format!("{name}-NOTES.md")),
                "Context recovery owner: host:local\n",
            )
            .unwrap();
            std::fs::write(ws.join("work"), format!("work-{i}")).unwrap();
            let sid = format!("00000000-0000-4000-8000-0000000000{i:02}");
            let id_file = launch.join(format!(
                "{}.json",
                crate::workspace::hash(ws.as_os_str().as_encoded_bytes())
            ));
            slop_core::api::state::save(
                &id_file,
                &json!({"version":1,"state":"confirmed","workspace":ws,"task":name,"tool":"agy","session_id":sid}),
            )
            .unwrap();
            let log_dir = agy_root.join(&sid).join(".system_generated/logs");
            std::fs::create_dir_all(&log_dir).unwrap();
            std::fs::write(
                log_dir.join("transcript.jsonl"),
                format!("{checkpoint}\n").repeat(i),
            )
            .unwrap();
            bindings.push(slop_transcripts::reader::Binding {
                id: sid,
                child: false,
                workspaces: vec![ws.to_str().unwrap().to_owned()],
            });
            workspaces.push(ws.to_str().unwrap().to_owned());
        }
        let path_refs: Vec<&str> = workspaces.iter().map(String::as_str).collect();
        let mut agy_calls = 0usize;
        let mut occ_calls = 0usize;
        let mut proc_calls = 0usize;
        let out = local_with(
            &path_refs,
            &mut |_| {
                agy_calls += 1;
                Ok(bindings
                    .iter()
                    .map(|b| slop_transcripts::reader::Binding {
                        id: b.id.clone(),
                        child: b.child,
                        workspaces: b.workspaces.clone(),
                    })
                    .collect())
            },
            &mut || {
                occ_calls += 1;
                Ok(String::new())
            },
            &mut || {
                proc_calls += 1;
                Ok(BTreeMap::new())
            },
        )
        .unwrap();
        assert_eq!(agy_calls, 1);
        assert_eq!(occ_calls, 1);
        assert_eq!(proc_calls, 1);
        for (i, ws) in path_refs.iter().enumerate() {
            let row = &out[*ws];
            assert!(complete(row), "row {i} incomplete: {row}");
            assert_eq!(row["owner"], "host:local");
            assert!(row["notesAt"].is_u64() && row["workAt"].is_u64());
            assert_eq!(row["meter"]["agy"], i);
            // No occupant was found, so nobody can say that no command runs.
            assert_eq!(row["runningCommand"], "unknown");
        }
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "worker::tests::single_store_read_for_ten_agy_workers",
            "--nocapture",
        ])
        .env_clear()
        .env("HOME", home)
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("TEST_LOCAL_CACHE_CHILD", "1")
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn incomplete_read_skips_stall_and_count_unknown() {
    let w = member();
    let mut p = Progress::default();
    let incomplete = json!({
        "activityRead": false,
        "state": "working",
        "wait": null,
        "compactions": "incomplete"
    });
    for minutes in [1, 7, 16, 32, 60] {
        assert_eq!(p.review(&w, &incomplete, minutes * MINUTE), None);
        assert_eq!(p.stall(&w, &incomplete, minutes * MINUTE), None);
    }

    // Even if a complete row carries compactions="incomplete", neither review nor stall acts.
    let explicit = json!({
        "activityRead": true,
        "state": "working",
        "wait": null,
        "compactions": "incomplete",
        "owner": "host:local"
    });
    assert_eq!(p.review(&w, &explicit, 70 * MINUTE), None);
    assert_eq!(p.stall(&w, &explicit, 70 * MINUTE), None);

    // An incomplete read resets an open uncounted window so recovery does not false-alert immediately.
    let mut p2 = Progress::default();
    let unknown = json!({
        "activityRead": true,
        "state": "working",
        "wait": null,
        "compactions": "unknown",
        "owner": "host:local"
    });
    assert_eq!(p2.review(&w, &unknown, 10 * MINUTE), None);
    assert_eq!(p2.review(&w, &incomplete, 12 * MINUTE), None);
    assert_eq!(p2.review(&w, &unknown, 17 * MINUTE), None);
    assert_eq!(p2.review(&w, &unknown, 22 * MINUTE), None);
    let item = p2.review(&w, &unknown, 23 * MINUTE).unwrap();
    assert_eq!(item["review"], "count-unknown");
    assert_eq!(item["owner"], "host:local");
}

#[test]
fn slow_reader_incomplete_watch_plans_no_action() {
    use std::os::unix::fs::PermissionsExt;
    if std::env::var_os("TEST_INCOMPLETE_WATCH_CHILD").is_some() {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let bot = home.join(".orca/bots/demo");
        let dir = bot.join(".slopmeister-tmp/worker-watch");
        let ws = home.join("demo-slow");
        let worker = Member {
            host: "local".into(),
            workspace: ws.to_str().unwrap().into(),
            session: "00000000-0000-4000-8000-000000000099".into(),
            nudged: 1,
            since: 1,
        };
        let config =
            json!({"owner":{"workspace":bot,"run":"bot:Demo","handle":"chat"},"workers":[worker]});
        watch::save(&dir.join("roster.json"), &config).unwrap();
        // Seed an uncounted window well past 6 minutes so a reverted progress.rs would fire count-unknown.
        watch::save(
            &dir.join("stalls.json"),
            &json!({"workers":[{"host":"local","workspace":ws,"session":worker.session,
                "stall":[0,0,null,0,0,null,0,0,false,0,1,null,null,null,false,1,null,{"head":"","runs":{}}]}]}),
        )
        .unwrap();
        // Verify observe() directly marks the slow/failing reader row as incomplete.
        let (rows, _) = observe("local", None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["activityRead"], false);
        assert_eq!(rows[0]["compactions"], "incomplete");
        // Verify watch::sample() plans no wake.
        for _ in 0..2 {
            watch::sample(&dir, &config, std::slice::from_ref(&worker)).unwrap();
        }
        assert!(!dir.join("due.json").exists());
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let bot = home.join(".orca/bots/demo");
    std::fs::create_dir_all(bot.join(".slopmeister-tmp/worker-watch")).unwrap();
    std::fs::set_permissions(
        bot.join(".slopmeister-tmp/worker-watch"),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    std::fs::write(bot.join("bot.json"), r#"{"id":"demo"}"#).unwrap();
    let ws = home.join("demo-slow");
    std::fs::create_dir_all(ws.join(".git")).unwrap();
    // Fake git that exceeds activity::read's 3s per-command timeout -> incomplete read.
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake_git = bin.join("git");
    slop_testkit::api::write_program(&fake_git, "#!/bin/sh\nsleep 4\n", 0o700);
    let calls = home.join("calls");
    let record = json!({
        "truncated": false,
        "worktrees": [{
            "path": ws,
            "agents": [{
                "agentType": "codex",
                "orcaSessionId": "00000000-0000-4000-8000-000000000099",
                "hasLivePty": true,
                "state": "working",
                "agentWait": null
            }]
        }]
    });
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "worker::tests::slow_reader_incomplete_watch_plans_no_action",
            "--nocapture",
        ])
        .current_dir(&bot)
        .env_clear()
        .env("HOME", &home)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .env("TEST_INCOMPLETE_WATCH_CHILD", "1")
        .env("ORCA_AGENT_SESSION_ID", "chat")
        .env("TEST_WORKERS", record.to_string())
        .env("TEST_CALLS", &calls)
        .env(
            "PLOT_SESSION_ORCA",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/session/orca"),
        )
        .status()
        .unwrap();
    assert!(status.success());
    let log = std::fs::read_to_string(&calls).expect("fake orca calls log must exist");
    assert_eq!(log.matches("automations").count(), 0);
}

#[test]
fn shared_reader_failures_mark_incomplete_and_suppress_watch() {
    use std::os::unix::fs::PermissionsExt;
    if std::env::var_os("TEST_SHARED_FAIL_CHILD").is_some() {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let bot = home.join(".orca/bots/demo");
        let dir = bot.join(".slopmeister-tmp/worker-watch");
        let ws = home.join("demo-agy");
        let sid = "00000000-0000-4000-8000-000000000077";
        let worker = Member {
            host: "local".into(),
            workspace: ws.to_str().unwrap().into(),
            session: sid.into(),
            nudged: 1,
            since: 1,
        };
        let config =
            json!({"owner":{"workspace":bot,"run":"bot:Demo","handle":"chat"},"workers":[worker]});
        watch::save(&dir.join("roster.json"), &config).unwrap();
        watch::save(
            &dir.join("stalls.json"),
            &json!({"workers":[{"host":"local","workspace":ws,"session":sid,
                "stall":[0,0,null,0,0,null,0,0,false,0,1,null,null,null,false,1,null,{"head":"","runs":{}}]}]}),
        )
        .unwrap();
        // Both unreadable agy store (missing DB) and failed lsof must yield incomplete and zero watch reminders.
        let (rows, _) = observe("local", None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["activityRead"], false, "{}", rows[0]);
        assert_eq!(rows[0]["compactions"], "incomplete", "{}", rows[0]);
        watch::sample(&dir, &config, std::slice::from_ref(&worker)).unwrap();
        assert!(!dir.join("due.json").exists());
        return;
    }
    for fail_lsof in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let bot = home.join(".orca/bots/demo");
        std::fs::create_dir_all(bot.join(".slopmeister-tmp/worker-watch")).unwrap();
        std::fs::set_permissions(
            bot.join(".slopmeister-tmp/worker-watch"),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        std::fs::write(bot.join("bot.json"), r#"{"id":"demo"}"#).unwrap();
        let ws = home.join("demo-agy");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("work"), "hello").unwrap();
        let launch = home.join(".local/state/slop/launch");
        std::fs::create_dir_all(&launch).unwrap();
        std::fs::set_permissions(&launch, std::fs::Permissions::from_mode(0o700)).unwrap();
        let sid = "00000000-0000-4000-8000-000000000077";
        let id_file = launch.join(format!(
            "{}.json",
            crate::workspace::hash(ws.as_os_str().as_encoded_bytes())
        ));
        slop_core::api::state::save(
            &id_file,
            &json!({"version":1,"state":"confirmed","workspace":ws,"task":"demo-agy","tool":"agy","session_id":sid}),
        )
        .unwrap();
        let bin = home.join("test-bin");
        std::fs::create_dir_all(&bin).unwrap();
        let fake_lsof = bin.join("lsof");
        slop_testkit::api::write_program(
            &fake_lsof,
            if fail_lsof {
                "#!/bin/sh\nexit 1\n"
            } else {
                "#!/bin/sh\nexit 0\n"
            },
            0o700,
        );
        let calls = home.join("calls");
        let record = json!({
            "truncated": false,
            "worktrees": [{
                "path": ws,
                "agents": [{
                    "agentType": "antigravity",
                    "orcaSessionId": sid,
                    "hasLivePty": true,
                    "state": "working",
                    "agentWait": null
                }]
            }]
        });
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "worker::tests::shared_reader_failures_mark_incomplete_and_suppress_watch",
                "--nocapture",
            ])
            .current_dir(&bot)
            .env_clear()
            .env("HOME", &home)
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("TEST_SHARED_FAIL_CHILD", "1")
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .env("TEST_WORKERS", record.to_string())
            .env("TEST_CALLS", &calls)
            .env(
                "PLOT_SESSION_ORCA",
                concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/session/orca"),
            )
            .status()
            .unwrap();
        assert!(status.success(), "fail_lsof={fail_lsof}");
        let log = std::fs::read_to_string(&calls).expect("fake orca calls log must exist");
        assert_eq!(
            log.matches("automations").count(),
            0,
            "fail_lsof={fail_lsof}"
        );
    }
}

#[test]
fn etime_and_comm_parsing_handles_macos_paths_and_rejects_bad_input() {
    assert_eq!(command::parse_etime("05:07"), Some(307));
    assert_eq!(command::parse_etime("1:02:03"), Some(3723));
    assert_eq!(command::parse_etime("2-01:02:03"), Some(176_523));
    assert_eq!(command::parse_etime("00:00"), Some(0));
    for bad in [
        "", "5", "65:00", "1:60:00", "1:00:60", "-1:00", "+1:00", "a:b",
    ] {
        assert_eq!(command::parse_etime(bad), None, "bad={bad}");
    }
    let raw = "\
  100   1 S  01:00:00 00:05:10 /Applications/My App.app/Contents/MacOS/My Tool\n\
  101 100 Z  00:10 0:00.00 /bin/sleep\n\
  102 100 S  05:07 125:03.42 (long\x07control-name-that-exceeds-forty-characters-easily)\n\
  bad row ignored\n";
    let table = command::parse_table(raw);
    assert_eq!(table.len(), 3);
    assert_eq!(table[&100].name, "My Tool");
    assert!(!table[&100].zombie);
    assert_eq!(table[&100].age_seconds, 3600);
    assert_eq!(table[&100].cpu_ms, 310_000);
    assert!(table[&101].zombie);
    assert_eq!(table[&101].name, "sleep");
    assert_eq!(table[&101].cpu_ms, 0);
    assert_eq!(table[&102].name.len(), 40);
    assert_eq!(table[&102].cpu_ms, 7_503_420);
    assert!(!table[&102].name.chars().any(char::is_control));

    assert_eq!(command::parse_cputime_ms("00:00:00"), Some(0));
    assert_eq!(command::parse_cputime_ms("02:35:29"), Some(9_329_000));
    assert_eq!(command::parse_cputime_ms("1-02:35:29"), Some(95_729_000));
    assert_eq!(command::parse_cputime_ms("0:00.05"), Some(50));
    assert_eq!(command::parse_cputime_ms("12:34.56"), Some(754_560));
    assert_eq!(command::parse_cputime_ms("125:03.42"), Some(7_503_420));
    for bad in ["", "5", "1:60:00", "0:60.00", "-1:00", "0:00.", "0:00.ab"] {
        assert_eq!(command::parse_cputime_ms(bad), None, "bad={bad}");
    }
}

#[test]
fn running_local_command_filters_helpers_mcp_zombies_and_nested_agents() {
    let ws = Path::new("/work/demo");
    // 1. Idle codex with persistent helpers and startup shell under node_repl -> no command.
    let codex_table = command::parse_table(
        "\
  200   1 Sl 02:00:00 00:01:00 codex
  201 200 Sl 01:59:58 00:00:02 /opt/cua/bin/node_repl
  205 201 S  01:59:55 00:00:00 /bin/sh
  206 205 Sl 01:59:55 00:00:01 mcp-helper
  202 200 Sl 01:59:58 00:00:01 MainThread
  203 200 Sl 01:50:00 00:00:00 /opt/codex/bin/codex-code-mode-host
  204 200 Sl 01:40:00 00:00:00 codex-code-mode
",
    );
    let codex_occ = vec![json!({"pid":200,"command":"codex","cwd":"/work/demo"})];
    assert_eq!(
        command::running_in(ws, Some("codex"), &codex_occ, &codex_table, 999),
        Some(Value::Null)
    );

    // 2. Idle claude with caffeinate + direct and shell-wrapped startup MCP servers + zombie -> no command.
    let claude_table = command::parse_table(
        "\
  300   1 Sl 01:00:00 00:01:00 claude
  301 300 S  00:59:58 00:00:00 caffeinate
  302 300 Sl 00:59:55 00:00:05 /usr/bin/node
  303 302 S  00:59:55 00:00:01 mcp-worker
  304 300 Z  00:05:00 00:00:00 bash
  305 300 S  00:59:57 00:00:00 /bin/sh
  306 305 Sl 00:59:57 00:00:01 /usr/bin/node
",
    );
    let claude_occ = vec![json!({"pid":300,"command":"claude","cwd":"/work/demo"})];
    assert_eq!(
        command::running_in(ws, Some("claude"), &claude_occ, &claude_table, 999),
        Some(Value::Null)
    );

    // 3. Running shell loop waiting on lock: keeps oldest shell age (36m), child name (sleep), and summed CPU time.
    let loop_table = command::parse_table(
        "\
  400   1 Sl 01:00:00 00:01:00 agy
  401 400 S  36:00 0:01.20 /bin/bash
  402 401 S  00:02 0:00.05 sleep
",
    );
    let agy_occ = vec![json!({"pid":400,"command":"agy","cwd":"/work/demo"})];
    assert_eq!(
        command::running_in(ws, Some("agy"), &agy_occ, &loop_table, 999),
        Some(json!({
            "name": "sleep",
            "ageMinutes": 36,
            "ageSeconds": 2160,
            "cpuMs": 1250,
            "cpuPids": {"401": 1200, "402": 50}
        }))
    );

    // 4. Concurrent unrelated commands: oldest subtree pairs its own name with its own age, while cpuMs sums both trees.
    let concurrent_table = command::parse_table(
        "\
  450   1 Sl 01:00:00 00:01:00 agy
  451 450 S  25:00 00:00:01 /bin/bash
  452 450 S  01:00 00:00:40 cargo
",
    );
    let conc_occ = vec![json!({"pid":450,"command":"agy","cwd":"/work/demo"})];
    assert_eq!(
        command::running_in(ws, Some("agy"), &conc_occ, &concurrent_table, 999),
        Some(json!({
            "name": "bash",
            "ageMinutes": 25,
            "ageSeconds": 1500,
            "cpuMs": 41_000,
            "cpuPids": {"451": 1_000, "452": 40_000}
        }))
    );

    // 5. Nested agent (`claude -> bash -> claude`) picks root occupant; two independent roots or a missing occupant are unknown.
    let nested_table = command::parse_table(
        "\
  500   1 Sl 00:30:00 00:01:00 claude
  501 500 S  00:05:00 00:00:01 bash
  502 501 Sl 00:04:59 00:00:09 claude
",
    );
    let nested_occ = vec![
        json!({"pid":500,"command":"claude","cwd":"/work/demo"}),
        json!({"pid":502,"command":"claude","cwd":"/work/demo"}),
    ];
    assert_eq!(
        command::running_in(ws, Some("claude"), &nested_occ, &nested_table, 999),
        Some(json!({
            "name": "claude",
            "ageMinutes": 5,
            "ageSeconds": 300,
            "cpuMs": 10_000,
            "cpuPids": {"501": 1_000, "502": 9_000}
        }))
    );
    let two_roots = vec![
        json!({"pid":500,"command":"claude","cwd":"/work/demo"}),
        json!({"pid":600,"command":"claude","cwd":"/work/demo"}),
    ];
    assert_eq!(
        command::running_in(ws, Some("claude"), &two_roots, &nested_table, 999),
        None
    );
    assert_eq!(
        command::running_in(ws, Some("claude"), &[], &nested_table, 999),
        None
    );

    // 6. A wait on a review or a build names the row, also beside an older idle server.
    let mut wait_table = command::parse_table(
        "\
  700   1 Sl 02:00:00 00:01:00 claude
  701 700 S  01:30:00 00:00:00 node
  702 700 S  25:00 00:00:00 bash
  703 702 S  25:00 00:00:00 gh
",
    );
    wait_table.get_mut(&703).unwrap().name = command::known_wait("gh pr checks 7 --watch")
        .unwrap()
        .into();
    let wait_occ = vec![json!({"pid":700,"command":"claude","cwd":"/work/demo"})];
    let row = command::running_in(ws, Some("claude"), &wait_occ, &wait_table, 999).unwrap();
    assert_eq!(row["name"], "gh pr checks --watch");
    assert_eq!(row["ageSeconds"], 1500);
    // A second, younger wait is the one the turn runs now.
    wait_table.extend(command::parse_table("704 700 S 05:00 00:00:00 slop\n"));
    wait_table.get_mut(&704).unwrap().name = command::REVIEW.into();
    let row = command::running_in(ws, Some("claude"), &wait_occ, &wait_table, 999).unwrap();
    assert_eq!(row["name"], "slop review run");
    assert_eq!(row["ageSeconds"], 300);
    for (args, name) in [
        (
            "/opt/x/slop review run --mode end --prompt x",
            Some("slop review run"),
        ),
        ("ikarus review run --mode end", Some("slop review run")),
        ("gh run watch 12", Some("gh run watch")),
        (
            "gh run watch 12 --exit-status --interval 60",
            Some("gh run watch"),
        ),
        (
            "gh pr checks 7 --watch --interval 60",
            Some("gh pr checks --watch"),
        ),
        ("gh pr checks 7", None),
        ("gh pr view 7 --watch", None),
        ("slop gate run --prompt review run", None),
        ("sleep 1200", None),
    ] {
        assert_eq!(command::known_wait(args), name, "{args}");
    }
}

// The process list of a finished Claude worker on the Mac, with the file watcher Claude keeps itself.
const WATCHER_TABLE: &str = "\
  800   1 Ss 01:23:40 00:02:00 claude
  801 800 S  01:23:10 00:00:00 /bin/sh
  802 801 S  01:23:10 0:00.90 /usr/bin/git
  803 801 S  01:23:10 00:00:00 /bin/sh
";
const WATCHER_ARGS: &str = r#"  801 /bin/sh -c exec 3<&0; "$@" & watcher=$!; (read -r _ <&3; kill 0) & stopper=$!; wait $watcher; kill $stopper sh git status
  803 /bin/sh -c exec 3<&0; "$@" & watcher=$!; (read -r _ <&3; kill 0) & stopper=$!; wait $watcher; kill $stopper sh git status
"#;

fn watched(extra: &str, args: &str) -> Option<Value> {
    let mut table = command::parse_table(&format!("{WATCHER_TABLE}{extra}"));
    command::read_args(&mut table, &format!("{WATCHER_ARGS}{args}"));
    let occupants = [json!({"pid":800,"command":"claude","cwd":"/work/demo"})];
    command::running_in(
        Path::new("/work/demo"),
        Some("claude"),
        &occupants,
        &table,
        999,
    )
}

#[test]
fn file_watcher_of_the_agent_is_no_running_command() {
    assert_eq!(watched("", ""), Some(Value::Null));
}

#[test]
fn hanging_git_of_the_worker_is_reported_beside_the_file_watcher() {
    let hung = json!({
        "name": "git",
        "ageMinutes": 25,
        "ageSeconds": 1500,
        "cpuMs": 50,
        "cpuPids": {"810": 0, "811": 50}
    });
    let rows = "  810 800 S 25:00 00:00:00 /bin/zsh\n  811 810 S 25:00 0:00.05 git\n";
    assert_eq!(
        watched(rows, "  810 /bin/zsh -c git fetch\n"),
        Some(hung.clone())
    );
    // The same wrapper below a shell of the worker is a command of the worker.
    let rows = "  809 800 S 25:00 00:00:00 /bin/zsh\n  810 809 S 25:00 00:00:00 /bin/sh\n  811 810 S 25:00 0:00.05 git\n";
    let row = watched(rows, &WATCHER_ARGS.replace("801", "810")).unwrap();
    assert_eq!(
        (&row["name"], &row["ageSeconds"]),
        (&hung["name"], &hung["ageSeconds"])
    );
    // Git directly below the agent, without the wrapper, counts too.
    let row = watched("  811 800 S 25:00 0:00.05 git\n", "").unwrap();
    assert_eq!(
        (&row["name"], &row["ageSeconds"]),
        (&hung["name"], &hung["ageSeconds"])
    );
}

#[test]
fn running_local_command_pauses_up_to_limit_and_a_new_one_opens_a_window() {
    let w = member();
    // 1. Legacy 18-element stall record still deserializes cleanly with cmd_pause=0.
    let legacy = json!([
        0, 0, null, 0, 0, null, 0, 0, false, 0, MINUTE, null, null, null, false, 0, null,
        {"head":"","runs":{}}
    ]);
    let mut p: Progress = serde_json::from_value(legacy).unwrap();
    let mut r = json!({
        "activityRead": true,
        "state": "working",
        "wait": null,
        "runningCommand": {"name": "cargo", "ageMinutes": 15, "ageSeconds": 900}
    });
    // Under 20m command suppresses nudge past 15m.
    assert_eq!(p.stall(&w, &r, 16 * MINUTE), None);
    r["runningCommand"] = json!({"name": "cargo", "ageMinutes": 19, "ageSeconds": 1140});
    assert_eq!(p.stall(&w, &r, 20 * MINUTE), None);
    // At 20m (1200s), command reaches limit and nudge fires immediately.
    r["runningCommand"] = json!({"name": "cargo", "ageMinutes": 20, "ageSeconds": 1200});
    assert_eq!(p.stall(&w, &r, 21 * MINUTE), Some("nudge"));
    p.sent("nudge", 21 * MINUTE);
    // The same command stays the same stall. A new one opens a new window.
    r["runningCommand"] = json!({"name": "sleep", "ageMinutes": 35, "ageSeconds": 2100});
    assert_eq!(p.stall(&w, &r, 36 * MINUTE), Some("still-stalled"));
    p.sent("still-stalled", 36 * MINUTE);
    assert_eq!(p.stall(&w, &r, 37 * MINUTE), None);
    assert!(p.has_stall_notice());
    r["runningCommand"] = json!({"name": "cargo", "ageMinutes": 1, "ageSeconds": 60});
    assert_eq!(p.stall(&w, &r, 38 * MINUTE), None);
    r["runningCommand"] = Value::Null;
    assert_eq!(p.stall(&w, &r, 55 * MINUTE), None);
    assert!(!p.has_stall_notice());

    // 2. Repeated short failing commands without real progress must still nudge within 35 minutes.
    let mut p2 = Progress::default();
    let short = json!({
        "activityRead": true,
        "state": "working",
        "wait": null,
        "runningCommand": {"name": "cargo", "ageMinutes": 1, "ageSeconds": 60}
    });
    assert_eq!(p2.stall(&w, &short, 16 * MINUTE), None);
    assert_eq!(p2.stall(&w, &short, 34 * MINUTE), None);
    assert_eq!(p2.stall(&w, &short, 35 * MINUTE), Some("nudge"));

    // 3. Interactive wait ending while an old (>20m) command is running still resets restart normally.
    let mut p3 = Progress::default();
    let waiting = json!({
        "activityRead": true,
        "state": "working",
        "wait": "interactive",
        "runningCommand": {"name": "sleep", "ageMinutes": 25, "ageSeconds": 1500}
    });
    assert_eq!(p3.stall(&w, &waiting, 30 * MINUTE), None);
    let resumed = json!({
        "activityRead": true,
        "state": "working",
        "wait": null,
        "runningCommand": {"name": "sleep", "ageMinutes": 26, "ageSeconds": 1560}
    });
    assert_eq!(p3.stall(&w, &resumed, 31 * MINUTE), None);
    assert_eq!(p3.stall(&w, &resumed, 46 * MINUTE), Some("nudge"));
}

#[test]
fn recovered_nudge_respects_notes_progress() {
    let mut w = member();
    let mut p = Progress::default();
    let mut r = json!({"activityRead":true,"state":"working","wait":null});
    assert_eq!(p.stall(&w, &r, 16 * MINUTE), Some("nudge"));
    w.nudged = 16 * MINUTE;
    p.sent("nudge", w.nudged);
    // Worktree edit recovers the nudge.
    r["workAt"] = (30 * MINUTE).into();
    assert_eq!(p.stall(&w, &r, 31 * MINUTE), None);
    // Subsequent notes update counts toward progress even while w.nudged stays non-zero.
    r["notesAt"] = (42 * MINUTE).into();
    assert_eq!(p.stall(&w, &r, 45 * MINUTE), None);
    assert_eq!(p.stall(&w, &r, 57 * MINUTE), Some("nudge"));
}

#[test]
fn waiting_by_plan_suppresses_working_and_done_but_not_orphan() {
    let mut w = member();
    w.nudged = 16 * MINUTE;
    for (state, extra) in [
        ("working", json!({"wait": null})),
        (
            "done",
            json!({"wait": null, "response": "a", "responseAt": MINUTE}),
        ),
    ] {
        let mut p = Progress::default();
        let mut r = json!({"activityRead": true, "state": state, "waiting": true});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        assert_eq!(p.stall(&w, &r, 16 * MINUTE), None, "state={state} 16m");
        assert_eq!(p.stall(&w, &r, 40 * MINUTE), None, "state={state} 40m");
        assert_eq!(p.stall(&w, &r, 2000 * MINUTE), None, "state={state} 2000m");
        // Notes that are gone for one check raise no alarm. A lasting change starts the full time.
        r["waiting"] = false.into();
        assert_eq!(p.stall(&w, &r, 2001 * MINUTE), None);
        r["waiting"] = true.into();
        assert_eq!(p.stall(&w, &r, 2002 * MINUTE), None);
        r["waiting"] = false.into();
        assert_eq!(p.stall(&w, &r, 2030 * MINUTE), None);
        assert_eq!(p.stall(&w, &r, 2044 * MINUTE), None);
        assert!(p.stall(&w, &r, 2050 * MINUTE).is_some(), "state={state}");
    }
    // A worker that lost its agent cannot resume when a wait ends, so `no-orca-agent` stays eligible.
    let mut p_orphan = Progress::default();
    let orphan = json!({"activityRead": true, "state": ORPHAN, "wait": "unknown", "waiting": true});
    assert_eq!(
        p_orphan.stall(&w, &orphan, 31 * MINUTE),
        Some("still-stalled")
    );
    let mut w_fresh = member();
    w_fresh.nudged = 0;
    let mut p_orphan_fresh = Progress::default();
    assert_eq!(
        p_orphan_fresh.stall(&w_fresh, &orphan, 16 * MINUTE),
        Some("nudge")
    );
}

#[test]
fn an_ended_program_wakes_the_manager_after_5_minutes() {
    let w = member();
    let gone = |ended: Value, waiting: Value| {
        json!({"activityRead": true, "state": ORPHAN, "wait": "unknown",
            "ended": ended, "waiting": waiting})
    };
    let live = working(Value::Null);
    let ended = gone(true.into(), false.into());
    let at_work = || {
        let mut p = Progress::default();
        assert_eq!(p.stall(&w, &live, 2 * MINUTE), None);
        assert_eq!(p.stall(&w, &live, 10 * MINUTE), None);
        p
    };
    let mut p = at_work();
    assert_eq!(p.stall(&w, &ended, 12 * MINUTE), None);
    p = roundtrip(&p, &w);
    assert_eq!(p.stall(&w, &ended, 17 * MINUTE - 1), None);
    assert_eq!(p.stall(&w, &ended, 17 * MINUTE), Some("nudge"));
    // The manager keeps 15 minutes to act before the second and last wake.
    p.sent("nudge", 17 * MINUTE);
    assert_eq!(p.stall(&w, &ended, 32 * MINUTE - 1), None);
    assert_eq!(p.stall(&w, &ended, 32 * MINUTE), Some("still-stalled"));
    p.sent("still-stalled", 32 * MINUTE);
    assert_eq!(p.stall(&w, &ended, 300 * MINUTE), None);
    // A planned stop, a program that still runs, an older paired host, a named wait and unread notes keep the old time.
    for row in [
        gone(false.into(), false.into()),
        gone(Value::Null, false.into()),
        gone(true.into(), true.into()),
        gone(true.into(), Value::Null),
    ] {
        let mut p = at_work();
        assert_eq!(p.stall(&w, &row, 12 * MINUTE), None);
        assert_eq!(p.stall(&w, &row, 27 * MINUTE - 1), None, "{row}");
        assert_eq!(p.stall(&w, &row, 27 * MINUTE), Some("nudge"), "{row}");
    }
    // A program that comes back in time leaves no alarm behind.
    let mut p = at_work();
    assert_eq!(p.stall(&w, &ended, 12 * MINUTE), None);
    assert_eq!(p.stall(&w, &live, 16 * MINUTE), None);
    assert_eq!(p.stall(&w, &live, 31 * MINUTE - 1), None);
    assert_eq!(p.stall(&w, &live, 31 * MINUTE), Some("nudge"));
}

#[test]
fn done_turn_without_wait_wakes_the_manager_first() {
    let mut w = member();
    // Even if a prior nudge timestamp is still on the roster, a done turn wakes the manager first.
    w.nudged = 2 * MINUTE;
    let mut p = Progress::default();
    let r = json!({
        "activityRead": true,
        "state": "done",
        "wait": null,
        "waiting": false,
        "response": "report-1",
        "responseAt": 5 * MINUTE
    });
    assert_eq!(p.stall(&w, &r, 24 * MINUTE), None);
    assert_eq!(p.stall(&w, &r, 25 * MINUTE), Some("nudge"));
    p.sent("nudge", 25 * MINUTE);
    p = serde_json::from_value({
        let mut row = p.record(&w)["stall"].clone();
        row[16] = json!({"number": 42});
        row
    })
    .unwrap();
    p.clear_stall(26 * MINUTE);
    assert!(!p.has_stall_notice());
    // An older release must not reuse the receipt of a cleared stall.
    assert!(p.record(&w)["stall"][16].is_null());
    w.nudged = 0;
    assert_eq!(p.stall(&w, &r, 45 * MINUTE), None);
    assert_eq!(p.stall(&w, &r, 46 * MINUTE), Some("nudge"));
    p.sent("nudge", 46 * MINUTE);
    // Only if the manager does not act within 15 minutes does the second wake follow.
    assert_eq!(p.stall(&w, &r, 60 * MINUTE), None);
    assert_eq!(p.stall(&w, &r, 61 * MINUTE), Some("still-stalled"));
}

#[test]
fn running_command_cpu_progress_pauses_past_20m_and_flat_cpu_stalls() {
    let w = member();
    // 1. Long local command (e.g. gate > 20m) with growing CPU time never wakes.
    let mut p = Progress::default();
    let mut r = json!({
        "activityRead": true,
        "state": "working",
        "wait": null,
        "runningCommand": {"name": "cargo", "ageMinutes": 2, "ageSeconds": 120, "cpuMs": 5_000}
    });
    assert_eq!(p.stall(&w, &r, 2 * MINUTE), None);
    r["runningCommand"] =
        json!({"name": "cargo", "ageMinutes": 16, "ageSeconds": 960, "cpuMs": 120_000});
    assert_eq!(p.stall(&w, &r, 16 * MINUTE), None);
    r["runningCommand"] =
        json!({"name": "cargo", "ageMinutes": 25, "ageSeconds": 1500, "cpuMs": 260_000});
    assert_eq!(p.stall(&w, &r, 25 * MINUTE), None);
    // Heavy child exits and a new test binary starts (cpuMs drops, then grows on next sample).
    r["runningCommand"] =
        json!({"name": "cargo", "ageMinutes": 27, "ageSeconds": 1620, "cpuMs": 10_000});
    assert_eq!(p.stall(&w, &r, 27 * MINUTE), None);
    r["runningCommand"] =
        json!({"name": "cargo", "ageMinutes": 29, "ageSeconds": 1740, "cpuMs": 45_000});
    assert_eq!(p.stall(&w, &r, 29 * MINUTE), None);
    r["runningCommand"] =
        json!({"name": "cargo", "ageMinutes": 45, "ageSeconds": 2700, "cpuMs": 90_000});
    assert_eq!(p.stall(&w, &r, 45 * MINUTE), None);

    // 2. Round-trip preserves cmd_cpu; flat CPU for 20 minutes wakes the manager.
    p = roundtrip(&p, &w);
    r["runningCommand"] =
        json!({"name": "cargo", "ageMinutes": 64, "ageSeconds": 3840, "cpuMs": 90_000});
    assert_eq!(p.stall(&w, &r, 64 * MINUTE), None);
    r["runningCommand"] =
        json!({"name": "cargo", "ageMinutes": 65, "ageSeconds": 3900, "cpuMs": 90_000});
    assert_eq!(p.stall(&w, &r, 65 * MINUTE), Some("nudge"));

    // 3. Hung command already at 25m with 0ms total CPU wakes immediately on first stall check.
    let mut p_hung = Progress::default();
    let hung = json!({
        "activityRead": true,
        "state": "working",
        "wait": null,
        "runningCommand": {"name": "sleep", "ageMinutes": 25, "ageSeconds": 1500, "cpuMs": 0}
    });
    assert_eq!(p_hung.stall(&w, &hung, 25 * MINUTE), Some("nudge"));

    // 4. Child turnover with equal aggregate CPU still counts as progress via per-PID deltas.
    let mut p_turn = Progress::default();
    for (minute, child_pid) in [(2, 201), (16, 202), (30, 203), (44, 204)] {
        let row = json!({
            "activityRead": true,
            "state": "working",
            "wait": null,
            "runningCommand": {
                "name": "cargo",
                "ageMinutes": minute,
                "ageSeconds": minute * 60,
                "cpuMs": 15_000,
                "cpuPids": {"100": 10_000, child_pid.to_string(): 5_000}
            }
        });
        assert_eq!(p_turn.stall(&w, &row, minute * MINUTE), None);
        p_turn = roundtrip(&p_turn, &w);
    }

    // 5. Repeated 0-CPU child turnover (e.g. sleep loop) still stalls after 20 minutes.
    let mut p_sleep_loop = Progress::default();
    for (minute, child_pid) in [(2, 301), (16, 302), (19, 303)] {
        let row = json!({
            "activityRead": true,
            "state": "working",
            "wait": null,
            "runningCommand": {
                "name": "sleep",
                "ageMinutes": minute,
                "ageSeconds": minute * 60,
                "cpuMs": 0,
                "cpuPids": {"100": 0, child_pid.to_string(): 0}
            }
        });
        assert_eq!(p_sleep_loop.stall(&w, &row, minute * MINUTE), None);
    }
    let stall_loop = json!({
        "activityRead": true,
        "state": "working",
        "wait": null,
        "runningCommand": {
            "name": "sleep",
            "ageMinutes": 20,
            "ageSeconds": 20 * 60,
            "cpuMs": 0,
            "cpuPids": {"100": 0, "304": 0}
        }
    });
    assert_eq!(
        p_sleep_loop.stall(&w, &stall_loop, 20 * MINUTE),
        Some("nudge")
    );

    // 6. 19-element legacy stalls.json record deserializes cleanly, and emitted `stall` stays 19 elements for rollback.
    let legacy19 = json!([
        0, 0, null, 0, 0, null, 0, 0, false, 0, MINUTE, null, null, null, false, 0, null,
        {"head":"","runs":{}}, 0
    ]);
    let mut p_leg: Progress = serde_json::from_value(legacy19).unwrap();
    assert_eq!(p_leg.stall(&w, &hung, 25 * MINUTE), Some("nudge"));
    let rec = p_leg.record(&w);
    assert_eq!(rec["stall"].as_array().unwrap().len(), 19);
    assert!(rec["cmdCpu"].is_object());
}

#[test]
fn notes_lines_are_read_anywhere_up_to_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().canonicalize().unwrap().join("demo");
    std::fs::create_dir(&ws).unwrap();
    // A worker without notes waits for nothing. Notes that cannot be read stay unknown.
    let waiting = || activity::read(&ws, now()).unwrap()["waiting"].clone();
    assert_eq!(waiting(), false);
    let notes = ws.join("demo-NOTES.md");
    std::os::unix::fs::symlink("missing", &notes).unwrap();
    assert_eq!(waiting(), Value::Null);
    std::fs::remove_file(&notes).unwrap();
    std::fs::create_dir(&notes).unwrap();
    assert_eq!(waiting(), Value::Null);
    std::fs::remove_dir(&notes).unwrap();
    let other = ws.join("other-NOTES.md");
    std::fs::write(&other, "- Waiting on: review\n").unwrap();
    assert_eq!(waiting(), Value::Null);
    std::fs::remove_file(other).unwrap();
    let lines = "- Waiting on: review\nContext recovery owner: bot:Demo\n";
    let limit = 1 << 20;
    for (size, found) in [(1, true), (limit - lines.len(), true), (limit, false)] {
        let text = "x".repeat(size - 1) + "\n" + lines;
        std::fs::write(ws.join("demo-NOTES.md"), text).unwrap();
        let head = activity::head(&ws).unwrap();
        assert_eq!(
            activity::owner(&head),
            found.then_some("bot:Demo"),
            "{size}"
        );
        assert_eq!(!activity::values(&head, "Waiting on:").is_empty(), found);
    }
    // A line that would make a remote host's reply too large is no owner.
    for (kind, max) in [("host:", 64), ("run:run_", 128)] {
        let line = |n: usize| format!("Context recovery owner: {kind}{}", "a".repeat(n));
        assert!(activity::owner(&line(max)).is_some(), "{kind}");
        assert_eq!(activity::owner(&line(max + 1)), None, "{kind}");
    }
}

#[test]
fn orphan_row_keeps_launch_tool_and_inventory_transport_error_names_source() {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(mode) = std::env::var("TEST_ORPHAN_TOOL_CHILD") {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        if mode == "bad-orca" {
            let err = inventory("local").unwrap_err();
            assert!(
                err.contains("orca worktree ps") && err.contains("local") && err.contains("Retry"),
                "{err}"
            );
            return;
        }
        let ws = home.join("demo-orphan");
        let selected = BTreeSet::from([ws.to_str().unwrap()]);
        let (rows, _) = observe("local", Some(&selected)).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["state"], ORPHAN);
        assert_eq!(rows[0]["tool"], "codex");
        if mode == "running" {
            assert_eq!(rows[0]["ended"], false);
            return;
        }
        // The account stop leaves the launch record in place and its own mark beside it.
        assert_eq!(rows[0]["ended"], true);
        let mark = crate::meter::identity::path(&ws)
            .unwrap()
            .with_extension("stopped");
        let stop = |session: &str| {
            let v = json!({"version":1,"workspace":ws,"task":"demo-orphan","session_id":session});
            slop_core::api::state::save(&mark, &v).unwrap();
            observe("local", Some(&selected)).unwrap().0[0]["ended"].clone()
        };
        assert_eq!(stop("00000000-0000-4000-8000-000000000088"), false);
        assert_eq!(stop("00000000-0000-4000-8000-000000000077"), true);
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let ws = home.join("demo-orphan");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("work"), "hi").unwrap();
    let launch = home.join(".local/state/slop/launch");
    std::fs::create_dir_all(&launch).unwrap();
    std::fs::set_permissions(&launch, std::fs::Permissions::from_mode(0o700)).unwrap();
    let sid = "00000000-0000-4000-8000-000000000088";
    let id_file = launch.join(format!(
        "{}.json",
        crate::workspace::hash(ws.as_os_str().as_encoded_bytes())
    ));
    slop_core::api::state::save(
        &id_file,
        &json!({"version":1,"state":"confirmed","workspace":ws,"task":"demo-orphan","tool":"codex","session_id":sid}),
    )
    .unwrap();
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake_lsof = bin.join("lsof");
    slop_testkit::api::write_program(&fake_lsof, "#!/bin/sh\nprintf \"$TEST_LSOF\"\n", 0o700);
    let bad_orca = home.join("bad-orca");
    slop_testkit::api::write_program(&bad_orca, "#!/bin/sh\nprintf 'not-json\\n'\n", 0o700);
    let calls = home.join("calls");
    let orca = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/session/orca");
    // This test stands for a program that Orca no longer lists.
    let program = |tool: &str| {
        let pid = std::process::id();
        format!("p{pid}\\nc{tool}\\nn{}\\n", ws.display())
    };
    for (mode, orca_path, lsof) in [
        ("running", orca, program("codex")),
        // A review by another tool is not the worker's program.
        ("orphan", orca, program("agy")),
        ("orphan", orca, String::new()),
        ("bad-orca", bad_orca.to_str().unwrap(), String::new()),
    ] {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "worker::tests::orphan_row_keeps_launch_tool_and_inventory_transport_error_names_source",
                "--nocapture",
            ])
            .env_clear()
            .env("HOME", &home)
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("TEST_ORPHAN_TOOL_CHILD", mode)
            .env("TEST_LSOF", lsof)
            .env("TEST_WORKERS", r#"{"truncated":false,"worktrees":[]}"#)
            .env("TEST_CALLS", &calls)
            .env("PLOT_SESSION_ORCA", orca_path)
            .status()
            .unwrap();
        assert!(status.success(), "mode={mode}");
    }
}

#[test]
fn retry_agy_recovers_transient_failure_and_stops_after_three_attempts() {
    let mut calls = 0usize;
    let recovered = retry_agy(Path::new("/unused"), Duration::ZERO, &mut |_| {
        calls += 1;
        if calls == 1 {
            Err("unavailable-meter")
        } else {
            Ok(vec![])
        }
    });
    assert!(recovered.is_ok());
    assert_eq!(calls, 2);

    let mut fail_calls = 0usize;
    let failed = retry_agy(Path::new("/unused"), Duration::ZERO, &mut |_| {
        fail_calls += 1;
        Err("unavailable-meter")
    });
    assert_eq!(failed.err(), Some("unavailable-meter"));
    assert_eq!(fail_calls, 3);
}

fn working(command: Value) -> Value {
    json!({"activityRead":true,"state":"working","wait":null,"workAt":MINUTE,"runningCommand":command})
}
fn command_row(name: &str, minutes: u64, cpu: u64) -> Value {
    working(
        json!({"name":name,"ageMinutes":minutes,"ageSeconds":minutes*60,"cpuMs":cpu,"cpuPids":{"100":cpu}}),
    )
}

#[test]
fn command_end_restarts_the_clock_only_in_an_open_turn() {
    let w = member();
    let gap = working(Value::Null);
    let mut ended = gap.clone();
    ended["turnEnded"] = true.into();
    let review = |p: &mut Progress| {
        for minute in [12, 14, 16, 18, 20] {
            let row = command_row("codex", minute - 11, minute * 1000);
            assert_eq!(p.stall(&w, &row, minute * MINUTE), None);
        }
    };
    // An 8 minute review ends and the next check falls into the gap before the next command.
    let mut p = Progress::default();
    review(&mut p);
    assert_eq!(p.stall(&w, &gap, 21 * MINUTE), None);
    p = roundtrip(&p, &w);
    assert_eq!(p.stall(&w, &gap, 36 * MINUTE - 1), None);
    assert_eq!(p.stall(&w, &gap, 36 * MINUTE), Some("nudge"));
    // Orca keeps `working` while it lists background work, but no turn runs that could go on.
    let mut p = Progress::default();
    review(&mut p);
    assert_eq!(p.stall(&w, &ended, 21 * MINUTE), Some("nudge"));
    // An idle row is ended also for a tool that reports no main agent.
    let mut idle = gap.clone();
    idle["state"] = "done".into();
    idle["waiting"] = false.into();
    idle["responseAt"] = MINUTE.into();
    let mut p = Progress::default();
    review(&mut p);
    assert_eq!(p.stall(&w, &idle, 21 * MINUTE), Some("nudge"));
    // A worker that stopped without a command wakes after 15 minutes.
    let mut p = Progress::default();
    assert_eq!(p.stall(&w, &gap, 16 * MINUTE - 1), None);
    assert_eq!(p.stall(&w, &gap, 16 * MINUTE), Some("nudge"));
}

#[test]
fn failed_process_reads_do_not_quiet_a_hung_command() {
    let w = member();
    let mut p = Progress::default();
    let unread = working("unknown".into());
    let mut no_cpu = command_row("sleep", 15, 0);
    no_cpu["runningCommand"]
        .as_object_mut()
        .unwrap()
        .remove("cpuMs");
    for (minute, row) in [
        (2, command_row("sleep", 1, 0)),
        (8, unread.clone()),
        (10, command_row("sleep", 9, 0)),
        (16, no_cpu),
        (18, unread.clone()),
        (20, command_row("sleep", 19, 0)),
    ] {
        assert_eq!(p.stall(&w, &row, minute * MINUTE), None, "minute {minute}");
        p = roundtrip(&p, &w);
    }
    assert_eq!(
        p.stall(&w, &command_row("sleep", 21, 0), 22 * MINUTE),
        Some("nudge")
    );
    // A first read that comes late, with or without processor time, does not move the start.
    let mut no_cpu = command_row("sleep", 14, 0);
    no_cpu["runningCommand"]
        .as_object_mut()
        .unwrap()
        .remove("cpuMs");
    for first in [command_row("sleep", 14, 0), no_cpu] {
        let mut p = Progress::default();
        assert_eq!(p.stall(&w, &unread, 8 * MINUTE), None);
        assert_eq!(p.stall(&w, &first, 15 * MINUTE), None);
        p = roundtrip(&p, &w);
        assert_eq!(p.stall(&w, &command_row("sleep", 19, 0), 20 * MINUTE), None);
        assert_eq!(
            p.stall(&w, &command_row("sleep", 20, 0), 21 * MINUTE),
            Some("nudge")
        );
    }
    // Reads that never work again cannot hide a stopped worker either.
    let mut p = Progress::default();
    assert_eq!(p.stall(&w, &unread, 16 * MINUTE), Some("nudge"));
}

#[test]
fn known_waiting_commands_have_their_own_limit() {
    let w = member();
    for (name, limit) in [
        ("sleep", 20),
        ("gh", 20),
        ("slop review run", 35),
        ("gh pr checks --watch", 60),
        ("gh run watch", 60),
    ] {
        // First seen late, for example after a new timer started.
        let late = command_row(name, limit - 1, 0);
        assert_eq!(
            Progress::default().stall(&w, &late, limit * MINUTE),
            None,
            "{name}"
        );
        let mut p = Progress::default();
        for minute in 1..limit {
            let row = command_row(name, minute, 0);
            assert_eq!(
                p.stall(&w, &row, (minute + 1) * MINUTE),
                None,
                "{name} {minute}"
            );
        }
        let end = command_row(name, limit + 1, 0);
        assert_eq!(
            p.stall(&w, &end, (limit + 2) * MINUTE),
            Some("nudge"),
            "{name}"
        );
    }
}

#[test]
fn work_that_starts_after_a_wake_opens_a_new_window() {
    let gap = working(Value::Null);
    for nudged in [0, 17] {
        let mut w = member();
        let mut p = Progress::default();
        assert_eq!(p.stall(&w, &gap, 16 * MINUTE), Some("nudge"));
        p.sent("nudge", 16 * MINUTE);
        w.nudged = nudged * MINUTE;
        // The worker waits with `sleep` for a remote pipeline that it started after the wake.
        for minute in [20, 28, 36, 38] {
            let row = command_row("sleep", minute - 19, 0);
            assert_eq!(p.stall(&w, &row, minute * MINUTE), None, "minute {minute}");
            p = roundtrip(&p, &w);
        }
        assert_eq!(
            p.stall(&w, &command_row("sleep", 21, 0), 40 * MINUTE),
            Some("nudge")
        );
    }
    // The manager's own nudge counts as a wake too.
    let w = Member {
        nudged: 10 * MINUTE,
        ..member()
    };
    let mut p = Progress::default();
    assert_eq!(p.stall(&w, &command_row("sleep", 1, 0), 21 * MINUTE), None);
    assert_eq!(p.stall(&w, &gap, 26 * MINUTE), None);
    assert_eq!(p.stall(&w, &gap, 41 * MINUTE), Some("nudge"));
    // A command from before the wake is the stall itself and opens no window.
    let w = member();
    let mut p = Progress::default();
    assert_eq!(
        p.stall(&w, &command_row("sleep", 24, 0), 25 * MINUTE),
        Some("nudge")
    );
    p.sent("nudge", 25 * MINUTE);
    assert_eq!(p.stall(&w, &command_row("sleep", 38, 0), 39 * MINUTE), None);
    assert_eq!(
        p.stall(&w, &command_row("sleep", 39, 0), 40 * MINUTE),
        Some("still-stalled")
    );
    p.sent("still-stalled", 40 * MINUTE);
    // New work after the second wake counts too.
    assert_eq!(p.stall(&w, &command_row("cargo", 1, 0), 45 * MINUTE), None);
    assert_eq!(p.stall(&w, &gap, 50 * MINUTE), None);
    assert_eq!(p.stall(&w, &gap, 65 * MINUTE), Some("nudge"));
}

#[test]
fn quiet_command_after_an_interactive_wait_gets_its_own_limit() {
    let w = member();
    let mut p = Progress::default();
    assert_eq!(p.stall(&w, &command_row("sleep", 1, 0), 2 * MINUTE), None);
    let mut wait = working(Value::Null);
    wait["wait"] = "interactive".into();
    assert_eq!(p.stall(&w, &wait, 5 * MINUTE), None);
    assert_eq!(p.stall(&w, &command_row("sleep", 1, 0), 8 * MINUTE), None);
    assert_eq!(p.stall(&w, &command_row("sleep", 19, 0), 26 * MINUTE), None);
    assert_eq!(
        p.stall(&w, &command_row("sleep", 21, 0), 28 * MINUTE),
        Some("nudge")
    );
}

#[test]
fn old_board_record_gets_a_second_wake_and_no_question() {
    use std::os::unix::net::UnixListener;
    if std::env::var_os("TEST_OLD_BOARD_CHILD").is_some() {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let bot = home.join(".orca/bots/demo");
        let dir = bot.join(".slopmeister-tmp/worker-watch");
        let ws = home.join("demo-legacy");
        let worker = Member {
            host: "local".into(),
            workspace: ws.to_str().unwrap().into(),
            session: String::new(),
            nudged: 1,
            since: 1,
        };
        let config =
            json!({"owner":{"workspace":bot,"run":"bot:Demo","handle":"chat"},"workers":[worker]});
        watch::save(&dir.join("roster.json"), &config).unwrap();
        watch::save(
            &dir.join("stalls.json"),
            &json!({"workers":[{"host":"local","workspace":ws,"session":"",
                "stall":[0,0,null,1,1,true,0,0,false,0,1,null,null,null,false,0,{"pending":true},{"head":"","runs":{}}]}]}),
        )
        .unwrap();
        let board_dir = home.join("s/slopmeister/board");
        std::fs::create_dir_all(&board_dir).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&board_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let listener = UnixListener::bind(board_dir.join("agent.sock")).unwrap();
        listener.set_nonblocking(true).unwrap();
        watch::sample(&dir, &config, std::slice::from_ref(&worker)).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let due = watch::load(&dir.join("due.json")).unwrap().unwrap();
        assert_eq!(due["workers"][0]["review"], "still-stalled");
        // The saved receipt keeps its place, so an old question stays traceable.
        let saved = watch::load(&dir.join("stalls.json")).unwrap().unwrap();
        assert_eq!(saved["workers"][0]["stall"][16], json!({"pending":true}));
        return;
    }
    let tmp = slop_testkit::api::TestHome::new().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let bot = home.join(".orca/bots/demo");
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(bot.join(".slopmeister-tmp/worker-watch")).unwrap();
    std::fs::set_permissions(
        bot.join(".slopmeister-tmp/worker-watch"),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    std::fs::write(bot.join("bot.json"), r#"{"id":"demo"}"#).unwrap();
    let ws = home.join("demo-legacy");
    std::fs::create_dir_all(&ws).unwrap();
    let calls = home.join("calls");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "worker::tests::old_board_record_gets_a_second_wake_and_no_question",
            "--nocapture",
        ])
        .current_dir(&bot)
        .env_clear()
        .env("HOME", &home)
        .env("XDG_STATE_HOME", home.join("s"))
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("TEST_OLD_BOARD_CHILD", "1")
        .env("ORCA_AGENT_SESSION_ID", "chat")
        .env("TEST_WORKERS", r#"{"truncated":false,"worktrees":[]}"#)
        .env("TEST_CALLS", &calls)
        .env(
            "PLOT_SESSION_ORCA",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/session/orca"),
        )
        .status()
        .unwrap();
    assert!(status.success());
    let log = std::fs::read_to_string(&calls).unwrap();
    assert!(
        log.contains("demo-legacy: second and last wake, no agent runs in Orca."),
        "{log}"
    );
}

/// An order for one session opens its delivery. The watcher follows the plot and writes nothing.
#[test]
fn an_order_for_one_session_restarts_no_ci() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&ws)
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    let remote = "git@github.com:example/demo.git";
    git(&["init", "-q", "-b", "task-1"]);
    git(&["remote", "add", "origin", remote]);
    git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    let config = ws.join(".git/slopmeister-config");
    std::fs::create_dir(&config).unwrap();
    std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o700)).unwrap();
    let decide = |order: Value| {
        let mut state = json!({"version":3,"worktree":ws,"directory":false,"proof_owner":null,
            "shipping":"allow","ship_target":{"branch":"task-1","remote":remote}});
        if order.is_object() {
            state["shipping_order"] = order;
        }
        watch::save(&config.join("state.json"), &state).unwrap();
        let row = activity::read(&ws, 200 * MINUTE).unwrap();
        let target = CiTarget::from_value(&row["ci"]).unwrap();
        let queued = ci_run(7, 1, RunState::QueuedUnstarted, 100 * MINUTE);
        Progress::default().ci(&member(), &target, &[queued], 110 * MINUTE)
    };
    // The control is a session of a plot that allows shipping.
    assert_eq!(decide(Value::Null).actions, [CiAction::Cancel(7)]);
    let ordered = decide(json!({"at":"2026-01-01T00:00:00Z","old":"deny","new":"allow"}));
    assert!(ordered.actions.is_empty(), "{:?}", ordered.actions);
    assert!(ordered.alert.is_some());
}

#[test]
fn a_ci_write_keeps_a_stall_cleared_by_another_command() {
    use std::os::unix::fs::PermissionsExt;
    if std::env::var_os("TEST_LOST_EDIT_CHILD").is_some() {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let bot = home.join(".orca/bots/demo");
        let dir = bot.join(".slopmeister-tmp/worker-watch");
        let t = now();
        let worker = Member {
            workspace: home.join("demo-ci").to_str().unwrap().into(),
            session: "00000000-0000-4000-8000-000000000099".into(),
            since: 1,
            ..member()
        };
        let config =
            json!({"owner":{"workspace":bot,"run":"bot:Demo","handle":"chat"},"workers":[worker]});
        let head = std::env::var("TEST_LOST_EDIT_CHILD").unwrap();
        let record = |notices: u64| {
            json!({"workers":[{"host":"local","workspace":worker.workspace,"session":worker.session,
                "stall":[t,t,null,notices,t,true,0,0,false,t,1,null,null,null,false,0,null,{"head":head,"runs":{}},0]}]})
        };
        watch::save(&dir.join("roster.json"), &config).unwrap();
        let start = std::time::Instant::now();
        // On a busy host a read can pass its time limit. That round sends nothing and the next one reads again.
        let saved = loop {
            watch::save(&dir.join("stalls.json"), &record(1)).unwrap();
            watch::save(&dir.join("cleared.json"), &record(0)).unwrap();
            watch::sample(&dir, &config, std::slice::from_ref(&worker)).unwrap();
            let saved = watch::load(&dir.join("stalls.json")).unwrap().unwrap();
            let sent = &saved["workers"][0]["stall"][17]["runs"]["7"]["cancelled_at"];
            if sent.is_u64() || start.elapsed().as_secs() >= 60 {
                break saved;
            }
        };
        assert!(!dir.join("cleared.json").exists());
        let stall = &saved["workers"][0]["stall"];
        assert!(stall[17]["runs"]["7"]["cancelled_at"].is_u64(), "{saved}");
        assert_eq!(stall[3], 0, "{saved}");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let bot = home.join(".orca/bots/demo");
    let watch = bot.join(".slopmeister-tmp/worker-watch");
    std::fs::create_dir_all(&watch).unwrap();
    std::fs::write(bot.join("bot.json"), r#"{"id":"demo"}"#).unwrap();
    let ws = home.join("demo-ci");
    std::fs::create_dir(&ws).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&ws)
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let remote = "git@github.com:example/demo.git";
    git(&["init", "-q", "-b", "task-1"]);
    git(&["remote", "add", "origin", remote]);
    git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    let head = git(&["rev-parse", "HEAD"]);
    let config = ws.join(".git/slopmeister-config");
    std::fs::create_dir(&config).unwrap();
    std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o700)).unwrap();
    watch::save(
        &config.join("state.json"),
        &json!({"version":3,"worktree":ws,"directory":false,"proof_owner":null,"shipping":"allow",
            "ship_target":{"branch":"task-1","remote":remote}}),
    )
    .unwrap();
    let old = "2026-01-01T00:00:00Z";
    let run = json!({"id":7,"status":"queued","conclusion":null,"run_attempt":1,"head_branch":"task-1","head_sha":head,
        "created_at":old,"run_started_at":old,"repository":{"full_name":"example/demo"},"head_repository":{"full_name":"example/demo"}});
    let jobs = json!({"total_count":1,"jobs":[{"status":"queued","created_at":old,"started_at":old,"runner_id":0,"runner_name":null,"steps":[]}]});
    let bin = home.join("bin");
    std::fs::create_dir(&bin).unwrap();
    // The read before the CI write is where a manager's `worker watch` can clear the stall.
    let script = format!(
        r#"#!/bin/sh
case "$5 $6" in
    "GET "*"/actions/runs?"*) echo '{{"workflow_runs":[{run}]}}' ;;
    "GET "*"/jobs"*) echo '{jobs}' ;;
    "GET "*) mv "{dir}/cleared.json" "{dir}/stalls.json"; echo '{run}' ;;
    *) echo '{{}}' ;;
esac
"#,
        dir = watch.display()
    );
    let gh = bin.join("gh");
    std::fs::write(&gh, script).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o700)).unwrap();
    let record = json!({"truncated":false,"worktrees":[{"path":ws,"agents":[{"agentType":"codex",
        "orcaSessionId":"00000000-0000-4000-8000-000000000099","hasLivePty":true,"state":"working","agentWait":null}]}]});
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "worker::tests::a_ci_write_keeps_a_stall_cleared_by_another_command",
            "--nocapture",
        ])
        .current_dir(&bot)
        .env_clear()
        .env("HOME", &home)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .env("TEST_LOST_EDIT_CHILD", &head)
        .env("ORCA_AGENT_SESSION_ID", "chat")
        .env("TEST_WORKERS", record.to_string())
        .env("TEST_CALLS", home.join("calls"))
        .env(
            "PLOT_SESSION_ORCA",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/session/orca"),
        )
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn a_lost_agent_wakes_the_manager_also_with_a_saved_session() {
    use std::os::unix::fs::PermissionsExt;
    const SID: &str = "00000000-0000-4000-8000-000000000099";
    if let Ok(wakes) = std::env::var("TEST_LOST_AGENT_CHILD") {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let bot = home.join(".orca/bots/demo");
        let dir = bot.join(".slopmeister-tmp/worker-watch");
        let worker = Member {
            workspace: home.join("demo-lost").to_str().unwrap().into(),
            session: SID.into(),
            since: 1,
            ..member()
        };
        let config =
            json!({"owner":{"workspace":bot,"run":"bot:Demo","handle":"chat"},"workers":[worker]});
        watch::save(&dir.join("roster.json"), &config).unwrap();
        watch::sample(&dir, &config, std::slice::from_ref(&worker)).unwrap();
        let due = watch::load(&dir.join("due.json")).unwrap();
        if wakes == "true" {
            let due = due.expect("no wake");
            assert_eq!(due["workers"][0]["review"], "nudge");
            assert_eq!(due["workers"][0]["orcaSessionId"], SID);
        } else {
            assert_eq!(due, None);
        }
        return;
    }
    let agent = |id: &str| json!({"agentType":"codex","orcaSessionId":id,"hasLivePty":true,"state":"working","agentWait":null});
    let other = "00000000-0000-4000-8000-000000000098";
    for (name, wakes, agents, reply) in [
        ("gone", true, json!([]), json!({"truncated":false})),
        ("cut list", false, json!([]), json!({"truncated":true})),
        (
            "host left out",
            false,
            json!([]),
            json!({"truncated":false,"hostScope":{"omittedHostIds":["local"]}}),
        ),
        (
            "two agents",
            false,
            json!([agent(SID), agent(other)]),
            json!({"truncated":false}),
        ),
        (
            "new session",
            false,
            json!([agent(other)]),
            json!({"truncated":false}),
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let bot = home.join(".orca/bots/demo");
        let dir = bot.join(".slopmeister-tmp/worker-watch");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(bot.join("bot.json"), r#"{"id":"demo"}"#).unwrap();
        let ws = home.join("demo-lost");
        std::fs::create_dir(&ws).unwrap();
        let mut record = reply;
        record["worktrees"] = json!([{"path":ws,"agents":agents}]);
        let calls = home.join("calls");
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "worker::tests::a_lost_agent_wakes_the_manager_also_with_a_saved_session",
                "--nocapture",
            ])
            .current_dir(&bot)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("TEST_LOST_AGENT_CHILD", wakes.to_string())
            .env("ORCA_AGENT_SESSION_ID", "chat")
            .env("TEST_WORKERS", record.to_string())
            .env("TEST_CALLS", &calls)
            .env(
                "PLOT_SESSION_ORCA",
                concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/session/orca"),
            )
            .status()
            .unwrap();
        assert!(status.success(), "{name}");
        let log = std::fs::read_to_string(&calls).unwrap();
        assert_eq!(
            log.contains("demo-lost: first wake, no agent runs in Orca."),
            wakes,
            "{name}: {log}"
        );
    }
}

#[test]
fn a_new_wake_drops_a_worker_that_recovered() {
    use std::os::unix::fs::PermissionsExt;
    const NAMES: [&str; 6] = ["works", "counted", "stands", "missing", "away", "new"];
    let sid = |n: usize| format!("00000000-0000-4000-8000-{n:012}");
    if std::env::var_os("TEST_RECOVERED_CHILD").is_some() {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let bot = home.join(".orca/bots/demo");
        let dir = bot.join(".slopmeister-tmp/worker-watch");
        let t = now();
        let items: Vec<_> = (0..NAMES.len())
            .map(|n| Member {
                workspace: home.join(NAMES[n]).to_str().unwrap().into(),
                session: sid(n),
                since: 1,
                host: if NAMES[n] == "away" { "other" } else { "local" }.into(),
                ..member()
            })
            .collect();
        let config =
            json!({"owner":{"workspace":bot,"run":"bot:Demo","handle":"chat"},"workers":items});
        watch::save(&dir.join("roster.json"), &config).unwrap();
        let old = [
            items[0].item("nudge"),
            items[0].item("over-limit"),
            items[1].item("count-unknown"),
            items[2].item("nudge"),
            items[2].item("count-unknown"),
            items[3].item("nudge"),
            items[3].item("count-unknown"),
            items[4].item("nudge"),
            items[4].item("count-unknown"),
        ];
        watch::save(&dir.join("due.json"), &json!({"workers":old})).unwrap();
        // The first `quiet` workers had their wake five minutes ago. The others had none, and
        // a worker that nobody can read is not due again.
        let round = |quiet: usize| {
            let at = t - 5 * MINUTE;
            let rows = items.iter().enumerate().map(|(n, w)| {
                let sent = if n < quiet { (1, at) } else { (0, 0) };
                let restart = if matches!(NAMES[n], "missing" | "away") { t } else { 0 };
                json!({"host":w.host,"workspace":w.workspace,"session":w.session,
                    "stall":[0,0,null,sent.0,sent.1,true,restart,0,false,0,1,null,null,null,false,-1,null,{"head":"","runs":{}},0]})
            });
            let rows = rows.collect::<Vec<_>>();
            watch::save(&dir.join("stalls.json"), &json!({"workers":rows})).unwrap();
            watch::sample(&dir, &config, &items).unwrap();
            let due = watch::load(&dir.join("due.json")).unwrap().unwrap();
            let due = due["workers"].as_array().unwrap().iter().map(|v| {
                let path = Path::new(v["workspace"].as_str().unwrap());
                json!([path.file_name().unwrap().to_str(), v["review"]])
            });
            json!(due.collect::<Vec<_>>())
        };
        assert_eq!(
            round(3),
            json!([
                ["works", "over-limit"],
                ["stands", "nudge"],
                ["stands", "count-unknown"],
                ["missing", "nudge"],
                ["missing", "count-unknown"],
                ["away", "nudge"],
                ["away", "count-unknown"],
                ["new", "nudge"]
            ])
        );
        // The first worker stands still again and gets its new wake.
        std::fs::remove_file(home.join("works/work")).unwrap();
        let due = round(0);
        assert!(
            due.as_array().unwrap().contains(&json!(["works", "nudge"])),
            "{due}"
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let bot = home.join(".orca/bots/demo");
    let private = |dir: &Path| {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    private(&bot.join(".slopmeister-tmp/worker-watch"));
    std::fs::write(bot.join("bot.json"), r#"{"id":"demo"}"#).unwrap();
    let mut trees = vec![];
    for (n, name) in NAMES.iter().enumerate() {
        let ws = home.join(name);
        std::fs::create_dir(&ws).unwrap();
        if matches!(*name, "missing" | "away") {
            continue;
        }
        trees.push(json!({"path":ws,"agents":[{"agentType":"claude","orcaSessionId":sid(n),"hasLivePty":true,"state":"working","agentWait":null}]}));
    }
    std::fs::write(home.join("works/work"), "new").unwrap();
    let ws = home.join("counted");
    let launch = home.join(".local/state/slop/launch");
    private(&launch);
    let digest = crate::workspace::hash(ws.as_os_str().as_encoded_bytes());
    watch::save(
        &launch.join(format!("{digest}.json")),
        &json!({"version":1,"state":"confirmed","workspace":ws,"task":"counted","tool":"claude","session_id":sid(1)}),
    )
    .unwrap();
    let logs = home.join(".claude/projects/demo");
    private(&logs);
    let row = json!({"type":"assistant","cwd":ws,"sessionId":sid(1),"timestamp":"2026-01-01T00:00:00Z",
        "message":{"model":"sample","id":"sample","usage":{"input_tokens":42,"output_tokens":1,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}});
    std::fs::write(logs.join(format!("{}.jsonl", sid(1))), format!("{row}\n")).unwrap();
    let bin = home.join("bin");
    std::fs::create_dir(&bin).unwrap();
    slop_testkit::api::write_program(&bin.join("lsof"), "#!/bin/sh\nexit 0\n", 0o700);
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "worker::tests::a_new_wake_drops_a_worker_that_recovered",
            "--nocapture",
        ])
        .current_dir(&bot)
        .env_clear()
        .env("HOME", &home)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .env("TEST_RECOVERED_CHILD", "1")
        .env("ORCA_AGENT_SESSION_ID", "chat")
        .env(
            "TEST_WORKERS",
            json!({"truncated":false,"worktrees":trees}).to_string(),
        )
        .env("TEST_CALLS", home.join("calls"))
        .env(
            "PLOT_SESSION_ORCA",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/session/orca"),
        )
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn a_lost_agent_gets_its_own_window_and_a_restart_ends_it() {
    let w = member();
    let gap = working(Value::Null);
    let gone = json!({"activityRead":true,"state":ORPHAN,"wait":"unknown","workAt":MINUTE,"runningCommand":"unknown"});
    // Two older wakes do not hide the loss.
    let mut p = Progress::default();
    for (minute, action) in [(16, "nudge"), (31, "still-stalled")] {
        assert_eq!(p.stall(&w, &gap, minute * MINUTE), Some(action));
        p.sent(action, minute * MINUTE);
    }
    for minute in [40, 42, 54] {
        assert_eq!(p.stall(&w, &gone, minute * MINUTE), None, "minute {minute}");
        p = roundtrip(&p, &w);
    }
    assert_eq!(p.stall(&w, &gone, 55 * MINUTE), Some("nudge"));
    // The same session comes back within the window and gets a new one.
    let mut p = Progress::default();
    assert_eq!(p.stall(&w, &gap, 14 * MINUTE), None);
    assert_eq!(p.stall(&w, &gone, 16 * MINUTE), None);
    assert_eq!(p.stall(&w, &gap, 30 * MINUTE), None);
    assert_eq!(p.stall(&w, &gap, 44 * MINUTE), None);
    assert_eq!(p.stall(&w, &gap, 45 * MINUTE), Some("nudge"));
    // Its shipping permission starts no CI write.
    let mut row = json!({"state":"working","ci":{"provider":"github","host":"github.com","project":"example/demo",
        "branch":"task-1","head":"0123456789abcdef0123456789abcdef01234567","shipping":true}});
    assert!(watch::ci_target(&w, &row).is_some());
    row["state"] = ORPHAN.into();
    assert!(watch::ci_target(&w, &row).is_none());
    // What a leftover process writes or runs neither delays the wake nor repeats it.
    let mut p = Progress::default();
    assert_eq!(p.stall(&w, &gap, 14 * MINUTE), None);
    for minute in 16..=60 {
        let mut busy = gone.clone();
        busy["workAt"] = (minute * MINUTE).into();
        busy["notesAt"] = (minute * MINUTE).into();
        busy["runningCommand"] = command_row("cargo", 1, minute * 1000)["runningCommand"].clone();
        let action = match minute {
            31 => Some("nudge"),
            46 => Some("still-stalled"),
            _ => None,
        };
        assert_eq!(p.stall(&w, &busy, minute * MINUTE), action, "{minute}");
        if let Some(action) = action {
            p.sent(action, minute * MINUTE);
        }
    }
    // A new session starts at its arming, also when old files are the only sign of work.
    let w = Member {
        since: 60 * MINUTE,
        ..member()
    };
    let mut p = Progress::default();
    assert_eq!(p.stall(&w, &gone, 62 * MINUTE), None);
    assert_eq!(p.stall(&w, &gone, 75 * MINUTE), Some("nudge"));
}

#[test]
fn a_wait_gets_one_wake_after_its_time() {
    const HOUR: u64 = 60 * MINUTE;
    let w = member();
    let row = |line: &str, notes: u64| json!({"activityRead":true,"state":"done","wait":null,"waiting":true,"waitingOn":line,"notesAt":notes});
    for (line, written, due) in [
        ("build", 10 * HOUR, 12 * HOUR),
        (
            "build, look again 14:30 UTC",
            10 * HOUR,
            14 * HOUR + 30 * MINUTE,
        ),
        ("build, look again 10:00 UTC", 10 * HOUR + 1, 10 * HOUR + 1),
        (
            "build, look again 01:15 UTC",
            23 * HOUR,
            25 * HOUR + 15 * MINUTE,
        ),
        ("build, look again 23 Dec 08:00 UTC", 20 * HOUR, 32 * HOUR),
        (
            "mail, look again on the next notice, at the latest 02:50 UTC",
            HOUR,
            2 * HOUR + 50 * MINUTE,
        ),
        (
            "23 Dec 08:00 UTC (09:00 Berlin), MQTT first. Look again 07:30 UTC.",
            41 * MINUTE,
            7 * HOUR + 30 * MINUTE,
        ),
        ("build, look again 25:00 UTC", 10 * HOUR, 12 * HOUR),
    ] {
        let mut p = Progress::default();
        let r = row(line, written);
        if due > written {
            assert_eq!(p.wait(&w, &r, due - 1), None, "{line}");
        }
        let item = p.wait(&w, &r, due).expect(line);
        assert_eq!(item["review"], "wait-over");
        assert_eq!(item["waitingOn"], line);
        // An undelivered wake comes again, a delivered one never, also after other edits in the notes.
        assert!(p.wait(&w, &r, due + 1).is_some(), "{line}");
        p.sent("wait-over", due + 1);
        assert!(!p.has_stall_notice());
        p.clear_stall(due + 2);
        p = roundtrip(&p, &w);
        assert_eq!(p.wait(&w, &row(line, due + 3), due + 50 * HOUR), None);
        // A new session keeps the mark. A changed line is a new wait.
        let mut next = Progress::default();
        next.keep_wait(Some(&p.record(&w)));
        assert_eq!(next.wait(&w, &r, due + 50 * HOUR), None, "{line}");
        let changed = row("review", due + 3);
        assert_eq!(next.wait(&w, &changed, due + HOUR), None);
        assert!(next.wait(&w, &changed, due + 2 * HOUR + 3).is_some());
    }
    // A failed read and a lost agent leave the wait alone. An ended wait can start again.
    let mut p = Progress::default();
    let r = row("build", 10 * HOUR);
    assert_eq!(p.wait(&w, &r, 10 * HOUR), None);
    let mut other = r.clone();
    other["activityRead"] = false.into();
    assert_eq!(p.wait(&w, &other, 13 * HOUR), None);
    other = r.clone();
    other["state"] = ORPHAN.into();
    assert_eq!(p.wait(&w, &other, 13 * HOUR), None);
    let ended =
        json!({"activityRead":true,"state":"working","wait":null,"waiting":false,"waitingOn":null});
    assert_eq!(p.wait(&w, &ended, 13 * HOUR), None);
    assert_eq!(p.wait(&w, &row("build", 14 * HOUR), 15 * HOUR), None);
}

#[test]
fn files_of_one_folder_all_count_and_a_linked_folder_never_does() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let ws = root.join("demo");
    let git = |args: &[&str]| {
        let mut cmd = std::process::Command::new("git");
        assert!(cmd.current_dir(&ws).args(args).status().unwrap().success());
    };
    for dir in ["demo/a", "demo/b", "outside"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
        for name in ["one", "two"] {
            std::fs::write(root.join(dir).join(name), name).unwrap();
        }
    }
    git(&["init", "-q"]);
    git(&["add", "a", "b"]);
    std::fs::remove_dir_all(ws.join("b")).unwrap();
    std::os::unix::fs::symlink(root.join("outside"), ws.join("b")).unwrap();
    let after = |file: &str, mode: u32| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(root.join(file), mode).unwrap();
        activity::read(&ws, now()).unwrap()["removed"].clone()
    };
    let first = after("demo/a/two", 0o644);
    let changed = after("demo/a/two", 0o600);
    assert_ne!(first, changed);
    for file in ["outside/one", "outside/two"] {
        assert_eq!(after(file, 0o600), changed, "{file}");
    }
    // A deleted file, a deleted folder and a file in its place are no fault either.
    std::fs::remove_file(ws.join("a/one")).unwrap();
    std::fs::remove_file(ws.join("b")).unwrap();
    assert!(after("demo/a/two", 0o600).is_string());
    std::fs::write(ws.join("b"), "file").unwrap();
    assert!(after("demo/a/two", 0o600).is_string());
}
