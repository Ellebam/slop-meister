use serde::{Deserialize, Serialize};
use std::collections::BTreeMap as Map;
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub model: String,
    pub effort: String,
}
pub type Catalogue = Map<String, Map<String, Model>>;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Role {
    pub tier: Option<String>,
    pub tool: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub enabled: Option<bool>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub security: String,
    pub stability: String,
    pub performance: String,
    pub speed: String,
    pub handoff: String,
    pub worker: Role,
    pub support: Role,
    pub end_reviewer: Role,
    // Already launched workspaces can still have this table in their pinned profile.
    #[serde(default, rename = "review", skip_serializing)]
    pub legacy_review: Option<serde::de::IgnoredAny>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    pub command: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<Vec<String>>,
    pub timeout_s: u64,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Resolved {
    pub plot: String,
    pub profile: Profile,
    pub end_review: String,
    pub levers: Map<String, Vec<String>>,
    pub sources: Map<String, String>,
    pub tier: Catalogue,
    pub cheapest: Map<String, String>,
    pub gate: Option<Hook>,
    pub mutation: Option<Hook>,
    pub benchmark: Option<Hook>,
    pub proposal_dropped: bool,
    pub roles: Map<String, Choice>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Choice {
    pub tool: String,
    pub model: String,
    pub effort: String,
    pub tier: String,
}
