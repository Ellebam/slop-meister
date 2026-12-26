use super::*;
use std::collections::HashMap;

const START: i64 = 1_800_000_000_000;

/// An invented GitHub with its own clock. Every call takes a tenth of a second.
struct Fake {
    now: i64,
    answers: HashMap<String, Value>,
    calls: Vec<(i64, String)>,
    left: [i64; 2],
    reset: Option<i64>,
    refuse: Option<u16>,
    down: bool,
    /// Paths without any answer, and the time that each such call takes.
    dead: Vec<String>,
    wait: i64,
}

impl Fake {
    fn new() -> Self {
        Self {
            now: START,
            answers: HashMap::new(),
            calls: vec![],
            left: [5000; 2],
            reset: Some((START + HOUR) / 1000),
            refuse: None,
            down: false,
            dead: vec![],
            wait: 100,
        }
    }
    fn set(&mut self, path: &str, body: Value) {
        self.answers.insert(path.into(), body);
    }
    fn runs(&mut self, rows: Value) {
        self.set("actions/runs?", json!({"workflow_runs":rows}))
    }
    fn count(&self, part: &str) -> usize {
        self.calls.iter().filter(|(_, p)| p.contains(part)).count()
    }
}

impl Source for Fake {
    fn now(&self) -> i64 {
        self.now
    }
    fn get(&mut self, path: &str, etag: &str) -> Option<Reply> {
        self.now += 100;
        self.calls.push((self.now, path.into()));
        if self.down || self.dead.iter().any(|p| path.contains(p.as_str())) {
            self.now += self.wait - 100;
            return None;
        }
        let body = self
            .answers
            .iter()
            .find(|(k, _)| path.contains(k.as_str()))
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| match path {
                p if p.contains("/jobs?") => json!({"jobs":[]}),
                p if p.contains("/actions/") => json!({"workflow_runs":[]}),
                _ => json!([]),
            });
        let tag = format!(
            "\"{}\"",
            slop_core::api::hex::sha256(body.to_string().as_bytes())
        );
        let same = tag == etag;
        Some(Reply {
            // An invented answer without a body stands for something that was deleted.
            status: self.refuse.unwrap_or(match &body {
                Value::Null => 404,
                _ if same => 304,
                _ => 200,
            }),
            etag: tag,
            left: Some(self.left[usize::from(!path.contains("/actions/runs"))]),
            reset: self.reset,
            body: if same { Value::Null } else { body },
        })
    }
}

fn github(names: &[&str]) -> Github {
    let runner = Runner {
        label: "own".into(),
        computer: "oak".into(),
    };
    Github::with(names, Some(runner))
}

fn step(github: &mut Github, fake: &mut Fake) -> Value {
    fake.now += 30_000;
    github.round(fake);
    github.block(fake.now)
}

fn run(id: u64, status: &str, conclusion: Value, at: i64) -> Value {
    json!({"id":id,"run_attempt":1,"status":status,"conclusion":conclusion,"head_branch":"pond",
        "updated_at":iso(at),"repository":{"id":1},"head_repository":{"id":1}})
}

fn work(id: u64, status: &str, conclusion: Value, at: i64, label: &str) -> Value {
    json!({"id":id,"status":status,"conclusion":conclusion,"labels":["linux",label],
        "completed_at":if status == "completed" { iso(at) } else { None }})
}

fn told(block: &Value) -> Vec<(String, String, String)> {
    let row = |e: &Value, k: &str| text(&e[k]).to_owned();
    block["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (row(e, "id"), row(e, "kind"), row(e, "branch")))
        .collect()
}

fn states(block: &Value) -> Vec<String> {
    let jobs = block["ci"]["jobs"].as_array().unwrap();
    jobs.iter()
        .map(|j| format!("{} {}", text(&j["id"]), text(&j["state"])))
        .collect()
}

#[test]
fn no_hour_has_more_calls_than_planned() {
    let names = ["a/a", "a/b", "a/c", "a/d"];
    for (names, pace) in [
        (&names[..2], 30_000),
        (&names[..], 30_000),
        (&names[..], 1000),
    ] {
        let (mut github, mut fake) = (github(names), Fake::new());
        fake.runs(
            (1..=40)
                .map(|id| run(id, "in_progress", Value::Null, START))
                .collect(),
        );
        while fake.now < START + 3 * HOUR {
            let (start, before) = (fake.now, fake.calls.len());
            github.round(&mut fake);
            assert!(fake.calls.len() - before <= 16);
            fake.now = fake.now.max(start + pace)
        }
        let times: Vec<_> = fake.calls.iter().map(|(t, _)| *t).collect();
        let most = (0..times.len())
            .map(|i| times[i..].partition_point(|t| *t < times[i] + HOUR))
            .max();
        assert_eq!(
            most,
            Some(1920),
            "the worst case reaches the limit and stays there"
        );
        assert!(
            times.last().unwrap() > &(START + 2 * HOUR),
            "it goes on in the next hour"
        );
    }
}

#[test]
fn a_low_counter_pauses_only_its_own_calls_until_the_reset() {
    let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
    fake.left = [250, 5000];
    step(&mut github, &mut fake);
    step(&mut github, &mut fake);
    assert_eq!(fake.count("actions/runs?"), 2, "250 left is still enough");
    fake.left = [249, 5000];
    step(&mut github, &mut fake);
    for _ in 0..5 {
        step(&mut github, &mut fake);
    }
    assert_eq!(fake.count("actions/runs?"), 3);
    assert_eq!(fake.count("pulls?"), 8);
    let mut block = github.block(fake.now);
    crate::receive::platform::aged(&mut block, fake.now);
    assert_eq!(block["services"][0]["state"], "unknown");
    assert_eq!(block["ci"]["state"], "unknown");
    fake.now = START + HOUR;
    fake.left = [5000, 5000];
    step(&mut github, &mut fake);
    assert_eq!(fake.count("actions/runs?"), 4, "it goes on after the reset");
}

#[test]
fn a_refusal_or_a_strange_reset_still_pauses() {
    // GitHub refuses a burst with a high counter. Both counters then rest for five minutes.
    for status in [403, 429] {
        let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
        fake.refuse = Some(status);
        for _ in 0..10 {
            step(&mut github, &mut fake);
        }
        assert_eq!(fake.calls.len(), 2, "one refusal for each counter");
        fake.refuse = None;
        step(&mut github, &mut fake);
        assert_eq!(fake.calls.len(), 5);
    }
    // Without a time for the reset it is one minute, and never more than an hour.
    for (reset, pause) in [(None, 60_000), (Some(START), HOUR)] {
        let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
        (fake.left, fake.reset) = ([249; 2], reset);
        step(&mut github, &mut fake);
        fake.now += pause - 31_000;
        step(&mut github, &mut fake);
        assert_eq!(fake.calls.len(), 2, "{reset:?}");
        fake.left = [5000; 2];
        step(&mut github, &mut fake);
        assert_eq!(fake.calls.len(), 5, "{reset:?}");
    }
}

#[test]
fn each_event_is_told_once_and_old_ones_never() {
    let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
    let pull = |id: u64, made: i64, merged: Option<i64>, fork: bool| {
        json!({"id":id,"created_at":iso(made),"merged_at":merged.and_then(iso),
            "head":{"ref":"pond","repo":{"id":if fork {2} else {1}}},"base":{"repo":{"id":1}}})
    };
    let push = |id: u64, kind: &str, at: i64, name: &str| json!({"id":id,"activity_type":kind,"timestamp":iso(at),"ref":name});
    // The first reading only says what is there, even for the last seconds.
    fake.runs(json!([
        run(1, "in_progress", Value::Null, START),
        run(2, "completed", json!("success"), START)
    ]));
    fake.set("pulls?", json!([pull(1, START, None, false)]));
    fake.set(
        "activity?",
        json!([push(1, "push", START, "refs/heads/pond")]),
    );
    assert_eq!(told(&step(&mut github, &mut fake)), []);
    let at = fake.now + 20_000;
    let mut fork = run(8, "in_progress", Value::Null, at);
    fork["head_repository"]["id"] = 2.into();
    fake.runs(json!([
        fork,
        run(1, "completed", json!("failure"), at),
        run(2, "completed", json!("success"), START),
        run(3, "completed", json!("success"), at),
        run(4, "completed", json!("skipped"), at),
        run(5, "completed", json!("cancelled"), at),
        run(6, "queued", Value::Null, at),
        // It comes back onto the list because others were deleted.
        run(7, "completed", json!("success"), START - HOUR),
    ]));
    fake.set(
        "pulls?",
        json!([
            pull(1, START, Some(at), false),
            pull(2, at, None, true),
            pull(3, START - HOUR, None, false)
        ]),
    );
    fake.set(
        "activity?",
        json!([
            push(1, "push", START, "refs/heads/pond"),
            push(2, "branch_creation", at, "refs/heads/feature/pond"),
            push(3, "pr_merge", at, "refs/heads/main"),
            push(4, "branch_deletion", at, "refs/heads/pond"),
            push(5, "push", at, "refs/tags/v1"),
        ]),
    );
    let row =
        |id: &str, kind: &str, branch: &str| (id.to_string(), kind.to_string(), branch.to_string());
    let first = [
        // The branch of a fork never points to a worker.
        row("run:8:1:started", "run started", ""),
        row("run:1:1:ended", "run failed", "pond"),
        row("run:3:1:started", "run started", "pond"),
        row("run:3:1:ended", "run passed", "pond"),
        row("run:5:1:started", "run started", "pond"),
        row("run:5:1:ended", "run cancelled", "pond"),
        row("pull:1:merged", "merge", "pond"),
        row("pull:2:opened", "pull request", ""),
        row("push:2", "push", "feature/pond"),
    ];
    assert_eq!(told(&step(&mut github, &mut fake)), first);
    assert_eq!(told(&step(&mut github, &mut fake)), first, "once each");
    // A second attempt keeps the number of the run.
    let mut again = run(1, "in_progress", Value::Null, fake.now + 20_000);
    again["run_attempt"] = 2.into();
    fake.runs(json!([again]));
    let second = told(&step(&mut github, &mut fake));
    assert_eq!(
        second.last(),
        Some(&row("run:1:2:started", "run started", "pond"))
    );
    // Nobody saw what happened while GitHub did not answer.
    fake.down = true;
    for _ in 0..8 {
        step(&mut github, &mut fake);
    }
    fake.down = false;
    fake.runs(json!([run(9, "in_progress", Value::Null, fake.now)]));
    assert_eq!(told(&step(&mut github, &mut fake)), []);
}

#[test]
fn a_job_goes_from_queued_to_finished_also_the_last_one() {
    let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
    fake.runs(json!([run(1, "in_progress", Value::Null, START)]));
    fake.set("runs/1/jobs", json!({"jobs":[
        work(11, "in_progress", Value::Null, 0, "own"), work(12, "queued", Value::Null, 0, "own"),
        work(13, "in_progress", Value::Null, 0, "github"), work(14, "completed", json!("skipped"), START, "own")]}));
    let block = step(&mut github, &mut fake);
    assert_eq!(states(&block), ["11 running", "12 queued"]);
    assert_eq!(block["ci"]["computer"], "oak");
    // The run ends, and its last job is read once more.
    let end = fake.now + 20_000;
    fake.runs(json!([
        run(1, "completed", json!("failure"), end),
        run(2, "completed", json!("success"), end)
    ]));
    fake.set("runs/1/jobs", json!({"jobs":[
        work(11, "completed", json!("success"), end, "own"), work(12, "completed", json!("timed_out"), end, "own"),
        work(15, "completed", json!("cancelled"), end, "own")]}));
    // This run started and ended between two readings.
    fake.set(
        "runs/2/jobs",
        json!({"jobs":[work(21, "completed", json!("success"), end + 1000, "own")]}),
    );
    assert_eq!(
        states(&step(&mut github, &mut fake)),
        ["12 failed", "21 passed", "11 passed"]
    );
    let calls = fake.count("/jobs?");
    step(&mut github, &mut fake);
    assert_eq!(
        fake.count("/jobs?"),
        calls,
        "an ended run is not read again"
    );
    fake.now = end + FINISHED - 31_000;
    assert_eq!(states(&step(&mut github, &mut fake)).len(), 3);
    assert_eq!(
        states(&step(&mut github, &mut fake)).len(),
        0,
        "a finished job stays ten minutes"
    );
    assert!(github.runs.is_empty(), "nothing is kept for ever");
}

#[test]
fn each_repository_follows_its_own_runs() {
    let (mut github, mut fake) = (github(&["a/a", "a/b"]), Fake::new());
    let jobs =
        |id: u64, status: &str, end: Value| json!({"jobs":[work(id, status, end, START, "own")]});
    fake.set(
        "a/a/actions/runs?",
        json!({"workflow_runs":[run(1, "in_progress", Value::Null, START),
            run(3, "completed", json!("success"), START)]}),
    );
    let mut second = vec![run(2, "in_progress", Value::Null, START)];
    fake.set("a/b/actions/runs?", json!({"workflow_runs":second}));
    // For a moment every job has ended while the run goes on.
    fake.set("runs/1/jobs", jobs(11, "completed", json!("success")));
    fake.set("runs/2/jobs", jobs(21, "queued", Value::Null));
    let block = step(&mut github, &mut fake);
    assert_eq!(states(&block), ["21 queued", "11 passed"]);
    let first = fake.now;
    fake.set("runs/1/jobs", jobs(12, "in_progress", Value::Null));
    // The jobs of a new run cannot be read yet. Until the last reading the list was whole.
    second.push(run(4, "queued", Value::Null, START));
    fake.set("a/b/actions/runs?", json!({"workflow_runs":second}));
    fake.set("runs/4/jobs", json!({"message":"broken"}));
    let block = step(&mut github, &mut fake);
    assert_eq!(states(&block), ["12 running", "21 queued"]);
    let sampled = millis(&block["ci"]["sampledAt"]);
    assert!(sampled.is_some_and(|t| t <= first), "{sampled:?}");
    assert_eq!(fake.count("a/a/actions/runs/1/jobs"), 2);
    assert_eq!(fake.count("a/b/actions/runs/2/jobs"), 2);
    assert_eq!(
        fake.count("runs/3/jobs"),
        0,
        "it had ended before the first reading"
    );
}

#[test]
fn an_unchanged_deleted_or_stuck_run_does_not_stop_the_list() {
    let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
    let up = |block: &Value, at: i64| {
        let mut block = block.clone();
        crate::receive::platform::aged(&mut block, at);
        block["ci"]["state"] == "up"
    };
    let open = |id| run(id, "in_progress", Value::Null, START);
    let running = |id| json!({"jobs":[work(id, "in_progress", Value::Null, 0, "own")]});
    fake.runs(json!([open(1), open(2)]));
    fake.set("runs/1/jobs", running(11));
    fake.set("runs/2/jobs", running(21));
    for _ in 0..10 {
        step(&mut github, &mut fake);
    }
    let block = github.block(fake.now);
    assert!(
        up(&block, fake.now),
        "an unchanged list is a reading like any other"
    );
    assert_eq!(states(&block), ["11 running", "21 running"]);
    // Somebody deletes the second run.
    fake.runs(json!([open(1)]));
    fake.set("runs/2/jobs", Value::Null);
    for _ in 0..10 {
        step(&mut github, &mut fake);
    }
    let block = github.block(fake.now);
    assert!(up(&block, fake.now));
    assert_eq!(states(&block), ["11 running"]);
    // The first run ends, and GitHub never ends its job. After ten minutes nobody asks any more.
    fake.runs(json!([run(1, "completed", json!("failure"), fake.now)]));
    step(&mut github, &mut fake);
    let ended = fake.now;
    while fake.now < ended + FINISHED - 60_000 {
        step(&mut github, &mut fake);
    }
    let calls = fake.count("runs/1/jobs");
    assert_eq!(states(&step(&mut github, &mut fake)), ["11 running"]);
    assert_eq!(fake.count("runs/1/jobs"), calls + 1);
    for _ in 0..3 {
        step(&mut github, &mut fake);
    }
    let calls = fake.count("runs/1/jobs");
    assert_eq!(states(&step(&mut github, &mut fake)).len(), 0);
    assert_eq!(fake.count("runs/1/jobs"), calls);
}

#[test]
fn a_repository_named_actions_keeps_both_counters_apart() {
    let (mut github, mut fake) = (github(&["a/actions"]), Fake::new());
    fake.left[0] = RESERVE - 1;
    for _ in 0..3 {
        step(&mut github, &mut fake);
    }
    assert_eq!(fake.count("/actions/runs"), 1);
    assert_eq!(fake.count("/pulls"), 3);
    assert_eq!(fake.count("/activity"), 3);
}

#[test]
fn an_unreadable_run_off_the_list_ends_and_a_running_one_stays() {
    let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
    let open = |id| run(id, "in_progress", Value::Null, START);
    fake.runs(json!([open(1), open(2)]));
    for (path, id) in [("runs/1/jobs", 11), ("runs/2/jobs", 21)] {
        fake.set(
            path,
            json!({"jobs":[work(id, "in_progress", Value::Null, 0, "own")]}),
        );
    }
    step(&mut github, &mut fake);
    // Newer runs push both off the list. One is still running, the other has only broken answers.
    fake.runs(json!([]));
    fake.set("runs/2/jobs", json!({"jobs":"broken"}));
    let off = fake.now;
    while fake.now < off + FINISHED - 60_000 {
        step(&mut github, &mut fake);
    }
    assert_eq!(github.runs.len(), 2);
    for _ in 0..4 {
        step(&mut github, &mut fake);
    }
    let block = step(&mut github, &mut fake);
    assert_eq!(states(&block), ["11 running"]);
    assert_eq!(github.runs.len(), 1);
}

#[test]
fn a_run_without_an_answer_does_not_hold_back_the_newer_ones() {
    let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
    let mut rows: Vec<_> = (1..=4)
        .map(|id| run(id, "in_progress", Value::Null, START))
        .collect();
    for id in 1..=4 {
        fake.set(
            &format!("runs/{id}/jobs"),
            json!({"jobs":[work(id * 10, "in_progress", Value::Null, 0, "own")]}),
        );
    }
    // Two of them, so that they also come one after the other.
    fake.dead = vec!["runs/1/jobs".into(), "runs/2/jobs".into()];
    fake.runs(json!(rows));
    let state = |github: &Github, at| {
        let mut block = github.block(at);
        crate::receive::platform::aged(&mut block, at);
        block["ci"]["state"].clone()
    };
    for _ in 0..4 {
        step(&mut github, &mut fake);
        assert_eq!(state(&github, fake.now), "unknown");
    }
    assert_eq!(
        states(&github.block(fake.now)),
        ["30 running", "40 running"]
    );
    // They end and still have no answer. Nobody says that they passed, and after ten minutes they are gone.
    for row in &mut rows[..2] {
        *row = run(
            row["id"].as_u64().unwrap(),
            "completed",
            json!("success"),
            fake.now,
        );
    }
    fake.runs(json!(rows));
    let ended = fake.now;
    while fake.now < ended + FINISHED {
        step(&mut github, &mut fake);
        assert_eq!(state(&github, fake.now), "unknown");
        assert_eq!(
            states(&github.block(fake.now)),
            ["30 running", "40 running"]
        );
    }
    for _ in 0..4 {
        step(&mut github, &mut fake);
    }
    assert_eq!(state(&github, fake.now), "up");
    assert_eq!(
        states(&github.block(fake.now)),
        ["30 running", "40 running"]
    );
    let calls = fake.count("runs/1/jobs");
    step(&mut github, &mut fake);
    assert_eq!(fake.count("runs/1/jobs"), calls);
}

#[test]
fn a_rerun_without_an_answer_does_not_show_the_jobs_of_the_first_try() {
    let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
    step(&mut github, &mut fake);
    let end = fake.now + 20_000;
    fake.runs(json!([run(1, "completed", json!("success"), end)]));
    let passed = json!({"jobs":[work(11, "completed", json!("success"), end, "own")]});
    fake.set("runs/1/jobs", passed);
    assert_eq!(states(&step(&mut github, &mut fake)), ["11 passed"]);
    let mut again = run(1, "in_progress", Value::Null, fake.now);
    again["run_attempt"] = 2.into();
    fake.runs(json!([again]));
    fake.dead = vec!["runs/1/jobs".into()];
    for _ in 0..5 {
        assert_eq!(states(&step(&mut github, &mut fake)).len(), 0);
    }
    let mut block = github.block(fake.now);
    crate::receive::platform::aged(&mut block, fake.now);
    assert_eq!(block["ci"]["state"], "unknown");
}

#[test]
fn ended_runs_without_an_answer_are_all_gone_after_ten_minutes() {
    let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
    let rows = |status: &str, conclusion: Value, at| {
        json!(
            (1..=25)
                .map(|id| run(id, status, conclusion.clone(), at))
                .collect::<Vec<_>>()
        )
    };
    fake.dead = vec!["/jobs?".into()];
    fake.runs(rows("in_progress", Value::Null, START));
    step(&mut github, &mut fake);
    fake.runs(rows("completed", json!("success"), fake.now));
    step(&mut github, &mut fake);
    let seen = fake.now;
    while fake.now <= seen + FINISHED {
        assert!(!github.runs.is_empty());
        step(&mut github, &mut fake);
    }
    let mut block = step(&mut github, &mut fake);
    crate::receive::platform::aged(&mut block, fake.now);
    assert_eq!(
        (github.runs.len(), &block["ci"]["state"]),
        (0, &json!("up"))
    );
}

#[test]
fn a_silent_github_ends_the_round_soon() {
    let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
    fake.runs(
        (1..=25)
            .map(|id| run(id, "in_progress", Value::Null, START))
            .collect(),
    );
    step(&mut github, &mut fake);
    fake.wait = 10_000;
    // The lists still answer and the jobs do not, then nothing does.
    for (dead, down, calls) in [("/jobs?", false, 5), ("nothing", true, 1)] {
        fake.dead = vec![dead.into()];
        fake.down = down;
        for _ in 0..20 {
            let (before, start) = (fake.calls.len(), fake.now + 30_000);
            step(&mut github, &mut fake);
            assert_eq!(fake.calls.len() - before, calls);
            assert!(fake.now - start <= 21_000, "{}", fake.now - start);
        }
    }
}

#[test]
fn a_quick_rerun_replaces_the_job_of_the_first_try() {
    let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
    step(&mut github, &mut fake);
    for (id, attempt, conclusion) in [(11, 1, "failure"), (12, 2, "success")] {
        // Each try starts and ends between two readings.
        let end = fake.now + 20_000;
        let mut row = run(1, "completed", json!(conclusion), end);
        row["run_attempt"] = attempt.into();
        fake.runs(json!([row]));
        fake.set(
            "runs/1/jobs",
            json!({"jobs":[work(id, "completed", json!(conclusion), end, "own")]}),
        );
        let block = step(&mut github, &mut fake);
        let state = if attempt == 1 { "failed" } else { "passed" };
        assert_eq!(states(&block), [format!("{id} {state}")]);
    }
}

#[test]
fn one_unread_run_makes_the_ci_list_unsure() {
    let (mut github, mut fake) = (github(&["a/a"]), Fake::new());
    fake.runs(
        (1..=25)
            .map(|id| run(id, "in_progress", Value::Null, START))
            .collect(),
    );
    let sampled = |block: Value| millis(&block["ci"]["sampledAt"]);
    assert_eq!(sampled(step(&mut github, &mut fake)), None);
    assert_eq!(sampled(step(&mut github, &mut fake)), None);
    let third = sampled(step(&mut github, &mut fake));
    assert!(
        third.is_some(),
        "after three rounds of ten every run was read"
    );
    for id in 1..=25 {
        assert!(fake.count(&format!("runs/{id}/jobs")) >= 1);
    }
    // A run that keeps failing to answer holds the time back until the list is unknown.
    fake.set("runs/7/jobs", json!({"message":"broken"}));
    for _ in 0..12 {
        step(&mut github, &mut fake);
    }
    let mut block = github.block(fake.now);
    crate::receive::platform::aged(&mut block, fake.now);
    assert_eq!(block["ci"]["state"], "unknown");
}

#[test]
fn only_a_whole_answer_of_gh_counts() {
    let good = b"HTTP/2.0 200 OK\r\nEtag: W/\"a\"\r\nX-Ratelimit-Remaining: 12\r\nX-Ratelimit-Reset: 34\r\n\r\n[1]";
    let read = reply(good).unwrap();
    assert_eq!(
        (read.status, read.etag.as_str(), read.left, read.reset),
        (200, "W/\"a\"", Some(12), Some(34))
    );
    assert_eq!(read.body, json!([1]));
    assert_eq!(
        reply(b"HTTP/2.0 304 Not Modified\r\n\r\n").unwrap().status,
        304
    );
    // Its tag goes back out as an argument, so only a plain one is kept.
    for tag in ["a b", &"a".repeat(201)] {
        let answer = format!("HTTP/2.0 304 X\r\nEtag: {tag}\r\n\r\n");
        assert_eq!(reply(answer.as_bytes()).unwrap().etag, "");
    }
    for bad in [
        &b""[..],
        b"To get started with GitHub CLI, please run:  gh auth login\n",
        b"HTTP/2.0 200 OK\r\nEtag: a\r\n",
        b"HTTP/2.0 200 OK\r\n\r\n[1",
    ] {
        assert!(reply(bad).is_none());
    }
}
