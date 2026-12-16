use crate::{Result, lock::Session};
use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
pub struct Stage {
    pub name: String,
    pub round: u32,
    pub waiting_on: String,
    pub last_transition_at: i64,
    pub source: String,
}
pub fn mark(s: &Session, name: &str, round: u32, waiting: &str) -> Result<()> {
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
    });
    s.save("stages.json", &stages)
}
