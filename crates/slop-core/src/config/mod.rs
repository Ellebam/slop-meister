use crate::paths::{self, Paths};
use std::collections::BTreeMap;
use std::io::{self, ErrorKind};
use std::path::Path;
use toml::{Table, Value};

const MAX_CONFIG: u64 = 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Default,
    Overlay,
    Host,
    Environment,
}

pub struct Config {
    values: Table,
    sources: BTreeMap<Vec<String>, Source>,
}

fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "invalid ikarus configuration")
}

fn merge(
    into: &mut Table,
    from: Table,
    source: Source,
    keys: &mut Vec<String>,
    sources: &mut BTreeMap<Vec<String>, Source>,
) -> io::Result<()> {
    for (key, value) in from {
        keys.push(key.clone());
        if let Value::Table(table) = value {
            let next = into
                .entry(key)
                .or_insert_with(|| Value::Table(Table::new()));
            merge(
                next.as_table_mut().ok_or_else(invalid)?,
                table,
                source,
                keys,
                sources,
            )?;
        } else {
            if let Some(old) = into.get(&key)
                && old.type_str() != value.type_str()
            {
                return Err(invalid());
            }
            into.insert(key, value);
            sources.insert(keys.clone(), source);
        }
        keys.pop();
    }
    Ok(())
}

impl Config {
    pub fn load<'a>(
        paths: &Paths,
        env: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> io::Result<Self> {
        let mut config = Self {
            values: Table::new(),
            sources: BTreeMap::new(),
        };
        let defaults = toml::toml! {
            [features]
            core=true
            [paths]
            cellar="~/.slop/cellar"
            sessions="~/.slop/sessions"
        };
        config.add(defaults, Source::Default)?;
        config.file(&paths.overlay_root()?.join("config.toml"), Source::Overlay)?;
        config.file(&paths.config().join("config.toml"), Source::Host)?;
        for (key, value) in env {
            let key = match key {
                "SLOP_CELLAR" => "cellar",
                "SLOP_SESSION_ROOT" => "sessions",
                _ => continue,
            };
            config.values["paths"][key] = Value::String(value.to_owned());
            config
                .sources
                .insert(vec!["paths".into(), key.into()], Source::Environment);
        }
        for (_, v) in config.values["paths"].as_table_mut().ok_or_else(invalid)? {
            let expanded = paths.expand(v.as_str().ok_or_else(invalid)?)?;
            *v = Value::String(
                expanded
                    .into_os_string()
                    .into_string()
                    .map_err(|_| invalid())?,
            );
        }
        if !config.values["features"]
            .as_table()
            .ok_or_else(invalid)?
            .values()
            .all(Value::is_bool)
        {
            return Err(invalid());
        }
        Ok(config)
    }
    fn add(&mut self, values: Table, source: Source) -> io::Result<()> {
        merge(
            &mut self.values,
            values,
            source,
            &mut Vec::new(),
            &mut self.sources,
        )
    }
    fn file(&mut self, path: &Path, source: Source) -> io::Result<()> {
        let Some(bytes) = paths::optional(path, MAX_CONFIG)? else {
            return Ok(());
        };
        let values: Table = std::str::from_utf8(&bytes)
            .map_err(|_| invalid())?
            .parse()
            .map_err(|_| invalid())?;
        if source == Source::Overlay
            && ["secrets", "home_assistant", "authenticator", "board"]
                .iter()
                .any(|key| values.contains_key(*key))
        {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "host-local section in overlay",
            ));
        }
        self.add(values, source)
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        let mut parts = key.split('.');
        let mut value = self.values.get(parts.next()?)?;
        for part in parts {
            value = value.as_table()?.get(part)?;
        }
        Some(value)
    }
    pub fn source(&self, key: &str) -> Option<Source> {
        self.sources
            .get(&key.split('.').map(str::to_owned).collect::<Vec<_>>())
            .copied()
    }
    pub fn show(&self, key: &str) -> String {
        let Some(value) = self.get(key) else {
            return "unset".into();
        };
        if let Some(source) = self.source(key)
            && (key.starts_with("features.") || matches!(key, "paths.cellar" | "paths.sessions"))
        {
            return format!("{value} ({source:?})");
        }
        "set".into()
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    mode: Option<String>,
    port: Option<u16>,
    actions: Option<bool>,
    ikarus_origins: Option<String>,
}

pub fn board_mode(bytes: &[u8]) -> io::Result<Option<String>> {
    let data: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if !data
        .as_object()
        .is_some_and(|o| o.values().all(|v| !v.is_null()))
    {
        return Err(invalid());
    }
    let settings: Settings = serde_json::from_value(data).map_err(|_| invalid())?;
    let _ = (settings.actions, settings.ikarus_origins);
    if settings.port.is_some_and(|p| p < 1024)
        || !matches!(settings.mode.as_deref(), None | Some("local" | "remote"))
    {
        return Err(invalid());
    }
    Ok(settings.mode)
}
