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
    // 1. Idle codex with persistent helpers and startup shell under node_repl -> None.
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
        None
    );

    // 2. Idle claude with caffeinate + direct and shell-wrapped startup MCP servers + zombie -> None.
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
        None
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

    // Linux counters: brackets and spaces in the name, a reused PID and a short line.
    let stat = "402 (a) b (c) S 401 402 402 0 -1 4194304 9 0 0 0 12 3 0 0 20 0 1 0 5";
    assert_eq!(command::parse_stat_cpu_ms(stat, 401), Some(150));
    assert_eq!(command::parse_stat_cpu_ms(stat, 400), None);
    assert_eq!(command::parse_stat_cpu_ms("402 (a) S 401", 401), None);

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

    // 5. Nested agent (`claude -> bash -> claude`) picks root occupant; two independent roots return None; missing occupant returns None.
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
}

#[test]
fn running_local_command_pauses_up_to_limit_without_clearing_escalations() {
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
    // After escalation, observing a running command never clears notices or board.
    r["runningCommand"] = json!({"name": "sleep", "ageMinutes": 35, "ageSeconds": 2100});
    assert_eq!(p.stall(&w, &r, 36 * MINUTE), Some("escalate"));
    p.board = Some(json!({"number": 42, "url": "https://example.invalid"}));
    p.sent("escalate", 36 * MINUTE);
    r["runningCommand"] = json!({"name": "cargo", "ageMinutes": 1, "ageSeconds": 60});
    assert_eq!(p.stall(&w, &r, 38 * MINUTE), None);
    r["runningCommand"] = Value::Null;
    assert_eq!(p.stall(&w, &r, 55 * MINUTE), None);
    assert_eq!(
        p.board,
        Some(json!({"number": 42, "url": "https://example.invalid"}))
    );

    // 2. Repeated short failing commands without real progress must still nudge within 35 minutes.
    let mut p2 = Progress::default();
    let short = json!({
        "activityRead": true,
        "state": "working",
        "wait": null,
        "runningCommand": {"name": "cargo", "ageMinutes": 1, "ageSeconds": 60}
    });
    assert_eq!(p2.stall(&w, &short, 16 * MINUTE), None);
    assert_eq!(p2.stall(&w, &short, 35 * MINUTE - 1), None);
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
fn escalation_question_names_worker_task_host_evidence_and_owners() {
    let w = Member {
        host: "worker-host".into(),
        workspace: "/work/demo-245-watch-status".into(),
        session: "00000000-0000-4000-8000-000000000001".into(),
        nudged: 1_766_313_000_000,
        since: 1_766_311_200_000,
    };
    let mut p = Progress::default();
    let row = json!({
        "activityRead": true,
        "state": "working",
        "tool": "agy",
        "repo": "demo-repo",
        "task": "demo-245-watch-status",
        "wait": null,
        "workAt": 1_766_311_200_000u64,
        "notesAt": 1_766_311_800_000u64,
        "runningCommand": {"name": "sleep", "ageMinutes": 36, "ageSeconds": 2160}
    });
    assert_eq!(p.stall(&w, &row, 1_766_313_900_000), Some("escalate"));
    let q = watch::escalation_question("bot:Demo", &w, &row, &p, "0123456789abcdef");
    let title = q["title"].as_str().unwrap();
    let context = q["context"].as_str().unwrap();
    let options = q["options"].as_array().unwrap();
    assert!(
        title.contains("demo-245-watch-status") && title.contains("worker-host"),
        "{title}"
    );
    assert!(
        context.contains("demo-245-watch-status (agy) on worker-host")
            && context.contains("Task: demo-245-watch-status in demo-repo")
            && context.contains("running local command sleep for 36m")
            && context.contains("UTC")
            && context.contains("0123456789abcdef"),
        "{context}"
    );
    assert!(options.len() >= 3);
    assert!(options.iter().all(|o| {
        let s = o.as_str().unwrap();
        s.contains("bot:Demo") || s.contains("Operator")
    }));

    // Escalation firing while a command runs names the command, age, and 20m CPU stall cause.
    let mut short_row = row;
    short_row["runningCommand"] =
        json!({"name": "cargo", "ageMinutes": 1, "ageSeconds": 60, "cpuMs": 0});
    let short_q = watch::escalation_question("bot:Demo", &w, &short_row, &p, "0123456789abcdef");
    let short_ctx = short_q["context"].as_str().unwrap();
    assert!(
        short_ctx.contains("running local command cargo for 1m (no CPU progress for 20m)")
            && !short_ctx.contains("over 20m limit"),
        "{short_ctx}"
    );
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
    }
    // A worker that lost its agent cannot resume when a wait ends, so `no-orca-agent` stays eligible.
    let mut p_orphan = Progress::default();
    let orphan = json!({"activityRead": true, "state": ORPHAN, "wait": "unknown", "waiting": true});
    assert_eq!(p_orphan.stall(&w, &orphan, 31 * MINUTE), Some("escalate"));
    let mut w_fresh = member();
    w_fresh.nudged = 0;
    let mut p_orphan_fresh = Progress::default();
    assert_eq!(
        p_orphan_fresh.stall(&w_fresh, &orphan, 16 * MINUTE),
        Some("nudge")
    );
}

#[test]
fn done_turn_without_wait_wakes_manager_before_board_escalation() {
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
    // An unconfirmed pending board receipt keeps its wake time and state for legacy reconciliation.
    p.board = Some(json!({"pending": true}));
    p.clear_stall(26 * MINUTE);
    assert_eq!(p.board.as_ref().unwrap()["pending"], true);
    assert_eq!(p.last_wake(), 25 * MINUTE);
    assert!(p.has_stall_notice());

    // Once no board post is pending, clear_stall resets the stall notice cleanly.
    p.board = None;
    p.clear_stall(26 * MINUTE);
    assert!(!p.has_stall_notice());
    assert_eq!(p.last_wake(), 0);
    w.nudged = 0;
    assert_eq!(p.stall(&w, &r, 45 * MINUTE), None);
    assert_eq!(p.stall(&w, &r, 46 * MINUTE), Some("nudge"));
    p.sent("nudge", 46 * MINUTE);
    // Only if the manager does not act within 15 minutes does escalation fire.
    assert_eq!(p.stall(&w, &r, 60 * MINUTE), None);
    assert_eq!(p.stall(&w, &r, 61 * MINUTE), Some("escalate"));
}

#[test]
fn running_command_cpu_progress_pauses_past_20m_and_flat_cpu_stalls() {
    let w = member();
    // 1. Long local command (e.g. gate > 20m) with growing CPU time never nudges or escalates.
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
            "ageMinutes": 22,
            "ageSeconds": 22 * 60,
            "cpuMs": 0,
            "cpuPids": {"100": 0, "304": 0}
        }
    });
    assert_eq!(
        p_sleep_loop.stall(&w, &stall_loop, 22 * MINUTE),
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

fn command_row(state: &str, minute: u64, cpu: Option<u64>) -> Value {
    let command = cpu.map(
        |ms| json!({"name": "test", "ageSeconds": minute * 60, "cpuMs": ms, "cpuPids": {"7": ms}}),
    );
    json!({"activityRead": true, "state": state, "wait": null, "waiting": false,
            "responseAt": MINUTE, "runningCommand": command})
}

#[test]
fn failed_process_reads_do_not_hide_a_hung_command() {
    let w = member();
    // A hung command stays reported when some samples miss it.
    let mut p = Progress::default();
    assert_eq!(
        p.stall(&w, &command_row("working", 60, Some(3000)), 60 * MINUTE),
        None
    );
    assert_eq!(
        p.stall(&w, &command_row("working", 0, None), 74 * MINUTE),
        None
    );
    let r = command_row("working", 76, Some(3000));
    assert_eq!(p.stall(&w, &r, 76 * MINUTE), None);
    let r = command_row("working", 80, Some(3000));
    assert_eq!(p.stall(&w, &r, 80 * MINUTE), Some("nudge"));
}

#[test]
fn quiet_command_first_seen_late_gets_no_extra_time() {
    let w = member();
    // A quiet command first seen late gets no extra time.
    let mut p = Progress::default();
    assert_eq!(
        p.stall(&w, &command_row("working", 19, Some(0)), 40 * MINUTE),
        None
    );
    let r = command_row("working", 20, Some(0));
    assert_eq!(p.stall(&w, &r, 41 * MINUTE), Some("nudge"));
}

#[test]
fn reused_pid_counts_from_its_own_value() {
    let w = member();
    // A reused PID with a lower counter counts from its own value.
    let mut p = Progress::default();
    assert_eq!(
        p.stall(&w, &command_row("working", 1, Some(3000)), 2 * MINUTE),
        None
    );
    for minute in (4..44).step_by(2) {
        let r = command_row("working", minute, Some((minute - 4) * 15 / 2));
        assert_eq!(p.stall(&w, &r, minute * MINUTE), None, "{minute}");
    }
}

#[test]
fn command_progress_outlives_the_command_and_counts_in_small_steps() {
    let w = member();
    // 1. Wake in one gap, a 14 minute test, then a check in the next gap: no board question.
    let mut p = Progress::default();
    assert_eq!(
        p.stall(&w, &command_row("working", 0, None), 16 * MINUTE),
        Some("nudge")
    );
    p.sent("nudge", 16 * MINUTE);
    for age in (0..14).step_by(2) {
        let r = command_row("working", age, Some(1_000 * age));
        assert_eq!(p.stall(&w, &r, (18 + age) * MINUTE), None);
        p = roundtrip(&p, &w);
    }
    let gap = command_row("working", 0, None);
    assert_eq!(p.stall(&w, &gap, 32 * MINUTE), None);
    // The worker stopped after its last command progress at minute 30.
    assert_eq!(p.stall(&w, &gap, 45 * MINUTE - 1), None);
    assert_eq!(p.stall(&w, &gap, 45 * MINUTE), Some("escalate"));

    // A new quiet command after a gap gets its own 20 minutes, also without CPU data.
    for cpu in [Some(0), None] {
        let command = |minute: u64, age: u64, cpu: Option<u64>| {
            let mut r = command_row("working", age, Some(0));
            r["runningCommand"]["cpuMs"] = json!(cpu);
            (r, minute * MINUTE)
        };
        let mut p = Progress::default();
        for (r, t) in [
            command(2, 0, cpu),
            (gap.clone(), 12 * MINUTE),
            command(16, 0, cpu),
            command(34, 18, cpu),
        ] {
            assert_eq!(p.stall(&w, &r, t), None, "{cpu:?} at {t}");
            p = roundtrip(&p, &w);
        }
        let (r, t) = command(36, 20, cpu);
        assert_eq!(p.stall(&w, &r, t), Some("nudge"), "{cpu:?}");
    }

    // Use in the first minutes after a notice counts, and use before it does not.
    let mut p = Progress::default();
    assert_eq!(
        p.stall(&w, &command_row("working", 0, Some(0)), 2 * MINUTE),
        None
    );
    let r = command_row("working", 20, Some(0));
    assert_eq!(p.stall(&w, &r, 22 * MINUTE), Some("nudge"));
    p.sent("nudge", 22 * MINUTE);
    for minute in (24..44).step_by(2) {
        let r = command_row("working", minute - 2, Some(150));
        assert_eq!(p.stall(&w, &r, minute * MINUTE), None, "{minute}");
        p = roundtrip(&p, &w);
    }

    // After a notice, or first seen late, a watch at 15 ms per sample is progress again.
    for (noticed, start) in [(true, 22), (false, 25)] {
        let mut p = Progress::default();
        if noticed {
            assert_eq!(
                p.stall(&w, &command_row("working", 0, Some(30)), 2 * MINUTE),
                None
            );
            let r = command_row("working", 20, Some(30));
            assert_eq!(p.stall(&w, &r, 22 * MINUTE), Some("nudge"));
            p.sent("nudge", 22 * MINUTE);
        }
        for minute in (start..start + 40).step_by(2) {
            let mut r = command_row("working", minute, Some(40 + (minute - start) * 15 / 2));
            if !noticed {
                r["workAt"] = json!(start * MINUTE);
            }
            assert_eq!(p.stall(&w, &r, minute * MINUTE), None, "{noticed} {minute}");
            p = roundtrip(&p, &w);
        }
    }

    // 2. A build watch at 15 ms per sample stays quiet, also with a value a remote host made up.
    let mut p = Progress::default();
    for minute in (2..90).step_by(2) {
        let r = command_row("working", minute, Some(160 + minute * 15 / 2));
        assert_eq!(p.stall(&w, &r, minute * MINUTE), None, "minute {minute}");
        p = roundtrip(&p, &w);
    }
    let mut r = command_row("working", 90, Some(u64::MAX));
    r["runningCommand"]["cpuPids"] = json!({"7": u64::MAX, "8": u64::MAX});
    assert_eq!(p.stall(&w, &r, 90 * MINUTE), None);

    // 3. After the turn ended, a server that uses 300 ms in 20 minutes does not hide the worker.
    let mut p = Progress::default();
    assert_eq!(
        p.stall(&w, &command_row("done", 0, Some(100)), 2 * MINUTE),
        None
    );
    assert_eq!(
        p.stall(&w, &command_row("done", 19, Some(385)), 21 * MINUTE),
        None
    );
    assert_eq!(
        p.stall(&w, &command_row("done", 20, Some(400)), 22 * MINUTE),
        Some("nudge")
    );
    // Seen first at 25 minutes, the same server cannot have made progress in that time.
    let mut p = Progress::default();
    assert_eq!(
        p.stall(&w, &command_row("done", 25, Some(400)), 25 * MINUTE),
        Some("nudge")
    );
}

#[test]
fn notes_lines_are_read_anywhere_up_to_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("demo");
    std::fs::create_dir(&ws).unwrap();
    let lines = "- Waiting on: review\nContext recovery owner: bot:Demo\n";
    for (size, found) in [(0, true), (28 << 10, true), (1 << 20, false)] {
        let text = "- history line\n".repeat(size / 15 + usize::from(size > 0)) + lines;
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
    for kind in ["host:", "run:run_"] {
        let line = |n: usize| format!("Context recovery owner: {kind}{}", "a".repeat(n));
        assert!(activity::owner(&line(64)).is_some(), "{kind}");
        assert_eq!(activity::owner(&line(65)), None, "{kind}");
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
    std::fs::write(&fake_lsof, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&fake_lsof, std::fs::Permissions::from_mode(0o700)).unwrap();
    let bad_orca = home.join("bad-orca");
    std::fs::write(&bad_orca, "#!/bin/sh\nprintf 'not-json\\n'\n").unwrap();
    std::fs::set_permissions(&bad_orca, std::fs::Permissions::from_mode(0o700)).unwrap();
    let calls = home.join("calls");
    for (mode, orca_path) in [
        (
            "orphan",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/session/orca"),
        ),
        ("bad-orca", bad_orca.to_str().unwrap()),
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

#[test]
fn legacy_pending_board_record_reconciles_with_old_question() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    if std::env::var_os("TEST_LEGACY_RECONCILE_CHILD").is_some() {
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
        // Legacy pending record has no stored "question" field.
        watch::save(
            &dir.join("stalls.json"),
            &json!({"workers":[{"host":"local","workspace":ws,"session":"",
                "stall":[0,0,null,1,1,true,0,0,false,0,1,null,null,null,false,0,{"pending":true},{"head":"","runs":{}}]}]}),
        )
        .unwrap();
        let key = json!([worker, 1u64]).to_string();
        let expected_ref = crate::workspace::hash(key.as_bytes())[..16].to_owned();
        let expected_q = crate::board::legacy_escalate_question(&expected_ref);
        let board_dir = home.join("s/slopmeister/board");
        std::fs::create_dir_all(&board_dir).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&board_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let listener = UnixListener::bind(board_dir.join("agent.sock")).unwrap();
        let q_clone = expected_q.clone();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&sock).read_line(&mut line).unwrap();
                let req: Value = serde_json::from_str(&line).unwrap();
                if req["op"] == "list" {
                    let mut row = q_clone.clone();
                    row["number"] = 77.into();
                    row["state"] = "open".into();
                    writeln!(sock, "{}", json!({"questions":[row]})).unwrap();
                } else {
                    assert_eq!(req["op"], "post");
                    assert_eq!(req["question"], q_clone);
                    writeln!(
                        sock,
                        "{}",
                        json!({"number":77,"url":"https://example.invalid/77"})
                    )
                    .unwrap();
                }
            }
        });
        watch::sample(&dir, &config, std::slice::from_ref(&worker)).unwrap();
        server.join().unwrap();
        let due = watch::load(&dir.join("due.json")).unwrap().unwrap();
        assert_eq!(due["workers"][0]["board"]["number"], 77);
        return;
    }
    let tmp = tempfile::Builder::new()
        .prefix("w")
        .tempdir_in("/tmp")
        .unwrap();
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
            "worker::tests::legacy_pending_board_record_reconciles_with_old_question",
            "--nocapture",
        ])
        .current_dir(&bot)
        .env_clear()
        .env("HOME", &home)
        .env("XDG_STATE_HOME", home.join("s"))
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("TEST_LEGACY_RECONCILE_CHILD", "1")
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
}
