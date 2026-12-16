use crate::paths;
use serde_json::{Map, Value};
use std::io::{self, ErrorKind};
use std::path::Path;

const MAX_BYTES: u64 = 65536;
const MAX_ALIAS: usize = 32;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Bots,
    Board,
    Ikarus,
    Grove,
    AgentHosts,
}

impl Part {
    fn key(self) -> &'static str {
        match self {
            Self::Bots => "bots",
            Self::Board => "board",
            Self::Ikarus => "ikarus",
            Self::Grove => "grove",
            Self::AgentHosts => "agent_hosts",
        }
    }
}

fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "invalid hosts file or alias")
}

fn alias(name: &str) -> io::Result<String> {
    if name.is_empty()
        || name.len() > MAX_ALIAS
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(invalid());
    }
    Ok(name.into())
}
pub fn own(path: &Path) -> io::Result<String> {
    let bytes = paths::read(path, MAX_ALIAS as u64 + 1, false)?;
    let name = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
    alias(name.strip_suffix('\n').unwrap_or(name))
}

fn mapping(value: &Value) -> io::Result<Option<&Map<String, Value>>> {
    if value.is_null() {
        Ok(None)
    } else {
        value.as_object().map(Some).ok_or_else(invalid)
    }
}

pub fn read(path: &Path, part: Part) -> io::Result<Vec<String>> {
    let Some(bytes) = paths::optional(path, MAX_BYTES)? else {
        return Ok(vec![]);
    };
    let inventory: Map<String, Value> = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let top = inventory.get("all").unwrap_or(&Value::Null);
    mapping(top)?;
    mapping(&top["hosts"])?;
    let nested = mapping(&top["children"])?.and_then(|v| v.get(part.key()));
    let group = match (nested, inventory.get(part.key())) {
        (Some(_), Some(_)) => return Err(invalid()),
        (Some(value), None) | (None, Some(value)) => value,
        (None, None) => return Ok(vec![]),
    };
    mapping(group)?;
    if mapping(&group["children"])?.is_some_and(|v| !v.is_empty()) {
        return Err(invalid());
    }
    let Some(hosts) = mapping(&group["hosts"])? else {
        return Ok(vec![]);
    };
    if part != Part::AgentHosts && hosts.len() > 1 {
        return Err(invalid());
    }
    hosts
        .iter()
        .map(|(name, vars)| {
            mapping(vars)?;
            alias(name)
        })
        .collect()
}
