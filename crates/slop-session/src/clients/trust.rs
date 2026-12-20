use crate::workspace;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

fn codex(
    source: &str,
    key: &str,
    ws: &Path,
    binary: &Path,
    reuse: bool,
) -> Result<(Option<String>, Vec<String>), String> {
    let mut flags = Vec::new();
    let mut hashes = toml::Table::new();
    let mut expected = source
        .parse::<toml::Table>()
        .map_err(|_| "invalid Codex trust store")?;
    let mut result = source.to_owned();
    let projects = expected
        .entry("projects")
        .or_insert_with(|| toml::Table::new().into())
        .as_table_mut()
        .ok_or("invalid Codex projects")?;
    if let Some(entry) = projects.get(key) {
        if entry.get("trust_level").and_then(|v| v.as_str()) != Some("trusted") {
            return Err("existing Codex project trust conflicts".into());
        }
    } else {
        result.push_str(&format!(
            "\n[projects.{}]\ntrust_level = 'trusted'\n",
            json!(key)
        ));
        projects.insert(key.into(), toml::toml! { trust_level = "trusted" }.into());
    }
    let path = ws.join(".codex/hooks.json");
    // Legacy workspaces without local hooks have nothing to register.
    if !reuse
        || !path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        let hooks = workspace::payload::codex_hooks(&super::quote(
            binary.to_str().ok_or("invalid binary")?,
        ));
        if workspace::read(&path)? != format!("{hooks}\n").as_bytes() {
            return Err("unexpected Codex workspace hooks".into());
        }
        let mut state = &mut expected;
        for table in ["hooks", "state"] {
            state = state
                .entry(table)
                .or_insert_with(|| toml::Table::new().into())
                .as_table_mut()
                .ok_or("invalid Codex hook state")?;
        }
        for (event, native) in [
            ("PreToolUse", "pre_tool_use"),
            ("PermissionRequest", "permission_request"),
        ] {
            let id = format!("{}:{native}:0:0", path.display());
            let hash = slop_policy::hooks::codex_hash(hooks["hooks"][event][0].clone(), native);
            let approved = |id: &str| -> Result<bool, String> {
                let Some(entry) = state.get(id) else {
                    return Ok(false);
                };
                if entry
                    .get("enabled")
                    .is_some_and(|v| v.as_bool() != Some(true))
                    || entry.get("trusted_hash").and_then(|v| v.as_str()) != Some(&hash)
                {
                    return Err("conflicting Codex hook trust, review /hooks".into());
                }
                Ok(true)
            };
            let trust = toml::Table::from_iter([("trusted_hash".to_owned(), hash.clone().into())]);
            // In a linked worktree Codex searches the main checkout for hooks.
            // Supply pinned handlers and their trust only to this process.
            if Path::new(key) != ws {
                let session = format!("/<session-flags>/config.toml:{native}:0:0");
                approved(&session)?;
                let handlers = toml::Value::try_from(&hooks["hooks"][event])
                    .map_err(|_| "invalid Codex hook settings")?;
                flags.push(format!("hooks.{event}={handlers}"));
                hashes.insert(session, trust.clone().into());
            }
            if !approved(&id)? {
                result.push_str(&format!(
                    "\n[hooks.state.{}]\ntrusted_hash = '{hash}'\n",
                    json!(id)
                ));
                state.insert(id, trust.into());
            }
        }
    }
    if result.parse::<toml::Table>().ok() != Some(expected) {
        return Err("cannot preserve Codex settings".into());
    }
    if !hashes.is_empty() {
        flags.push(format!("hooks.state={}", toml::Value::Table(hashes)));
    }
    Ok(((source != result).then_some(result), flags))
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

pub(crate) fn apply(
    home: &Path,
    o: &crate::launch::Options,
    root: &Path,
    ws: &Path,
    binary: &Path,
) -> Result<Vec<String>, String> {
    let tool = o.tool();
    let key = root.to_str().ok_or("invalid trust path")?;
    let path = match tool {
        "claude" => std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.into())
            .join(".claude.json"),
        "codex" => std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"))
            .join("config.toml"),
        _ => return Ok(Vec::new()),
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
    let (next, flags) = if tool == "codex" {
        codex(source, key, ws, binary, o.reuse())?
    } else {
        (claude(source, key)?, Vec::new())
    };
    if let Some(text) = next {
        if read()? != before {
            return Err("native trust store changed".into());
        }
        super::terminal::write(&path, &text, mode)?;
    }
    Ok(flags)
}

#[test]
fn codex_trust_is_bound_to_both_pinned_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();
    let path = ws.join(".codex/hooks.json");
    fs::create_dir(path.parent().unwrap()).unwrap();
    let hooks = workspace::payload::codex_hooks("/pinned/slop");
    fs::write(&path, format!("{hooks}\n")).unwrap();
    let apply = |s: &str| codex(s, "repo", &ws, Path::new("/pinned/slop"), false);
    let source = "# preserve\n[projects.repo]\ntrust_level='trusted'\n";
    let next = apply(source).unwrap().0.unwrap();
    assert!(next.starts_with(source));
    assert!(apply(&next).unwrap().0.is_none());
    for name in ["pre_tool_use", "permission_request"] {
        assert!(next.contains(&format!("{}:{name}:0:0", path.display())));
    }
    assert!(apply(&next.replace("sha256:", "wrong:")).is_err());
    fs::write(
        &path,
        format!("{hooks}\n").replace("/pinned/slop", "foreign"),
    )
    .unwrap();
    assert!(apply(source).is_err());
}
