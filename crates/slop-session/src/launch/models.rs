use super::Options;
use slop_core::api::paths::Paths;
use slop_spine::profile::{Model, Resolved};
use std::path::Path;
use time::OffsetDateTime;
use toml::value::{Datetime, Offset};

const TERMS: [&str; 3] = ["default", "advanced", "light"];

fn instant(until: Datetime) -> Option<OffsetDateTime> {
    let (d, t) = (until.date?, until.time?);
    let minutes = match until.offset? {
        Offset::Z => 0,
        Offset::Custom { minutes } => minutes,
    };
    let date =
        time::Date::from_calendar_date(d.year.into(), d.month.try_into().ok()?, d.day).ok()?;
    let offset = time::UtcOffset::from_whole_seconds(i32::from(minutes) * 60).ok()?;
    Some(
        date.with_hms_micro(t.hour, t.minute, t.second, t.nanosecond / 1000)
            .ok()?
            .assume_offset(offset),
    )
}

pub(super) fn printable(s: &str) -> bool {
    static NONPRINT: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[\p{C}\p{Z}&&[^ ]]").unwrap());
    !s.trim().is_empty() && !NONPRINT.is_match(s)
}

#[derive(Default)]
pub(super) struct Overrides(Vec<(String, String, Model)>);

pub(super) fn load(home: &Path, tool: &str) -> Result<Overrides, String> {
    if tool == "opencode" {
        return Ok(Overrides::default());
    }
    let paths = Paths::new(home).map_err(|e| e.to_string())?;
    for (dir, shown) in [
        (paths.config(), paths.config_shown()),
        (
            home.join(".config/slopmeister"),
            "~/.config/slopmeister".into(),
        ),
    ] {
        let (path, file) = (dir.join("models.toml"), format!("{shown}/models.toml"));
        if matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            continue;
        }
        let path = path
            .canonicalize()
            .map_err(|_| format!("cannot resolve {file}"))?;
        let bytes = crate::workspace::read(&path).map_err(|_| format!("cannot read {file}"))?;
        let text = std::str::from_utf8(&bytes).map_err(|_| format!("invalid UTF-8 in {file}"))?;
        return parse(text, tool, OffsetDateTime::now_utc())
            .map_err(|e| format!("{e}, see {file}"));
    }
    Ok(Overrides::default())
}

pub(super) fn parse(text: &str, tool: &str, now: OffsetDateTime) -> Result<Overrides, String> {
    let table = text.parse::<toml::Table>().map_err(|_| "invalid TOML")?;
    let mut active = Vec::new();
    let mut pause = None;
    for (group, tools) in table {
        for (name, entry) in tools.as_table().ok_or("expected tool table")? {
            let at = format!("[{group}.{name}]").escape_debug().to_string();
            if !matches!(name.as_str(), "codex" | "claude" | "agy")
                || (group != "pause" && !TERMS.contains(&group.as_str()))
                || (group == "light" && name == "agy")
            {
                return Err(format!("{at} is unknown"));
            }
            let values = entry
                .as_table()
                .ok_or_else(|| format!("{at} needs a table"))?;
            let field = |key: &str| {
                values
                    .get(key)
                    .and_then(|v| v.as_str())
                    .filter(|s| printable(s))
                    .ok_or_else(|| format!("{at} {key} must be one printable line"))
            };
            let (until, end) = values
                .get("until")
                .and_then(|v| v.as_datetime())
                .copied()
                .and_then(|d| Some((d, instant(d)?)))
                .ok_or_else(|| format!("{at} until needs a time with an offset"))?;
            match (group.as_str(), values.len()) {
                ("pause", 2) => {
                    let reason = field("reason")?;
                    if name == tool && end > now {
                        let end = until.to_string().replace('Z', "+00:00");
                        pause = Some(format!(
                            "{tool} is paused until {end}, reason {}",
                            serde_json::json!(reason)
                        ));
                    }
                }
                (_, 3) if group != "pause" => {
                    let model = Model {
                        model: field("model")?.into(),
                        effort: field("effort")?.into(),
                    };
                    if end > now {
                        active.push((group.clone(), name.clone(), model));
                    }
                }
                _ => return Err(format!("{at} invalid keys")),
            }
        }
    }
    if let Some(reason) = pause {
        return Err(reason);
    }
    Ok(Overrides(active))
}

fn foreign(settings: &Resolved, tool: &str, model: &str) -> bool {
    let mut known = false;
    for (owner, name) in settings
        .tier
        .values()
        .flat_map(|t| t.iter().map(|(k, m)| (k, &m.model)))
        .chain(&settings.cheapest)
    {
        if name == model {
            if owner == tool {
                return false;
            }
            known = true;
        }
    }
    known
}

impl Overrides {
    // A named model wins unless it belongs to another client or has been taken out of service.
    pub(super) fn select(
        &self,
        o: &Options,
        settings: &mut Resolved,
        pinned: bool,
    ) -> Result<bool, String> {
        let tool = o.tool();
        for (term, owner, pair) in &self.0 {
            if foreign(settings, owner, &pair.model) {
                return Err(format!(
                    "models.toml [{term}.{owner}] model does not fit {owner}"
                ));
            }
        }
        let worker = &settings.roles["worker"];
        let preserve = o.has("redispatch") && !o.has("repin");
        let requested = o.has("tier") || o.has("kind");
        let named =
            !requested && (o.has("model") || preserve || settings.profile.worker.model.is_some());
        let wanted = &worker.model;
        let base = |term: &str| settings.tier.get(term)?.get(tool);
        let replacement = |term: &str| {
            self.0
                .iter()
                .find(|(t, k, _)| t == term && k == tool)
                .map(|(_, _, m)| m)
        };
        let mut term = worker.tier.as_str();
        if o.has("tier") && preserve {
            term = "default";
        } else if named && !pinned {
            term = self
                .0
                .iter()
                .find(|(_, _, m)| &m.model == wanted)
                .map(|(t, _, _)| t.as_str())
                .or_else(|| {
                    TERMS
                        .into_iter()
                        .find(|t| settings.tier[*t].values().any(|m| &m.model == wanted))
                })
                .filter(|t| base(t).is_some())
                .unwrap_or("default");
        }
        let mapped = TERMS
            .iter()
            .any(|t| base(t).is_some_and(|m| &m.model == wanted));
        let usable = TERMS.iter().any(|t| {
            replacement(t)
                .or_else(|| base(t))
                .is_some_and(|m| &m.model == wanted)
        });
        let fit = !foreign(settings, tool, wanted) && (!mapped || usable);
        let override_pair = replacement(term);
        // The profile already resolved new workers, including operator model and effort settings.
        if !preserve && !o.has("model") && override_pair.is_none() && fit {
            return Ok(requested);
        }
        let pair = override_pair
            .or_else(|| base(term))
            .ok_or("unknown worker tier")?;
        let mut selected = worker.clone();
        if !named || !fit {
            selected.model.clone_from(&pair.model);
            selected.effort.clone_from(&pair.effort);
        } else if o.has("model") && !pinned && settings.profile.worker.effort.is_none() {
            selected.effort.clone_from(&pair.effort);
        }
        selected.tier = term.into();
        let changed = &selected.model != wanted;
        let overridden = override_pair.is_some() && (!named || changed);
        settings.roles.insert("worker".into(), selected);
        Ok(requested || overridden || (pinned && changed))
    }
}
