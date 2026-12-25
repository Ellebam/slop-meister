//! One question of a command that comes back for the answer in a later session.
use super::{BAD, Client, Result, transport::Endpoint};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The board, the Run and the settings file that a question belongs to. Boards number apart.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Desk {
    pub run: String,
    pub board: Option<String>,
    pub config: Option<String>,
}

pub(crate) enum Answer {
    Open,
    /// The person removed the question, or the board no longer knows it.
    Gone,
    Given(Value),
}

impl Desk {
    fn client(&self) -> Result<Client<'_>> {
        Ok(Client {
            endpoint: Endpoint::resolve(self.board.as_deref(), self.config.as_deref())?,
            run: &self.run,
            environment: None,
        })
    }

    /// Fixes the board, also when the settings change before the answer.
    pub fn open(run: &str, config: Option<&str>) -> Result<Self> {
        let config = config
            .map(|c| std::path::absolute(c).map(|p| p.to_string_lossy().into_owned()))
            .transpose()
            .map_err(|_| "invalid --config")?;
        let mut desk = Self {
            run: run.into(),
            board: None,
            config,
        };
        let client = desk.client()?;
        // Proves the board and the Run before anything is spent.
        client.ask(json!({"op":"list"}))?;
        let name = client.endpoint.name();
        desk.board = Some(name.into());
        Ok(desk)
    }

    pub fn local(&self) -> bool {
        self.board.as_deref() == Some("local")
    }

    /// The same question gives the same number, so a broken round can post it again.
    pub fn post(&self, question: &Value) -> Result<Value> {
        self.client()?
            .post(json!({"op":"post","question":question}))
    }

    /// Only an answer to exactly this text counts, because another board can use the same number.
    pub fn answer(&self, number: u64, question: &Value) -> Result<Answer> {
        let client = self.client()?;
        let list = client.ask(json!({"op":"list"}))?;
        let row = list["questions"].as_array().ok_or(BAD)?.iter().find(|q| {
            q["number"] == number
                && ["title", "context"]
                    .iter()
                    .all(|key| q[key].as_str() == question[key].as_str().map(str::trim))
        });
        Ok(match row.map(|q| q["state"].as_str()) {
            None => Answer::Gone,
            // The board keeps a removed question until its session collects it.
            Some(Some("removed")) => {
                self.remove(number)?;
                Answer::Gone
            }
            Some(Some("answered")) => {
                let row = client.ask(json!({"op":"read","number":number}))?;
                Answer::Given(row["answer"].clone())
            }
            Some(Some("open")) => Answer::Open,
            _ => return Err(BAD),
        })
    }

    pub fn remove(&self, number: u64) -> Result<()> {
        self.client()?
            .ask(json!({"op":"remove","number":number}))
            .map(drop)
    }
}
