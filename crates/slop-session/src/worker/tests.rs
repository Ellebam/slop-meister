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
    serde_json::from_value(rec["stall"].clone()).unwrap()
}

#[test]
fn daily_until_harvest_only_with_confirmed_idle() {
    let w = member();
    let mut p = Progress::default();
    let mut r = json!({"activityRead":true,"state":"done","wait":null,"waiting":false,"response":"a","responseAt":MINUTE});
    assert_eq!(p.stall(&w, &r, 20 * MINUTE), None);
    for (time, action) in [
        (21, "nudge"),
        (36, "escalate"),
        (1476, "daily"),
        (2916, "daily"),
    ] {
        assert_eq!(p.stall(&w, &r, time * MINUTE), Some(action));
        p.sent(action, time * MINUTE);
        p = serde_json::from_value(serde_json::to_value(p).unwrap()).unwrap();
        assert_eq!(p.stall(&w, &r, time * MINUTE + 1), None);
    }
    r["waiting"] = true.into();
    assert_eq!(p.stall(&w, &r, 5000 * MINUTE), None);
    r["waiting"] = false.into();
    r["wait"] = "unknown".into();
    assert_eq!(p.stall(&w, &r, 6000 * MINUTE), None);
}

#[test]
fn only_work_postpones_an_escalation() {
    let mut w = member();
    let mut p = Progress::default();
    let mut r = json!({"activityRead":true,"state":"working","wait":null});
    assert_eq!(p.stall(&w, &r, 16 * MINUTE), Some("nudge"));
    w.nudged = 16 * MINUTE;
    p.sent("nudge", w.nudged);
    r["notesAt"] = (30 * MINUTE).into();
    assert_eq!(p.stall(&w, &r, 31 * MINUTE), Some("escalate"));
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
fn offline_board_keeps_the_group_reminder() {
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
        assert_eq!(rows[0]["review"], "escalate");
        assert!(rows[0]["board"]["error"].is_string());
        assert_eq!(rows[1]["review"], "escalate");
        assert_eq!(rows[2]["review"], "nudge");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let bot = home.join(".orca/bots/demo");
    std::fs::create_dir_all(bot.join(".slopmeister-tmp/worker-watch")).unwrap();
    std::fs::write(bot.join("bot.json"), r#"{"id":"demo"}"#).unwrap();
    let calls = home.join("calls");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "worker::tests::offline_board_keeps_the_group_reminder",
            "--nocapture",
        ])
        .current_dir(bot)
        .env_clear()
        .env("HOME", home)
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("TEST_WATCH_CHILD", "1")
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
    assert_eq!(
        std::fs::read_to_string(calls)
            .unwrap()
            .matches("automations")
            .count(),
        1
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
        )
        .unwrap();
        assert_eq!(agy_calls, 1);
        assert_eq!(occ_calls, 1);
        for (i, ws) in path_refs.iter().enumerate() {
            let row = &out[*ws];
            assert!(complete(row), "row {i} incomplete: {row}");
            assert_eq!(row["owner"], "host:local");
            assert!(row["notesAt"].is_u64() && row["workAt"].is_u64());
            assert_eq!(row["meter"]["agy"], i);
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
        // Verify watch::sample() plans no nudge, escalation, count-unknown, or board post.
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
    std::fs::write(&fake_git, "#!/bin/sh\nsleep 4\n").unwrap();
    std::fs::set_permissions(&fake_git, std::fs::Permissions::from_mode(0o700)).unwrap();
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
        std::fs::write(
            &fake_lsof,
            if fail_lsof {
                "#!/bin/sh\nexit 1\n"
            } else {
                "#!/bin/sh\nexit 0\n"
            },
        )
        .unwrap();
        std::fs::set_permissions(&fake_lsof, std::fs::Permissions::from_mode(0o700)).unwrap();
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
