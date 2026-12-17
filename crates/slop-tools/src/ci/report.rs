use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn changes(first: &Run, r: &Run) {
    let jobs: Vec<_> = r
        .jobs
        .iter()
        .filter(|j| {
            !first.jobs.iter().any(|a| {
                (a.id == j.id && j.attempt <= a.attempt && j.result == a.result)
                    || (a.name == j.name
                        && a.result == j.result
                        && ["started_at", "completed_at"]
                            .iter()
                            .all(|k| a.native[*k].is_string() && a.native[*k] == j.native[*k]))
            })
        })
        .map(|j| json!({"id":j.id,"name":j.name,"attempt":j.attempt,"result":j.result}))
        .collect();
    println!("{}", json!({"run":r.url,"result":r.result,"jobs":jobs}));
}

#[derive(Default)]
struct Failures {
    tests: BTreeSet<String>,
    unread: bool,
}
impl Context {
    fn failed(&self, run: &Run) -> Result<BTreeMap<String, Failures>> {
        let mut first = BTreeMap::<String, Failures>::new();
        if self.provider != Provider::Github {
            for j in run.jobs.iter().filter(|j| j.attempt > 1) {
                first.entry(j.name.clone()).or_default();
            }
            return Ok(first);
        }
        static PATTERN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
            Regex::new(r"FAILED ([A-Za-z0-9_./-]+(?:::[A-Za-z0-9_]+)+(?:\[[A-Za-z0-9_.-]+\])?)")
                .unwrap()
        });
        let pattern = &*PATTERN;
        for j in self.pages(&format!("{}/attempts/1/jobs", run.prefix), Some("jobs"))? {
            if !matches!(j["conclusion"].as_str(), Some("failure" | "timed_out")) {
                continue;
            }
            let row = first.entry(text(&j["name"])?.into()).or_default();
            if let Ok(log) = number(&j["id"]).and_then(|id| self.logs(id)) {
                for m in pattern.captures_iter(&log) {
                    if m[1].len() <= 300 {
                        row.tests.insert(m[1].to_owned());
                    }
                }
            } else {
                row.unread = true;
            }
        }
        Ok(first)
    }
    pub(super) fn flakes(&self, r: &Run) {
        if !r.complete || r.generation < 2 {
            return;
        }
        let mut names: BTreeSet<_> = r.jobs.iter().map(|j| &j.name).collect();
        for j in &r.jobs {
            if !passed(&j.result) {
                names.remove(&j.name);
            }
        }
        if names.is_empty() {
            return;
        }
        let Ok(first) = self.failed(r) else {
            println!("{}", json!({"flaky_unread":INVALID}));
            return;
        };
        let runs = if self.provider == Provider::Github {
            vec![
                format!("{}/attempts/1", r.url),
                format!("{}/attempts/{}", r.url, r.generation),
            ]
        } else {
            vec![r.url.clone()]
        };
        for (name, row) in first {
            if !names.contains(&name) {
                continue;
            }
            let job: String = name.chars().take(300).collect();
            for test in row.tests.iter().take(20) {
                println!("{}", json!({"flaky":test,"job":job,"runs":runs}));
            }
            if row.tests.is_empty() || row.unread {
                let mut value = json!({"flaky":job,"job":job,"runs":runs});
                if row.unread {
                    value["tests"] = json!("unread")
                }
                println!("{value}");
            }
        }
    }
}
