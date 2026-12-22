//! What the restart job remembers between two runs.
use super::identity::Identity;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use slop_core::api::state;
use std::{io, path::Path};

const KEPT: usize = 500;
const PATIENCE_MS: u64 = 30 * 60 * 1000;
const REASON_CHARS: usize = 200;

#[derive(Serialize, Deserialize)]
struct Wait {
    session: String,
    since: u64,
    mailed: bool,
}

/// A start that failed. The job tries it once more.
#[derive(Clone, Serialize, Deserialize)]
struct Failed {
    worker: Identity,
    /// The old session still ran one run later, so its start needs all normal checks again.
    alive: bool,
    mailed: bool,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Handled {
    version: u8,
    sessions: Vec<String>,
    #[serde(default)]
    waits: Vec<Wait>,
    #[serde(default)]
    failed: Vec<Failed>,
}

fn cut<T>(list: &mut Vec<T>) {
    list.drain(..list.len().saturating_sub(KEPT));
}

impl Handled {
    pub fn load(file: &Path) -> Result<Self, String> {
        match state::load::<Self>(file) {
            Ok(v) if v.version == 1 => Ok(v),
            Err(e) if e.kind() == io::ErrorKind::NotFound && !file.is_symlink() => Ok(Self {
                version: 1,
                sessions: vec![],
                waits: vec![],
                failed: vec![],
            }),
            _ => Err("unsafe handled state".into()),
        }
    }

    pub fn save(&mut self, file: &Path) -> Result<(), String> {
        cut(&mut self.sessions);
        cut(&mut self.waits);
        cut(&mut self.failed);
        state::save(file, self).map_err(|_| "cannot reserve redispatch".into())
    }

    /// A session that is done, unless its failed start waits for the one more try.
    pub fn closed(&self, session: &str) -> bool {
        self.sessions.iter().any(|s| s == session) && !self.retries(session)
    }

    pub fn retries(&self, session: &str) -> bool {
        let mut failed = self.failed.iter();
        failed.any(|f| f.worker.session_id == session)
    }

    /// Reserve one start. True when the manager has no mail yet about a failed one.
    pub fn reserve(&mut self, worker: &Identity) -> bool {
        let first = !self.sessions.contains(&worker.session_id);
        let mut failed = self.failed.iter();
        let unsent = failed.any(|f| f.worker.session_id == worker.session_id && !f.mailed);
        self.settle(&worker.session_id);
        if first {
            self.sessions.push(worker.session_id.clone());
            // Saved before the start, so a job that dies after the stop is made good too.
            self.failed.push(Failed {
                worker: worker.clone(),
                alive: false,
                mailed: false,
            });
        }
        first || unsent
    }

    pub fn mailed(&mut self, session: &str) {
        for f in self.failed.iter_mut() {
            f.mailed |= f.worker.session_id == session;
        }
    }

    /// Workers whose failed start no later run has looked at yet.
    pub fn stopped(&self) -> Vec<Identity> {
        let failed = self.failed.iter().filter(|f| !f.alive);
        failed.map(|f| f.worker.clone()).collect()
    }

    /// The old session still runs. Its one more try waits for the normal checks.
    pub fn keep(&mut self, session: &str) {
        for f in self.failed.iter_mut() {
            f.alive |= f.worker.session_id == session;
        }
    }

    pub fn settle(&mut self, session: &str) {
        self.failed.retain(|f| f.worker.session_id != session);
    }

    /// Note that a session waits for background work. True once, after 30 minutes.
    pub fn overdue(&mut self, session: &str, now: u64) -> bool {
        let Some(wait) = self.waits.iter_mut().find(|w| w.session == session) else {
            self.waits.push(Wait {
                session: session.into(),
                since: now,
                mailed: false,
            });
            return false;
        };
        if wait.mailed || now.saturating_sub(wait.since) < PATIENCE_MS {
            return false;
        }
        wait.mailed = true;
        true
    }

    /// The mail was refused before it left, so the next run sends it.
    pub fn unsent(&mut self, session: &str) {
        for wait in self.waits.iter_mut().filter(|w| w.session == session) {
            wait.mailed = false;
        }
    }
}

/// The first cause in the reply of a failed start, without secrets, state lists or commands.
pub(super) fn cause(stdout: &[u8], stderr: &[u8]) -> String {
    let reply: Option<Value> = serde_json::from_slice(stdout).ok();
    let error = reply.as_ref().and_then(|r| r["error"].as_str());
    let text = error.map_or_else(
        || String::from_utf8_lossy(stderr).into_owned(),
        str::to_owned,
    );
    // Masked before any cut, because a cut can part a secret from its label.
    let clean = slop_spine::review::redact(&text);
    let line = match error {
        Some(_) => clean.split("; exists: ").next(),
        None => clean.lines().rfind(|l| !l.trim().is_empty()),
    };
    let short: String = line
        .unwrap_or("")
        .trim()
        .chars()
        .take(REASON_CHARS)
        .collect();
    if short.is_empty() {
        return "the launcher gave no reason".into();
    }
    crate::repository::sanitize(&short)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn worker(session: &str) -> Identity {
        serde_json::from_value(json!({"version":1,"state":"confirmed","workspace":"/w/demo","task":"demo","tool":"claude","session_id":session})).unwrap()
    }

    fn empty() -> (tempfile::TempDir, std::path::PathBuf, Handled) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().canonicalize().unwrap().join("handled.json");
        let handled = Handled::load(&file).unwrap();
        (dir, file, handled)
    }

    #[test]
    fn a_wait_gives_one_notice_after_thirty_minutes_across_runs() {
        let (_dir, file, mut handled) = empty();
        let mut notices = 0;
        for run in 0..60 {
            let due = handled.overdue("s1", 1000 + run * 120_000);
            assert_eq!(due, run == 15, "run {run}");
            notices += u32::from(due);
            handled.save(&file).unwrap();
            handled = Handled::load(&file).unwrap();
        }
        assert_eq!(notices, 1);
        assert!(!handled.overdue("s2", 1000 + 60 * 120_000), "own clock");
        handled.unsent("s1");
        assert!(handled.overdue("s1", 1000 + 61 * 120_000));
        assert!(!handled.closed("s1"), "a wait never blocks a restart");
    }

    #[test]
    fn a_failed_start_has_exactly_one_more_try() {
        let (_dir, file, mut handled) = empty();
        let old = worker("s1");
        assert!(handled.reserve(&old));
        handled.save(&file).unwrap();
        let mut handled = Handled::load(&file).unwrap();
        assert!(handled.stopped() == [old.clone()] && !handled.closed("s1"));
        handled.keep("s1");
        assert!(handled.stopped().is_empty() && !handled.closed("s1"));
        handled.mailed("s1");
        assert!(!handled.reserve(&old), "one mail");
        assert!(handled.closed("s1") && handled.failed.is_empty());

        assert!(handled.reserve(&worker("s2")) && handled.reserve(&worker("s2")));
        assert!(!handled.retries("s2"), "a lost mail gives no third start");
        handled.reserve(&worker("s3"));
        handled.settle("s3");
        assert!(handled.closed("s3"), "a good start is not repeated");
    }

    #[test]
    fn state_of_an_older_release_stays_valid() {
        let (_dir, file, _) = empty();
        state::save(&file, &json!({"version":1,"sessions":["s1"]})).unwrap();
        assert!(Handled::load(&file).unwrap().closed("s1"));
        state::save(&file, &json!({"version":2,"sessions":[]})).unwrap();
        assert!(Handled::load(&file).is_err());
    }

    #[test]
    fn a_cause_is_short_and_holds_no_secret_or_state() {
        let reply = |error: &str| json!({"ok":false,"error":error}).to_string();
        let real = "terminal closure not confirmed; exists: workspace /w/demo, state.json; retry: slop launch demo";
        assert_eq!(
            cause(reply(real).as_bytes(), b""),
            "terminal closure not confirmed"
        );
        assert_eq!(
            cause(b"", b"noise\nlaunch busy or unsafe\n\n"),
            "launch busy or unsafe"
        );
        assert_eq!(cause(b"not json", b""), "the launcher gave no reason");
        let lines = cause(b"", b"token: \"\"\"first\nhunter2x\"\"\"");
        assert!(!lines.contains("hunter2x"), "{lines}");
        let secret = cause(
            reply("bad reply password=hunter2x\u{1b}[2J").as_bytes(),
            b"",
        );
        assert!(
            !secret.contains("hunter2x") && !secret.contains('\u{1b}'),
            "{secret}"
        );
        assert_eq!(
            cause(reply(&"ü ".repeat(400)).as_bytes(), b"")
                .chars()
                .count(),
            200
        );
    }
}
