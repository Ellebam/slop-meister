use crate::workspace;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

fn codex(source: &str, key: &str) -> Result<Option<String>, String> {
    let original = source
        .parse::<toml::Table>()
        .map_err(|_| "invalid Codex trust store")?;
    if let Some(entry) = original.get("projects").and_then(|v| v.get(key)) {
        return if entry.get("trust_level").and_then(|v| v.as_str()) == Some("trusted") {
            Ok(None)
        } else {
            Err("existing Codex project trust conflicts".into())
        };
    }
    let entry = format!("[projects.{}]\ntrust_level = \"trusted\"\n", json!(key));
    let addition = entry
        .parse::<toml::Table>()
        .map_err(|_| "invalid Codex trust path")?;
    let result = format!("{source}\n{entry}");
    let mut expected = original;
    expected
        .entry("projects")
        .or_insert_with(|| toml::Table::new().into())
        .as_table_mut()
        .ok_or("invalid Codex projects")?
        .insert(key.into(), addition["projects"][key].clone());
    if result.parse::<toml::Table>().ok() != Some(expected) {
        return Err("cannot preserve Codex settings".into());
    }
    Ok(Some(result))
}

fn claude(source: &str, key: &str) -> Result<Option<String>, String> {
    let mut data: Value = if source.is_empty() {
        json!({})
    } else {
        serde_json::from_str(source).map_err(|_| "invalid Claude trust store")?
    };
    let projects = data
        .as_object_mut()
        .ok_or("invalid Claude store")?
        .entry("projects")
        .or_insert(json!({}))
        .as_object_mut()
        .ok_or("invalid Claude projects")?;
    let entry = projects
        .entry(key)
        .or_insert(json!({}))
        .as_object_mut()
        .ok_or("invalid Claude project")?;
    if entry.get("hasTrustDialogAccepted") == Some(&Value::Bool(true)) {
        return Ok(None);
    }
    entry.insert("hasTrustDialogAccepted".into(), json!(true));
    Ok(Some(format!("{data:#}\n")))
}

pub(crate) fn apply(home: &Path, tool: &str, ws: &Path) -> Result<(), String> {
    let key = ws.to_str().ok_or("invalid trust path")?;
    let path = match tool {
        "claude" => std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.into())
            .join(".claude.json"),
        "codex" => std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"))
            .join("config.toml"),
        _ => return Ok(()),
    };
    let parent = path.parent().ok_or("missing trust directory")?;
    if !path.is_absolute() || parent.ancestors().any(Path::is_symlink) {
        return Err("unsafe native trust path".into());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .map_err(|_| "cannot create native trust directory")?;
    let read = || match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(m) if m.is_file() && m.nlink() == 1 && m.uid() == rustix::process::getuid().as_raw() => {
            String::from_utf8(workspace::read(&path)?)
                .map(|s| Some((s, m.mode() & 0o777)))
                .map_err(|_| String::from("invalid trust store"))
        }
        _ => Err("unsafe native trust store".into()),
    };
    let before = read()?;
    let (source, mode) = before
        .as_ref()
        .map_or(("", 0o600), |(s, m)| (s.as_str(), *m));
    let next = if tool == "codex" {
        codex(source, key)?
    } else {
        claude(source, key)?
    };
    if let Some(text) = next {
        if read()? != before {
            return Err("native trust store changed".into());
        }
        super::terminal::write(&path, &text, mode)?;
    }
    Ok(())
}
