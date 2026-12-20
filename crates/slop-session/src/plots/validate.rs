use std::collections::{BTreeMap, HashSet};
use toml::{Table, Value};

pub(crate) fn name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn clean(s: &str) -> bool {
    !s.chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

fn keys(t: &Table, prefix: &str, allowed: &[&str]) -> Result<(), String> {
    if let Some(key) = t.keys().filter(|k| !allowed.contains(&k.as_str())).min() {
        return Err(format!("{prefix}{key}: unknown key"));
    }
    Ok(())
}

fn table<'a>(parent: &'a Table, key: &str, path: &str) -> Result<&'a Table, String> {
    parent
        .get(key)
        .and_then(Value::as_table)
        .ok_or_else(|| format!("{path}: expected a table"))
}

fn choice(t: &Table, key: &str, path: &str, values: &[&str]) -> Result<(), String> {
    if t.get(key)
        .and_then(Value::as_str)
        .is_some_and(|s| values.contains(&s))
    {
        Ok(())
    } else {
        Err(format!(
            "{path}: required string, expected {}",
            values.join(", ")
        ))
    }
}

fn unique(value: &Value, valid: impl Fn(&str) -> bool) -> bool {
    let mut seen = HashSet::new();
    value.as_array().is_some_and(|a| {
        a.iter()
            .all(|s| s.as_str().is_some_and(|v| valid(v) && seen.insert(v)))
    })
}

fn tools(target: &Table) -> Result<(), String> {
    let actions = target.get("service_actions");
    if actions.is_some_and(|v| !unique(v, name)) {
        return Err("target.service_actions: expected an array of unique action names".into());
    }
    if let Some(entry) = target.get("mcp_servers") {
        let servers = entry
            .as_table()
            .ok_or("target.mcp_servers: expected a table of tool servers")?;
        for (key, value) in servers {
            let path = format!("target.mcp_servers.{key}");
            if !name(key) {
                return Err(format!("{path}: server name must match [a-z0-9][a-z0-9-]*"));
            }
            let server = value
                .as_table()
                .filter(|t| t.len() == 2 && t.contains_key("command") && t.contains_key("args"))
                .ok_or_else(|| format!("{path}: expected exactly command and args"))?;
            if !server["command"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && clean(s))
                || !server["args"]
                    .as_array()
                    .is_some_and(|a| a.iter().all(|s| s.as_str().is_some_and(clean)))
            {
                return Err(format!(
                    "{path}: expected a nonempty command and argument strings"
                ));
            }
        }
        if !servers.is_empty()
            && actions
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|s| s.as_str().unwrap().ends_with("-write")))
        {
            return Err("target.mcp_servers: cannot join a write action".into());
        }
    }
    Ok(())
}

fn slots(data: &Table) -> Result<(), String> {
    let t = table(data, "slots", "slots")?;
    keys(t, "slots.", &["none", "max", "compose", "ports", "setup"])?;
    if let Some(none) = t.get("none") {
        return if none.as_bool() == Some(true) && t.len() == 1 {
            Ok(())
        } else {
            Err("slots.none: must be boolean true and the only slots key".into())
        };
    }
    let max = t
        .get("max")
        .map_or(Some(6), Value::as_integer)
        .filter(|n| (1..=99).contains(n))
        .ok_or("slots.max: expected an integer in 1 to 99")?;
    if t.get("compose").is_some_and(|v| {
        !v.as_str().is_some_and(|s| {
            !s.is_empty() && !s.starts_with('/') && clean(s) && !s.split('/').any(|p| p == "..")
        })
    }) {
        return Err(
            "slots.compose: expected a nonempty relative path without .. or controls".into(),
        );
    }
    if t.get("setup").is_some_and(|v| {
        !v.as_array().is_some_and(|a| {
            !a.is_empty()
                && a.iter()
                    .all(|arg| arg.as_str().is_some_and(|s| !s.is_empty() && clean(s)))
        })
    }) {
        return Err(
            "slots.setup: expected a nonempty argument array without control characters".into(),
        );
    }
    let empty = Table::new();
    let ports = if t.contains_key("ports") {
        table(t, "ports", "slots.ports")?
    } else {
        &empty
    };
    if ports.is_empty() {
        return Err("slots: declare at least one port variable, or none = true alone".into());
    }
    let mut used = BTreeMap::new();
    for slot in 1..=max {
        for (key, base) in ports {
            let path = format!("slots.ports.{key}");
            if !key.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                || !key
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
            {
                return Err(format!("{path}: variable must match [A-Z][A-Z0-9_]*"));
            }
            if matches!(
                key.as_str(),
                "SLOT"
                    | "SLOT_TARGET"
                    | "SLOT_NAME"
                    | "SLOT_PROJECT"
                    | "SLOT_DATA"
                    | "SLOT_COMPOSE"
            ) {
                return Err(format!("{path}: variable is reserved for the allocation"));
            }
            let port = base
                .as_integer()
                .filter(|n| (1024..=65535).contains(n))
                .ok_or_else(|| format!("{path}: expected an integer in 1024 to 65535"))?
                + slot;
            if port > 65535 {
                return Err(format!(
                    "{path}: reaches {port} at slot {slot}, above 65535"
                ));
            }
            if let Some((other, n)) = used.insert(port, (key, slot)) {
                return Err(format!(
                    "{path}: {other} at slot {n} and {key} at slot {slot} collide on port {port}"
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn validate(data: &Table) -> Result<(), String> {
    keys(data, "", &["plot", "target", "slots", "hypergrowth"])?;
    let plot = table(data, "plot", "plot")?;
    keys(plot, "plot.", &["base", "open-points", "seed"])?;
    let base = plot
        .get("base")
        .and_then(Value::as_str)
        .filter(|s| name(s))
        .ok_or("plot.base: required name matching [a-z0-9][a-z0-9-]*")?;
    if plot.get("seed").is_some_and(|s| !s.is_bool()) {
        return Err("plot.seed: expected a boolean recording outside-source history".into());
    }
    if let Some(points) = plot.get("open-points")
        && (!unique(points, |s| {
            name(s.trim_start_matches('-')) || (!s.is_empty() && s.chars().all(|c| c == '-'))
        }) || points.as_array().is_none_or(Vec::is_empty))
    {
        return Err(
            "plot.open-points: expected a nonempty array of unique point names matching [a-z0-9-]+"
                .into(),
        );
    }
    if data.contains_key("hypergrowth") {
        let h = table(data, "hypergrowth", "hypergrowth")?;
        keys(h, "hypergrowth.", &["acceptance"])?;
        choice(
            h,
            "acceptance",
            "hypergrowth.acceptance",
            &["proof", "live", "by-risk", "operator"],
        )?;
    }
    let no_slots = || {
        if data.contains_key("slots") {
            Err("slots: requires target.repository".to_string())
        } else {
            Ok(())
        }
    };
    if !data.contains_key("target") {
        no_slots()?;
        if data.contains_key("hypergrowth") {
            return Err("hypergrowth: requires target".into());
        }
        return Ok(());
    }
    let t = table(data, "target", "target")?;
    keys(
        t,
        "target.",
        &[
            "tasks",
            "repository",
            "light_tier",
            "service_actions",
            "readiness",
            "mcp_servers",
            "cheap_tier",
            "night_mode",
            "unattended",
        ],
    )?;
    tools(t)?;
    if t.contains_key("readiness") {
        let list = table(t, "readiness", "target.readiness")?;
        keys(
            list,
            "target.readiness.",
            &["tools", "files", "logins", "listeners"],
        )?;
        let file = |s: &str| {
            s.split('/').all(|part| {
                !matches!(part, "" | "." | "..")
                    && part
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            })
        };
        for (key, items) in list {
            if !items.as_array().is_some_and(|v| v.len() <= 32)
                || !unique(items, |s| {
                    s.len() <= 160
                        && match key.as_str() {
                            "tools" => {
                                if let Some(path) = s.strip_prefix("./") {
                                    file(path)
                                } else if let Some((tool, version)) = s.split_once('@') {
                                    matches!(tool, "node" | "npm" | "python3" | "rustc" | "cargo")
                                        && version.split('.').count() <= 3
                                        && version.split('.').all(|v| {
                                            v.parse::<u16>().is_ok_and(|n| n.to_string() == v)
                                        })
                                } else {
                                    name(s)
                                        || (!s.contains('/')
                                            && file(s)
                                            && !s.starts_with(['-', '.']))
                                }
                            }
                            "files" => file(s),
                            "logins" => matches!(s, "gh" | "glab"),
                            "listeners" => data
                                .get("slots")
                                .and_then(|t| t.get("ports"))
                                .and_then(|ports| ports.get(s))
                                .is_some(),
                            _ => false,
                        }
                })
            {
                return Err(format!(
                    "target.readiness.{key}: expected up to 32 unique valid entries"
                ));
            }
        }
    }
    choice(t, "tasks", "target.tasks", &["github", "vault", "manual"])?;
    if t.contains_key("night_mode") {
        return Err(
            "target.night_mode: retired, Hypergrowth on a bot is the only unattended grant".into(),
        );
    }
    if t.contains_key("cheap_tier") {
        return Err("target.cheap_tier: renamed, use target.light_tier".into());
    }
    if t.contains_key("light_tier") {
        choice(t, "light_tier", "target.light_tier", &["on"])?;
    }
    if t.get("unattended")
        .is_some_and(|v| v.as_bool() != Some(true))
    {
        return Err("target.unattended: must be boolean true when set".into());
    }
    if plot.contains_key("open-points") {
        return Err("plot.open-points: a launchable plot must leave no points open".into());
    }
    if !t.contains_key("repository") {
        if base != "freeform" {
            return Err("plot.base: a plot without a repository requires freeform".into());
        }
        return no_slots();
    }
    let repo = table(t, "repository", "target.repository")?;
    keys(
        repo,
        "target.repository.",
        &["commit", "shipping", "default"],
    )?;
    choice(
        repo,
        "commit",
        "target.repository.commit",
        &["allow", "deny"],
    )?;
    if repo.contains_key("shipping") {
        choice(
            repo,
            "shipping",
            "target.repository.shipping",
            &["allow", "deny"],
        )?;
    }
    if repo.get("default").is_some_and(|v| {
        !v.as_str().is_some_and(|s| {
            (s.starts_with('/') || s.starts_with("~/"))
                && clean(s)
                && !s.split('/').any(|p| p == "..")
        })
    }) {
        return Err("target.repository.default: expected safe absolute or ~/ path".into());
    }
    slots(data)
}
