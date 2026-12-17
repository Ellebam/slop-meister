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
    assert_eq!(
        cancel.actions,
        vec![CiAction::Cancel {
            target: target.clone(),
            run_id: 49425025817
        }]
    );
    assert!(cancel.alert.is_none());
    assert!(cancel.fast_tick);

    // Persisting across timer restart preserves cancel state and sends rerun once cancelled.
    p = roundtrip(&p, &w);
    let cancelled = ci_run(49425025817, 1, RunState::Cancelled, 100 * MINUTE);
    let rerun = p.ci(&w, &target, &[cancelled], 111 * MINUTE);
    assert_eq!(
        rerun.actions,
        vec![CiAction::Rerun {
            target: target.clone(),
            run_id: 49425025817
        }]
    );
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
    let d2 = p.ci(
        &w,
        &target,
        &[ci_run(500, 1, RunState::Cancelled, 100 * MINUTE)],
        111 * MINUTE,
    );
    assert_eq!(d2.actions.len(), 1);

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
    let _ = p.ci(
        &w,
        &target,
        &[ci_run(600, 1, RunState::QueuedUnstarted, 10 * MINUTE)],
        20 * MINUTE,
    );
    let rerun = p.ci(
        &w,
        &target,
        &[ci_run(600, 1, RunState::Cancelled, 10 * MINUTE)],
        21 * MINUTE,
    );
    assert_eq!(rerun.actions.len(), 1);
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
    assert_eq!(
        d1.actions,
        vec![CiAction::Cancel {
            target: target.clone(),
            run_id: 102
        }]
    );

    // Two stalled runs on a new head: both get one restart each.
    let mut target2 = target;
    target2.head = "fedcba9876543210fedcba9876543210fedcba98".into();
    let r1 = ci_run(201, 1, RunState::QueuedUnstarted, 30 * MINUTE);
    let r2 = ci_run(202, 1, RunState::QueuedUnstarted, 30 * MINUTE);
    let d2 = p.ci(&w, &target2, &[r1, r2], 40 * MINUTE);
    assert_eq!(
        d2.actions,
        vec![
            CiAction::Cancel {
                target: target2.clone(),
                run_id: 201
            },
            CiAction::Cancel {
                target: target2,
                run_id: 202
            },
        ]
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
    assert_eq!(
        rerun.actions,
        vec![CiAction::Rerun {
            target: target_allow,
            run_id: 801
        }]
    );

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
    p_ext.clear_unsent_cancel(&target_ext.head, 801);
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
