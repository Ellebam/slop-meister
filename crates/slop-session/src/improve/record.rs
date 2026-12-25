//! What a later session must know: the one open change, the used evidence and the past rounds.
use super::case::Case;
use crate::board::desk::Desk;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use slop_core::api::{lock::Lock, paths::Paths, state};
use std::{
    collections::BTreeSet,
    fs,
    io::ErrorKind,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

const PAST: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Stage {
    /// Waits for the answer to the proposal.
    Asked,
    /// Agreed. The next round compares again.
    Check,
    /// Waits for the answer to the proposal to take the change back.
    AskedBack,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Current {
    pub stage: Stage,
    pub case: Case,
    pub desk: Desk,
    pub question: Value,
    /// None until the board has confirmed the question.
    pub number: Option<u64>,
    pub url: Option<String>,
    /// The real file at the question and after a yes.
    pub before: String,
    pub after: String,
    pub round: Value,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Record {
    pub version: u32,
    pub seen: BTreeSet<String>,
    pub current: Option<Current>,
    pub past: Vec<Value>,
}

pub(super) struct Store {
    dir: PathBuf,
    _lock: Option<Lock>,
}

impl Store {
    pub fn new(home: &Path, change: bool) -> Result<Self, String> {
        let dir = Paths::new(home)
            .map_err(|e| e.to_string())?
            .state()
            .join("improve");
        let lock = if change {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            Some(
                Lock::acquire(&dir.join("lock")).map_err(|e| match e.kind() {
                    ErrorKind::WouldBlock => "another round is running".into(),
                    _ => format!("cannot lock {}: {e}", dir.display()),
                })?,
            )
        } else {
            None
        };
        Ok(Self { dir, _lock: lock })
    }

    fn file(&self) -> PathBuf {
        self.dir.join("record.json")
    }

    /// The made-up project of the agreed change, until its second comparison.
    pub fn case(&self) -> PathBuf {
        self.dir.join("case")
    }

    pub fn load(&self) -> Result<Record, String> {
        let bad = |e: &dyn std::fmt::Display| format!("{}: {e}", self.file().display());
        let record: Record = match state::load(&self.file()) {
            Err(e) if e.kind() == ErrorKind::NotFound => Record {
                version: 1,
                ..Record::default()
            },
            record => record.map_err(|e| bad(&e))?,
        };
        if record.version != 1 {
            return Err(bad(&"written by a newer version"));
        }
        Ok(record)
    }

    pub fn save(&self, record: &mut Record) -> Result<(), String> {
        let extra = record.past.len().saturating_sub(PAST);
        record.past.drain(..extra);
        state::save(&self.file(), record)
            .map_err(|e| format!("cannot save {}: {e}", self.file().display()))
    }

    /// Keeps the case and never its sources, which are texts of the user.
    pub fn keep(&self, case: &Case, from: &Path) -> Result<(), String> {
        self.forget()?;
        case.copy(from, &self.case().join("project"), false)
    }

    pub fn forget(&self) -> Result<(), String> {
        match fs::remove_dir_all(self.case()) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                Err(format!("cannot remove {}: {e}", self.case().display()))
            }
            _ => Ok(()),
        }
    }
}
