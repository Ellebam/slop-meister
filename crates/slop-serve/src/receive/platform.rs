//! The computers, CI jobs and GitHub events of a snapshot. `docs/ikarus-live-data.md` describes the block that the page gets.
use super::{
    host,
    snapshot::{branch, id, millis, stamp, text, word},
};
use serde_json::{Value, json};

/// The oldest sample, in milliseconds, that still says how a computer is.
const COMPUTER: i64 = 60_000;
/// The same for the readings of GitHub and of the CI jobs.
const SERVICE: i64 = 120_000;
/// How long an event stays in the block.
pub(crate) const EVENT: i64 = 180_000;

pub(crate) const COMPUTERS: usize = 32;
pub(crate) const JOBS: usize = 50;
pub(crate) const EVENTS: usize = 200;

fn percent(v: &Value) -> &Value {
    if v.as_f64().is_some_and(|n| (0.0..=100.0).contains(&n)) {
        v
    } else {
        &Value::Null
    }
}

/// Keeps only the known fields. Whether a sample is too old is decided in `aged`.
pub(super) fn clean(block: &Value) -> Option<Value> {
    block.as_object()?;
    let list = |v: &Value, limit| {
        v.as_array()
            .into_iter()
            .flatten()
            .take(limit)
            .cloned()
            .collect::<Vec<_>>()
    };
    let computers: Vec<_> = list(&block["computers"], COMPUTERS)
        .iter()
        .filter(|c| host(text(&c["id"])))
        .map(|c| {
            json!({"id":c["id"],"sampledAt":stamp(&c["sampledAt"]),
            "cpu":percent(&c["cpu"]),"memory":percent(&c["memory"])})
        })
        .collect();
    let services: Vec<_> = list(&block["services"], 1)
        .iter()
        .filter(|s| s["id"] == "github")
        .map(|s| json!({"id":"github","sampledAt":stamp(&s["sampledAt"])}))
        .collect();
    let events: Vec<_> = list(&block["events"], EVENTS)
        .iter()
        .filter_map(|e| {
            let key = id(text(&e["id"]));
            let kind = word(
                &e["kind"],
                "run started|run passed|run failed|run cancelled|push|pull request|merge",
            );
            let at = stamp(&e["at"])?;
            (!key.is_empty() && !kind.is_empty())
                .then(|| json!({"id":key,"kind":kind,"at":at,"branch":branch(text(&e["branch"]))}))
        })
        .collect();
    let mut out = json!({"computers":computers,"services":services,"events":events});
    let ci = &block["ci"];
    if host(text(&ci["computer"])) {
        let jobs: Vec<_> = list(&ci["jobs"], JOBS)
            .iter()
            .filter_map(|j| {
                let key = id(text(&j["id"]));
                let state = word(&j["state"], "queued|running|passed|failed");
                (!key.is_empty() && !state.is_empty()).then(|| json!({"id":key,"state":state}))
            })
            .collect();
        out["ci"] =
            json!({"computer":ci["computer"],"sampledAt":stamp(&ci["sampledAt"]),"jobs":jobs})
    }
    Some(out)
}

/// Says for the moment `at` what is up and what is unknown. An unknown thing keeps its name and loses its values.
/// A time after `at` is broken, for the page too. So the caller reads the clock after the block.
pub(crate) fn aged(block: &mut Value, at: i64) {
    let age = |v: &Value| millis(v).map(|t| at - t);
    let state = |up| if up { "up" } else { "unknown" };
    let recent = |v: &Value, limit| age(v).is_some_and(|age| (0..=limit).contains(&age));
    for c in block["computers"].as_array_mut().into_iter().flatten() {
        let up =
            recent(&c["sampledAt"], COMPUTER) && c["cpu"].is_number() && c["memory"].is_number();
        c["state"] = state(up).into();
        if !up {
            c["cpu"] = Value::Null;
            c["memory"] = Value::Null;
        }
    }
    for s in block["services"].as_array_mut().into_iter().flatten() {
        s["state"] = state(recent(&s["sampledAt"], SERVICE)).into()
    }
    if let Some(ci) = block.get_mut("ci") {
        let up = recent(&ci["sampledAt"], SERVICE);
        ci["state"] = state(up).into();
        if !up {
            ci["jobs"] = json!([])
        }
    }
    if let Some(events) = block["events"].as_array_mut() {
        events.retain(|e| recent(&e["at"], EVENT))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example that the page is tested with is what this side sends.
    #[test]
    fn the_shared_example_is_what_the_server_sends() {
        let example: Value =
            serde_json::from_str(include_str!("../../../../fixtures/ikarus/platform.json"))
                .unwrap();
        let at = millis(&example["sampledAt"]).unwrap();
        let mut block = clean(&example["platform"]).unwrap();
        aged(&mut block, at);
        // The viewer adds the label and replaces the branch by the session.
        let mut wanted = example["platform"].clone();
        for c in wanted["computers"].as_array_mut().unwrap() {
            c.as_object_mut().unwrap().remove("label");
        }
        for e in wanted["events"].as_array_mut().unwrap() {
            e.as_object_mut().unwrap().remove("session");
            e["branch"] = "".into()
        }
        assert_eq!(block, wanted);
    }

    #[test]
    fn a_row_without_a_known_word_or_id_is_dropped() {
        let at = "2026-01-05T12:00:00.000Z";
        let block = clean(&json!({
            "ci":{"computer":"oak","jobs":[{"id":"1","state":"passed"},{"id":"","state":"passed"},{"id":"2","state":"fine"}]},
            "events":[{"id":"push:1","kind":"push","at":at},{"id":"<b>","kind":"push","at":at},{"id":"push:2","kind":"party","at":at}]}))
        .unwrap();
        assert_eq!(block["ci"]["jobs"], json!([{"id":"1","state":"passed"}]));
        assert_eq!(
            block["events"],
            json!([{"id":"push:1","kind":"push","at":at,"branch":""}])
        );
    }

    #[test]
    fn only_a_young_and_whole_sample_is_up() {
        let time = |t: i64| crate::receive::snapshot::iso(t);
        let at = 1_800_000_000_000;
        let computer = |sampled: Value, cpu: Value, memory: Value| {
            let mut block = clean(&json!({"computers":[
                {"id":"pine","sampledAt":sampled,"cpu":cpu,"memory":memory}]}))
            .unwrap();
            aged(&mut block, at);
            block["computers"][0].take()
        };
        let up = computer(json!(time(at - 60_000)), json!(0), json!(100));
        assert_eq!((&up["state"], &up["cpu"]), (&json!("up"), &json!(0)));
        for (sampled, cpu, memory) in [
            (json!(time(at - 60_001)), json!(1), json!(1)),
            (json!(time(at + 1)), json!(1), json!(1)),
            (json!("yesterday"), json!(1), json!(1)),
            (Value::Null, json!(1), json!(1)),
            (json!(time(at)), Value::Null, json!(1)),
            (json!(time(at)), json!(1), json!(100.1)),
            (json!(time(at)), json!(-1), json!(1)),
            (json!(time(at)), json!("1"), json!(1)),
        ] {
            let row = computer(sampled, cpu, memory);
            assert_eq!(row["state"], "unknown", "{row}");
            assert!(row["cpu"].is_null() && row["memory"].is_null(), "{row}");
            assert_eq!(row["id"], "pine", "an unknown computer keeps its name");
        }
        let ci = |age: i64| {
            let mut block = clean(&json!({"services":[{"id":"github","sampledAt":time(at - age)}],
                "ci":{"computer":"oak","sampledAt":time(at - age),"jobs":[{"id":"1","state":"passed"}]},
                "events":[{"id":"push:1","kind":"push","at":time(at - age)}]}))
            .unwrap();
            aged(&mut block, at);
            block
        };
        let young = ci(120_000);
        assert_eq!(
            (&young["ci"]["state"], &young["services"][0]["state"]),
            (&json!("up"), &json!("up"))
        );
        let old = ci(180_001);
        assert_eq!(old["ci"]["state"], "unknown");
        assert_eq!(old["services"][0]["state"], "unknown");
        assert_eq!(
            old["ci"]["jobs"],
            json!([]),
            "an old passed job is not shown as passed"
        );
        assert_eq!(old["events"], json!([]));
    }
}
