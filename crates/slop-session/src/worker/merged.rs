use super::{
    ci::{Provider, Target},
    progress::Member,
};
use regex::Regex;
use serde_json::Value;
use slop_core::api::hex::sha256;
use std::{sync::LazyLock, time::Duration};

// A bare `#12` can also be an issue or a question, so it does not count.
static PULL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"https://github\.com/([A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9_.-]+)/pull/([0-9]{1,9})\b",
        r"|\b(?:PR|[Pp]ull request) ?#?([0-9]{1,9})\b",
        r"|(?:^|[^A-Za-z0-9_./-])([A-Za-z0-9-]+/[A-Za-z0-9_.-]+)#([0-9]{1,9})\b",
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

/// The first pull request on GitHub that the waiting line names. A short form counts only for the
/// worker's own repository on GitHub and beside no other link, so that no project name of another
/// forge goes there.
pub(super) fn named(row: &Value) -> Option<Pull> {
    let line = row["waitingOn"].as_str()?;
    let foreign = line.replace("https://github.com/", "").contains("://") || line.contains("git@");
    let own = Target::from_value(&row["ci"])
        .filter(|t| t.provider == Provider::Github && !foreign)
        .map(|t| t.project);
    PULL.captures_iter(line).find_map(|c| {
        let text = |i: usize| c.get(i).map(|m| m.as_str());
        let (project, number) = match (text(1), text(4)) {
            (Some(link), _) => (link, text(2)),
            (_, Some(short)) => (
                own.as_deref().filter(|o| o.eq_ignore_ascii_case(short))?,
                text(5),
            ),
            _ => (own.as_deref()?, text(3)),
        };
        Some(Pull {
            project: project.into(),
            number: number?.parse().ok().filter(|n| *n > 0)?,
        })
    })
}

/// The same worker and pull request always get the same number, so Orca delivers a repeat only once.
pub(super) fn number(w: &Member, pull: &Pull) -> String {
    let h = sha256(format!(
        "merged\n{}\n{}\n{}",
        w.host,
        w.workspace,
        pull.name()
    ));
    format!(
        "{}-{}-4{}-8{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..15],
        &h[15..18],
        &h[18..30]
    )
}

/// Sends the mail and tells whether it is done.
pub(super) fn send(to: &[String], w: &Member, pull: &Pull) -> bool {
    let name = format!("{}#{}", pull.project, pull.number);
    let subject = format!("Merged: {name}");
    let body = format!(
        "The pull request {name} in your waiting line is merged.\nThis is information from the worker watch, no order and no approval. Check the pull request yourself, then go on or change the waiting line in your notes.\n"
    );
    let mut args = vec!["orchestration", "send"];
    args.extend(to.iter().map(String::as_str));
    args.extend(["--type", "handoff", "--subject", &subject]);
    args.extend(["--body-file", "-", "--json", "--full"]);
    let sent = crate::mail::send_once(
        &args,
        Some(&number(w, pull)),
        &body,
        Duration::from_secs(20),
    );
    // A mismatch means that this number already carried a mail to this worker.
    let used = |e: &str| e.contains("request_mismatch");
    sent["sent"] == true || sent["error"].as_str().is_some_and(used)
}
