use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::num::NonZeroU64;

#[derive(Serialize, Deserialize)]
pub struct AgentRequest {
    pub run: String,
    #[serde(default)]
    pub environment: String,
    #[serde(flatten)]
    pub operation: Operation,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Post {
        question: Box<Question>,
        #[serde(default)]
        plot: String,
    },
    Read {
        number: NonZeroU64,
    },
    Take {
        number: NonZeroU64,
        #[serde(skip_serializing_if = "Option::is_none")]
        expect: Option<Value>,
    },
    Remove {
        number: NonZeroU64,
    },
    Withdraw {
        number: NonZeroU64,
    },
    List,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum AgentReply {
    Posted { number: NonZeroU64, url: String },
    Removed { removed: NonZeroU64 },
    Listing { questions: Vec<PublicQuestion> },
    Question(Box<ReadQuestion>),
    Refused { error: String },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Open,
    Answered,
    Removed,
}

#[derive(Serialize, Deserialize)]
pub struct ReadQuestion {
    pub answer: Value,
    #[serde(flatten)]
    pub question: PublicQuestion,
}

#[derive(Serialize, Deserialize)]
pub struct PublicQuestion {
    pub number: NonZeroU64,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plot: Option<String>,
    #[serde(flatten)]
    pub details: Question,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub title: String,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub recommendation: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<Map<String, Value>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approve_all: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
}
