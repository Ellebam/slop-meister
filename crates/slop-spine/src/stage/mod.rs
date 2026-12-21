use crate::{Result, lock::Session};
use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
pub struct Stage {
    pub name: String,
    pub round: u32,
    pub waiting_on: String,
    pub last_transition_at: i64,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u64>,
}
pub fn mark(s: &Session, name: &str, round: u32, waiting: &str) -> Result<()> {
    mark_duration(s, name, round, waiting, None)
}
pub fn mark_duration(
    s: &Session,
    name: &str,
    round: u32,
    waiting: &str,
    duration_s: Option<u64>,
) -> Result<()> {
    let mut stages: Vec<Stage> = if s.dir.join("stages.json").exists() {
        s.load("stages.json")?
    } else {
        vec![]
    };
    stages.push(Stage {
        name: name.into(),
        round,
        waiting_on: waiting.into(),
        last_transition_at: crate::now(),
        source: "command".into(),
        duration_s,
    });
    s.save("stages.json", &stages)
}
