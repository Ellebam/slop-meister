use crate::{Result, lock::Session};
use serde::{Deserialize, Serialize};
#[derive(Default, Serialize, Deserialize)]
pub struct Stage {
    pub name: String,
    pub round: u32,
    pub waiting_on: String,
    pub last_transition_at: i64,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u64>,
    /// The words of the operator that allowed one more review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_by: Option<String>,
    /// The Git trees a review saw, primary workspace first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trees: Vec<String>,
    /// A review that could not use the product does not count.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_verdict: bool,
}
pub fn mark(s: &Session, name: &str, round: u32, waiting: &str) -> Result<()> {
    let stage = Stage {
        name: name.into(),
        round,
        waiting_on: waiting.into(),
        ..Stage::default()
    };
    add(s, stage)
}
pub fn all(s: &Session) -> Result<Vec<Stage>> {
    if s.dir.join("stages.json").exists() {
        s.load("stages.json")
    } else {
        Ok(vec![])
    }
}
pub fn add(s: &Session, stage: Stage) -> Result<()> {
    let mut stages = all(s)?;
    stages.push(Stage {
        last_transition_at: crate::now(),
        source: "command".into(),
        ..stage
    });
    s.save("stages.json", &stages)
}
