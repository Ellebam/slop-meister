pub const BUILTIN: &str = include_str!("../../../../assets/spine.toml");
#[cfg(test)]
mod tests;
use crate::{Result, optional};
use serde::Deserialize;
use std::collections::BTreeMap as Map;
use toml::{Table, Value};

mod schema;
pub use schema::*;
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Limits {
    proposals: bool,
    min_security: Option<String>,
    min_stability: Option<String>,
    max_tier: Option<String>,
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Plot {
    profile: Option<String>,
    limits: Limits,
    benchmark: Option<Hook>,
    gate: Option<Hook>,
    mutation: Option<Hook>,
    #[serde(rename = "plan_required")]
    _legacy_plan: bool,
    parallel: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    schema: u8,
    tier: Catalogue,
    kinds: Map<String, String>,
    cheapest: Map<String, String>,
    profile: Map<String, Table>,
    levers: Map<String, Map<String, Vec<String>>>,
    #[serde(rename = "orders")]
    _orders: Map<String, String>,
    #[serde(default)]
    plot: Map<String, Plot>,
}

pub fn installed(tool: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let local = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/bin"));
    local
        .into_iter()
        .chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ))
        .filter(|dir| dir.is_absolute())
        .any(|dir| {
            dir.join(tool)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}
fn merge(to: &mut Table, from: Table) {
    for (key, value) in from {
        if let Value::Table(t) = value {
            if let Some(Value::Table(sub)) = to.get_mut(&key) {
                merge(sub, t)
            } else {
                to.insert(key, Value::Table(t));
            }
        } else {
            to.insert(key, value);
        }
    }
}
fn level(l: &str) -> Result<u8> {
    match l {
        "low" => Ok(0),
        "normal" => Ok(1),
        "high" => Ok(2),
        _ => Err("invalid axis level".into()),
    }
}
const AXES: [&str; 4] = ["security", "stability", "performance", "speed"];
pub struct Request<'a> {
    pub plot: &'a str,
    pub worker: &'a str,
    pub kind: &'a str,
    pub profile: Option<&'a str>,
    pub proposal: Table,
    pub order: Table,
}
impl<'a> Request<'a> {
    pub fn new(plot: &'a str) -> Self {
        Self {
            plot,
            worker: "codex",
            kind: "planning",
            profile: None,
            proposal: Table::new(),
            order: Table::new(),
        }
    }
}
fn files() -> Result<[Option<String>; 2]> {
    let paths = crate::home()?;
    Ok([
        optional(&paths.overlay().join("spine.toml"))?,
        optional(&paths.config().join("spine.toml"))?,
    ])
}
pub fn load(request: Request) -> Result<Resolved> {
    let files = files()?;
    resolve(request, files.each_ref().map(Option::as_deref), installed)
}
/// Reads no other table, so a pinned worker restarts beside tables of a later release.
pub fn order(model: &str) -> Result<Option<String>> {
    let mut all: Table = toml::from_str(BUILTIN).map_err(|_| "invalid built-in profile")?;
    for text in files()?.iter().flatten() {
        let table = toml::from_str(text).map_err(|_| "invalid spine.toml")?;
        merge(&mut all, table);
    }
    let order = all["orders"].get(model).map_or(Some(""), Value::as_str);
    match order.map(str::trim) {
        Some(o) if !o.contains(char::is_control) => Ok((!o.is_empty()).then(|| o.into())),
        _ => Err(format!("[orders] {model} in spine.toml must be one line")),
    }
}

fn allowed(proposal: &Table, limits: &Limits, base: &Table) -> bool {
    !proposal.is_empty()
        && limits.proposals
        && proposal.iter().all(|(k, v)| {
            let Some(value) = v.as_str() else {
                return false;
            };
            if k == "tier" {
                return value == "light"
                    && matches!(
                        limits.max_tier.as_deref(),
                        None | Some("light" | "default" | "advanced")
                    );
            }
            let minimum = match k.as_str() {
                "security" => limits.min_security.as_deref(),
                "stability" => limits.min_stability.as_deref(),
                "performance" | "speed" => None,
                _ => return false,
            };
            let Ok(value) = level(value) else {
                return false;
            };
            value >= level(minimum.unwrap_or("low")).unwrap_or(3)
                && value
                    >= base
                        .get(k)
                        .and_then(Value::as_str)
                        .and_then(|v| level(v).ok())
                        .unwrap_or(3)
        })
}
fn resolve(req: Request, files: [Option<&str>; 2], has: impl Fn(&str) -> bool) -> Result<Resolved> {
    if !crate::valid_id(req.plot) {
        return Err("invalid planet".into());
    }
    let mut built: Table = toml::from_str(BUILTIN).map_err(|_| "invalid built-in profile")?;
    let mut origins = Vec::new();
    for (label, file) in ["overlay", "host"].into_iter().zip(files) {
        if let Some(text) = file {
            let t: Table = toml::from_str(text).map_err(|_| "invalid spine.toml")?;
            if t.contains_key("levers") {
                return Err("lever table is fixed".into());
            }
            origins.push((label, t.clone()));
            merge(&mut built, t);
        }
    }
    let mut config: Config = built.try_into().map_err(|_| "invalid spine.toml schema")?;
    if config.schema != 1 {
        return Err("unsupported spine schema".into());
    }
    let plot = config.plot.remove(req.plot).unwrap_or_default();
    let name = req.profile.or(plot.profile.as_deref()).unwrap_or("default");
    let mut row = config.profile["default"].clone();
    merge(
        &mut row,
        config.profile.get(name).ok_or("unknown profile")?.clone(),
    );
    let mut sources = Map::new();
    for axis in AXES {
        let source = origins
            .iter()
            .rev()
            .find(|(_, t)| {
                t.get("profile").is_some_and(|p| {
                    [name, "default"]
                        .iter()
                        .any(|key| p.get(*key).is_some_and(|r| r.get(axis).is_some()))
                })
            })
            .map_or("built-in", |(s, _)| *s);
        sources.insert(axis.to_string(), source.to_string());
    }
    let accepted = allowed(&req.proposal, &plot.limits, &row);
    let dropped = !req.proposal.is_empty() && !accepted;
    if accepted {
        for (k, v) in req.proposal {
            if k == "tier" {
                row["worker"]["tier"] = v;
            } else {
                sources.insert(k.clone(), "proposal".into());
                row.insert(k, v);
            }
        }
    }
    for k in req.order.keys() {
        sources.insert(k.clone(), "order".into());
    }
    merge(&mut row, req.order);
    let mut levers = Map::new();
    for axis in AXES {
        let l = row
            .get(axis)
            .and_then(Value::as_str)
            .ok_or("invalid axis")?;
        let mut selected = config.levers[axis]
            .get(l)
            .ok_or_else(|| format!("invalid {axis} level"))?
            .clone();
        if !plot.parallel {
            selected.retain(|v| v != "allowed_pairs");
        }
        levers.insert(axis.to_string(), selected);
    }
    let profile: Profile = row.try_into().map_err(|_| "invalid profile settings")?;
    if profile.handoff != "none" {
        return Err("handoff must be none for a single worker".into());
    }
    let disabled = profile.end_reviewer.enabled == Some(false);
    if profile.performance == "high" && plot.benchmark.is_none() {
        return Err("high performance needs benchmark".into());
    }
    if plot.benchmark.as_ref().is_some_and(|h| h.setup.is_some()) {
        return Err("benchmark does not support gate setup".into());
    }
    let invalid = |argv: &Vec<String>| {
        argv.first().is_none_or(|s| s.trim().is_empty()) || argv.iter().any(|s| s.contains('\0'))
    };
    for hook in [&plot.benchmark, &plot.gate, &plot.mutation]
        .into_iter()
        .flatten()
    {
        if invalid(&hook.command) || hook.setup.as_ref().is_some_and(invalid) || hook.timeout_s == 0
        {
            return Err("invalid hook command or timeout".into());
        }
    }
    let kind = config.kinds.get(req.kind).ok_or("unknown task kind")?;
    let mut roles = Map::new();
    for (key, role) in [
        ("worker", &profile.worker),
        ("support", &profile.support),
        ("end_reviewer", &profile.end_reviewer),
    ] {
        if key == "end_reviewer" && disabled {
            continue;
        }
        if key != "end_reviewer" && role.enabled == Some(false) {
            return Err(format!("cannot disable {key}"));
        }
        let fallback = if key == "support" && req.worker == "opencode" {
            "other"
        } else {
            "same"
        };
        let tool = match role.tool.as_deref().unwrap_or(fallback) {
            "same" => req.worker,
            "other" if req.worker == "claude" => "codex",
            "other" => "claude",
            tool => tool,
        };
        if key == "worker" && tool == "opencode" && req.worker == tool && has(tool) {
            if role.tier.as_deref() != Some("kind") || role.effort.is_some() {
                return Err("OpenCode worker does not support tiers or effort".into());
            }
            if let Some(model) = &role.model
                && (model.starts_with('-')
                    || model.chars().any(|c| c.is_control() || c.is_whitespace())
                    || !model
                        .split_once('/')
                        .is_some_and(|(provider, name)| !provider.is_empty() && !name.is_empty()))
            {
                return Err("OpenCode needs provider/model".into());
            }
            // Omit --model to keep OpenCode's own configured default.
            roles.insert(
                key.into(),
                Choice {
                    tool: tool.into(),
                    tier: String::new(),
                    effort: String::new(),
                    model: role.model.clone().unwrap_or_default(),
                },
            );
            continue;
        }
        if !matches!(tool, "claude" | "codex" | "agy") || (key != "end_reviewer" && !has(tool)) {
            return Err(format!("{key} tool {tool} unavailable"));
        }
        let tier = match role.tier.as_deref().unwrap_or("default") {
            "kind" if key == "worker" => kind.as_str(),
            "reviewer" if !config.tier["reviewer"].contains_key(tool) => "default",
            other => other,
        };
        let entry = config
            .tier
            .get(tier)
            .and_then(|t| t.get(tool))
            .ok_or_else(|| format!("unknown {tool} tier {tier}"))?;
        let model = role.model.as_ref().unwrap_or(&entry.model);
        let effort = role.effort.as_ref().unwrap_or(&entry.effort);
        if role.effort.is_some()
            && !matches!(&**effort, "low" | "medium" | "high" | "xhigh" | "max")
        {
            return Err(format!(
                "{key} effort must be low, medium, high, xhigh or max"
            ));
        }
        if role.model.is_some() && (role.tool.is_none() || role.effort.is_none()) {
            return Err("explicit model needs tool and effort".into());
        }
        if model.is_empty() || effort.is_empty() {
            return Err("missing model or effort".into());
        }
        if key != "worker" {
            strong(
                &config.tier,
                &config.cheapest,
                tool,
                model,
                effort,
                role.model.is_some(),
            )?;
        }
        roles.insert(
            key.into(),
            Choice {
                tool: tool.into(),
                tier: tier.into(),
                model: model.clone(),
                effort: effort.clone(),
            },
        );
    }
    let end_review = if disabled {
        "disabled"
    } else if roles["end_reviewer"].tool == req.worker {
        "same_tool"
    } else {
        "independent"
    }
    .into();
    Ok(Resolved {
        plot: req.plot.into(),
        profile,
        roles,
        end_review,
        levers,
        sources,
        tier: config.tier,
        cheapest: config.cheapest,
        gate: plot.gate,
        mutation: plot.mutation,
        benchmark: plot.benchmark,
        proposal_dropped: dropped,
    })
}
pub fn strong(
    tiers: &Catalogue,
    cheapest: &Map<String, String>,
    tool: &str,
    model: &str,
    effort: &str,
    explicit: bool,
) -> Result<()> {
    let known = tiers.iter().any(|(k, t)| {
        matches!(k.as_str(), "default" | "advanced" | "reviewer")
            && t.get(tool).is_some_and(|m| m.model == model)
    });
    if !matches!(effort, "high" | "xhigh" | "max")
        || (!known && !explicit)
        || model.is_empty()
        || cheapest.values().any(|m| m == model)
        || tiers.iter().any(|(k, t)| {
            t.iter()
                .any(|(name, m)| (k == "light" || name != tool) && m.model == model)
        })
    {
        return Err("review requires a strong model for this tool and high effort or above".into());
    }
    Ok(())
}
