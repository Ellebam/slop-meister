use crate::{
    Result, home,
    lock::Session,
    now, optional,
    profile::{Choice, Resolved, strong},
    timestamp,
};
use serde::Deserialize;
use std::collections::BTreeMap;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    model: Option<String>,
    effort: Option<String>,
    reason: Option<String>,
    until: toml::value::Datetime,
}
pub fn select(
    s: &Session,
    choice: &Choice,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<Choice> {
    let config = home()?.config();
    let text = match optional(&config.join("models.toml"))? {
        Some(t) => t,
        None => {
            optional(&config.with_file_name("slopmeister").join("models.toml"))?.unwrap_or_default()
        }
    };
    apply(&s.settings, choice, model, effort, &text, now())
}
fn apply(
    settings: &Resolved,
    choice: &Choice,
    model: Option<&str>,
    effort: Option<&str>,
    text: &str,
    at: i64,
) -> Result<Choice> {
    let mut c = choice.clone();
    let records: BTreeMap<String, BTreeMap<String, Entry>> =
        toml::from_str(text).map_err(|_| "invalid models.toml")?;
    let tier = if c.tier == "reviewer" {
        "default"
    } else {
        &c.tier
    };
    for (group, entries) in records {
        for (tool, e) in entries {
            let until = timestamp(e.until)?;
            let active = tool == choice.tool && until > at;
            let good = |s: &String| !s.trim().is_empty() && !s.contains(char::is_control);
            if !settings.tier["default"].contains_key(&tool) {
                return Err("unknown tool in models.toml".into());
            }
            match (group.as_str(), e.model, e.effort, e.reason) {
                ("pause", None, None, Some(r)) if good(&r) => {
                    if active {
                        return Err(format!(
                            "{tool} paused until {}, wait or select an approved route",
                            e.until
                        ));
                    }
                }
                ("default" | "advanced" | "light", Some(m), Some(f), None)
                    if good(&m) && good(&f) && settings.tier[&group].contains_key(&tool) =>
                {
                    if active && group == tier {
                        c.model = m;
                        c.effort = f;
                    }
                }
                _ => return Err("invalid models.toml entry".into()),
            }
        }
    }
    let approved = model.is_none_or(|m| m == c.model);
    if let Some(m) = model {
        c.model = m.into();
    }
    if let Some(f) = effort {
        c.effort = f.into();
    }
    strong(
        &settings.tier,
        &settings.cheapest,
        &c.tool,
        &c.model,
        &c.effort,
        approved,
    )?;
    Ok(c)
}
