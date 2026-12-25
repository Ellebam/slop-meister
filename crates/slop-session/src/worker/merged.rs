use super::ci::{Provider, Target};
use regex::Regex;
use serde_json::Value;
use std::{sync::LazyLock, time::Duration};

// A bare `#12` can also be an issue or a question, so it does not count.
static PULL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"https://github\.com/([A-Za-z0-9-]+/[A-Za-z0-9_.-]+)/pull/([0-9]{1,9})\b",
        r"|(?:^|[^A-Za-z0-9_./-])([A-Za-z0-9-]+/[A-Za-z0-9_.-]+)#([0-9]{1,9})\b",
        r"|\b(?:PR|[Pp]ull request) ?#?([0-9]{1,9})\b",
    ))
    .unwrap()
});

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Pull {
    pub project: String,
    pub number: u64,
}

impl Pull {
    pub fn name(&self) -> String {
        format!("{}#{}", self.project.to_ascii_lowercase(), self.number)
    }
}

/// The first pull request on GitHub that the waiting line names. A short form needs a worker whose
/// repository is on GitHub, so that no project name of another forge goes there.
pub(super) fn named(row: &Value) -> Option<Pull> {
    let own = Target::from_value(&row["ci"]).filter(|t| t.provider == Provider::Github);
    PULL.captures_iter(row["waitingOn"].as_str()?)
        .find_map(|c| {
            let text = |i: usize| c.get(i).map(|m| m.as_str());
            let own = own.as_ref().map(|t| t.project.as_str());
            let (project, number) = match (text(1), text(3)) {
                (Some(link), _) => (link, text(2)),
                (_, Some(short)) => (own.map(|_| short)?, text(4)),
                _ => (own?, text(5)),
            };
            Some(Pull {
                project: project.into(),
                number: number?.parse().ok().filter(|n| *n > 0)?,
            })
        })
}

/// Sends the mail and tells whether it is done. A repeat with the same number arrives only once.
pub(super) fn send(to: &[String], pull: &Pull, number: &str) -> bool {
    let name = format!("{}#{}", pull.project, pull.number);
    let subject = format!("Merged: {name}");
    let body = format!(
        "The pull request {name} in your waiting line is merged.\nThis is information from the worker watch, no order and no approval. Check the pull request yourself, then go on or change the waiting line in your notes.\n"
    );
    let mut args = vec!["orchestration", "send"];
    args.extend(to.iter().map(String::as_str));
    args.extend(["--type", "handoff", "--subject", &subject]);
    args.extend(["--body-file", "-", "--json", "--full"]);
    let sent = crate::mail::send_once(&args, Some(number), &body, Duration::from_secs(20));
    // A mismatch means that this number already carried a mail to this worker.
    let used = |e: &str| e.contains("request_mismatch");
    sent["sent"] == true || sent["error"].as_str().is_some_and(used)
}
