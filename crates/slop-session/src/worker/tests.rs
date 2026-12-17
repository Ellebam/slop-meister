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
