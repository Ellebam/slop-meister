//! What the restart job remembers between two runs.
use serde::{Deserialize, Serialize};
use slop_core::api::state;
use std::{io, path::Path};

const KEPT: usize = 500;
const PATIENCE_MS: u64 = 30 * 60 * 1000;

#[derive(Serialize, Deserialize)]
struct Wait {
    session: String,
    since: u64,
    mailed: bool,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Handled {
    version: u8,
    sessions: Vec<String>,
    #[serde(default)]
    waits: Vec<Wait>,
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
            }),
            _ => Err("unsafe handled state".into()),
        }
    }

    pub fn save(&mut self, file: &Path) -> Result<(), String> {
        cut(&mut self.sessions);
        cut(&mut self.waits);
        state::save(file, self).map_err(|_| "cannot reserve redispatch".into())
    }

    pub fn closed(&self, session: &str) -> bool {
        self.sessions.iter().any(|s| s == session)
    }

    pub fn reserve(&mut self, session: &str) {
        self.sessions.push(session.into());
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
    fn state_of_an_older_release_stays_valid() {
        let (_dir, file, _) = empty();
        state::save(&file, &json!({"version":1,"sessions":["s1"]})).unwrap();
        assert!(Handled::load(&file).unwrap().closed("s1"));
        state::save(&file, &json!({"version":2,"sessions":[]})).unwrap();
        assert!(Handled::load(&file).is_err());
    }
}
