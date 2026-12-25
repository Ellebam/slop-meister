use super::merged::named;
use super::progress::{Member, Progress};
use super::*;

const HOUR: u64 = 60 * MINUTE;

fn member() -> Member {
    Member {
        host: "local".into(),
        workspace: "/work".into(),
        session: "abc".into(),
        since: MINUTE,
        nudged: 0,
    }
}
fn working(command: Value) -> Value {
    json!({"activityRead":true,"state":"working","wait":null,"waiting":false,"runningCommand":command})
}
fn saved(p: &Progress) -> Progress {
    Progress::load_row(&p.record(&member())).unwrap()
}
/// Brings a worker past its first two reminders. The second one leaves at minute 32.
fn reminded(row: &Value) -> Progress {
    let (w, mut p) = (member(), Progress::default());
    p.since = w.since;
    for (minute, action) in [(16, "nudge"), (32, "still-stalled")] {
        assert_eq!(p.stall(&w, row, minute * MINUTE), Some(action));
        assert!(!p.last_stall());
        p.sent(action, minute * MINUTE);
    }
    saved(&p)
}

#[test]
fn a_stall_gets_one_more_reminder_after_eight_hours() {
    let (w, row) = (member(), working(Value::Null));
    let mut p = reminded(&row);
    let late = 32 * MINUTE + 8 * HOUR;
    assert_eq!(p.stall(&w, &row, late - 1), None);
    assert_eq!(p.stall(&w, &row, late), Some("still-stalled"));
    assert!(p.last_stall());
    p.sent("still-stalled", late);
    let mut p = saved(&p);
    assert_eq!(p.stall(&w, &row, late + 100 * HOUR), None);

    // New work starts the count again.
    let mut p = reminded(&row);
    let mut moved = row.clone();
    moved["workAt"] = (7 * HOUR).into();
    assert_eq!(p.stall(&w, &moved, 7 * HOUR), None);
    assert_eq!(p.stall(&w, &moved, 7 * HOUR + 15 * MINUTE), Some("nudge"));
}

#[test]
fn a_finished_worker_gets_no_late_reminder() {
    let w = member();
    let mut done = working(Value::Null);
    done["state"] = "done".into();
    done["response"] = "a".into();
    done["responseAt"] = MINUTE.into();
    let (mut p, mut last) = (Progress::default(), 0);
    p.since = w.since;
    for minute in 1..60 * 24 {
        if let Some(action) = p.stall(&w, &done, minute * MINUTE) {
            p.sent(action, minute * MINUTE);
            p = saved(&p);
            last = minute;
        }
    }
    assert!((1..60).contains(&last), "{last}");

    // It worked before, and now its turn has ended.
    let mut p = reminded(&working(Value::Null));
    done["responseAt"] = (31 * MINUTE).into();
    for minute in 33..60 * 24 {
        if let Some(action) = p.stall(&w, &done, minute * MINUTE) {
            assert!(minute < 120, "{minute}");
            p.sent(action, minute * MINUTE);
        }
    }

    // The loss of its agent does not make a finished worker active, and an active one stays active.
    for (row, reminders) in [(&done, 2), (&working(Value::Null), 3)] {
        let mut p = Progress::default();
        p.since = w.since;
        assert_eq!(p.stall(&w, row, 2 * MINUTE), None);
        let lost = json!({"activityRead":true,"state":ORPHAN,"waiting":false});
        let mut count = 0;
        for minute in 3..60 * 24 {
            if let Some(action) = p.stall(&w, &lost, minute * MINUTE) {
                p.sent(action, minute * MINUTE);
                p = saved(&p);
                count += 1;
            }
        }
        assert_eq!(count, reminders);
    }
}

#[test]
fn a_running_test_wakes_nobody_after_eight_hours() {
    let w = member();
    let late = 32 * MINUTE + 8 * HOUR;
    let test = |minutes: u64, cpu: u64| json!({"name":"cargo","ageSeconds":minutes * 60,"ageMinutes":minutes,"cpuMs":cpu,"cpuPids":{"7":cpu}});
    let mut p = reminded(&working(Value::Null));
    // The test started before the second reminder and goes on.
    for n in 0..60 {
        let row = working(test(8 * 60 + 2 * n, 1000 * (n + 1)));
        assert_eq!(p.stall(&w, &row, late - 10 * MINUTE + 2 * n * MINUTE), None);
    }

    let mut waiting = working(test(5, 100));
    waiting["waiting"] = true.into();
    waiting["waitingOn"] = "the build".into();
    waiting["notesAt"] = MINUTE.into();
    let mut p = Progress::default();
    let first = 2 * HOUR + MINUTE;
    assert!(p.wait(&w, &waiting, first).is_some());
    p.sent("wait-over", first);
    let late = first + 8 * HOUR;
    assert_eq!(p.wait(&w, &waiting, late), None);
    waiting["runningCommand"] = "unknown".into();
    assert_eq!(p.wait(&w, &waiting, late), None);
    // A bare wait and a forgotten server are no work.
    for command in [
        json!({"name":"sleep","ageSeconds":60}),
        json!({"name":"gh pr checks --watch","ageSeconds":60}),
        json!({"name":"node","ageSeconds":8 * 3600}),
        Value::Null,
    ] {
        waiting["runningCommand"] = command.clone();
        assert!(p.wait(&w, &waiting, late).is_some(), "{command}");
    }
    // A change in its files moves the reminder.
    waiting["workAt"] = (first + HOUR).into();
    assert_eq!(p.wait(&w, &waiting, late), None);
    assert!(p.wait(&w, &waiting, late + HOUR).is_some());
}

#[test]
fn a_sent_wait_of_an_older_release_counts_from_now() {
    let w = member();
    let old = json!({"line":"the build","due":HOUR,"sent":true});
    let mut row = Progress::default().record(&w);
    row["wait"] = old;
    let mut p = Progress::load_row(&row).unwrap();
    let r = json!({"activityRead":true,"state":"done","waiting":true,"waitingOn":"the build","notesAt":MINUTE});
    assert_eq!(p.wait(&w, &r, 100 * HOUR), None);
    let mut p = saved(&p);
    assert_eq!(p.wait(&w, &r, 108 * HOUR - 1), None);
    assert_eq!(p.wait(&w, &r, 108 * HOUR).unwrap()["last"], true);
}

#[test]
fn one_pull_request_gets_one_number_until_its_mail_is_done() {
    let mut p = Progress::default();
    let number = p.number("demo/shop#7").unwrap();
    let mut p = saved(&p);
    assert_eq!(p.number("demo/shop#7").as_ref(), Some(&number));
    // A line that changes before the mail is done names another pull request, so its mail is a new one.
    assert_ne!(saved(&p).number("demo/shop#8").unwrap(), number);
    p.mailed("demo/shop#7");
    // A new session keeps the record, and another pull request is a new mail.
    let mut next = Progress::default();
    next.keep_wait(Some(&p.record(&member())));
    assert!(next.told("demo/shop#7"));
    assert_eq!(next.number("demo/shop#7"), None);
    assert_ne!(next.number("demo/shop#8").unwrap(), number);
    // The list stays short and keeps the newest.
    for n in 0..30 {
        next.mailed(&format!("demo/shop#{}", 100 + n));
    }
    assert!(next.told("demo/shop#129") && next.told("demo/shop#110"));
    assert!(!next.told("demo/shop#109"));
}

#[test]
fn a_waiting_line_names_a_pull_request() {
    let ci = |provider: &str, host: &str| json!({"provider":provider,"host":host,"project":"Demo/shop","branch":"task","head":"a".repeat(40),"shipping":false});
    let hub = ci("github", "github.com");
    let lab = ci("gitlab", "gitlab.example");
    let link = "merge of https://github.com/Demo/web.app/pull/12, look again 10:00 UTC";
    for (line, ci, expected) in [
        (link, &hub, Some(("Demo/web.app", 12))),
        (link, &lab, Some(("Demo/web.app", 12))),
        (link, &Value::Null, Some(("Demo/web.app", 12))),
        (
            "merge of Other/web#34 and PR 5",
            &hub,
            Some(("Other/web", 34)),
        ),
        ("(Other/web#34)", &hub, Some(("Other/web", 34))),
        ("PR 5 and Other/web#34", &hub, Some(("Demo/shop", 5))),
        ("Pull request #6 to merge", &hub, Some(("Demo/shop", 6))),
        ("merge of PR #7", &hub, Some(("Demo/shop", 7))),
        // A name of another forge never goes to GitHub.
        ("merge of PR 5", &lab, None),
        ("merge of Other/web#34", &lab, None),
        ("merge of PR 5", &Value::Null, None),
        (
            "PR 5, then https://github.com/Demo/shop/pull/9",
            &lab,
            Some(("Demo/shop", 9)),
        ),
        // Neither a pull request nor its number.
        ("answer 5843 of the board, #12", &hub, None),
        ("https://gitlab.example/a/b/pull/3", &hub, None),
        ("group/sub/web#34", &hub, None),
        ("PR 0", &hub, None),
        ("PR 12345678901", &hub, None),
        ("https://github.com/Demo/shop/issues/9", &hub, None),
    ] {
        let found = named(&json!({"waitingOn":line,"ci":ci}));
        let found = found.as_ref().map(|p| (p.project.as_str(), p.number));
        assert_eq!(found, expected, "{line}");
    }
    assert_eq!(named(&json!({"waitingOn":null,"ci":hub})), None);
}
