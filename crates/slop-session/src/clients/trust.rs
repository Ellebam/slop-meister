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
    previous: &[PathBuf],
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
        let pinned = |path: &Path| {
            path.to_str()
                .map(|s| workspace::payload::codex_hooks(&super::quote(s)))
                .ok_or("invalid binary")
        };
        let mut hooks = pinned(binary)?;
        let prior = previous
            .iter()
            .map(|p| pinned(p))
            .collect::<Result<Vec<_>, _>>()?;
        let saved = workspace::read(&path)?;
        if saved != format!("{hooks}\n").as_bytes() {
            // A workspace from before the turn end check keeps the file its release wrote.
            hooks["hooks"].as_object_mut().unwrap().remove("Stop");
            if !reuse || saved != format!("{hooks}\n").as_bytes() {
                return Err("unexpected Codex workspace hooks".into());
            }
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
            ("Stop", "stop"),
        ] {
            if hooks["hooks"][event].is_null() {
                continue;
            }
            let id = format!("{}:{native}:0:0", path.display());
            let hash = slop_policy::hooks::codex_hash(hooks["hooks"][event][0].clone(), native);
            let registration =
                |value: &str| format!("\n[hooks.state.{}]\ntrusted_hash = '{value}'\n", json!(id));
            // Only rotate this workspace's generated entry on a verified upgrade.
            // The final TOML comparison also protects unrelated entries and comments.
            if let Some(entry) = state.get_mut(&id)
                && let Some(value) = entry.get_mut("trusted_hash")
                && let Some(old_hash) = prior
                    .iter()
                    .map(|old| {
                        slop_policy::hooks::codex_hash(old["hooks"][event][0].clone(), native)
                    })
                    .find(|old| value.as_str() == Some(old))
            {
                result = result.replacen(&registration(&old_hash), &registration(&hash), 1);
                *value = hash.clone().into();
            }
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
                result.push_str(&registration(&hash));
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
    previous: &[PathBuf],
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
        codex(source, key, ws, binary, previous, o.reuse())?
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
    let binary = Path::new("/pinned/slop");
    let apply = |s: &str| codex(s, "repo", &ws, binary, &[], false);
    let source = "# preserve\n[projects.repo]\ntrust_level='trusted'\n";
    let next = apply(source).unwrap().0.unwrap();
    assert!(next.starts_with(source));
    assert!(apply(&next).unwrap().0.is_none());
    for name in ["pre_tool_use", "permission_request", "stop"] {
        assert!(next.contains(&format!("{}:{name}:0:0", path.display())));
    }
    assert!(apply(&next.replace("sha256:", "wrong:")).is_err());
    fs::write(
        &path,
        format!("{hooks}\n").replace("/pinned/slop", "foreign"),
    )
    .unwrap();
    assert!(apply(source).is_err());
    let upgraded = workspace::payload::codex_hooks("/next/slop");
    fs::write(&path, format!("{upgraded}\n")).unwrap();
    let upgrade = |s: &str| {
        codex(
            s,
            "repo",
            &ws,
            Path::new("/next/slop"),
            &[binary.into()],
            true,
        )
    };
    assert!(upgrade(&next.replace("sha256:", "wrong:")).is_err());
    assert!(upgrade(&format!("{next}enabled = false\n")).is_err());
    let refreshed = upgrade(&next).unwrap().0.unwrap();
    assert!(refreshed.starts_with(source));
    assert!(upgrade(&refreshed).unwrap().0.is_none());
}

#[test]
fn only_the_exact_hook_file_of_the_older_release_restarts() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().canonicalize().unwrap();
    let path = ws.join(".codex/hooks.json");
    fs::create_dir(path.parent().unwrap()).unwrap();
    // The bytes the release before the turn end check wrote for this program.
    let old = r#"{"hooks":{"PermissionRequest":[{"hooks":[{"command":"/pinned/slop hook notice","timeout":300,"type":"command"}]}],"PreToolUse":[{"hooks":[{"command":"reply=$(/pinned/slop hook guard 2>/dev/null) || exit 2\n[ -z \"$reply\" ] || printf '%s\\n' \"$reply\"","timeout":30,"type":"command"}],"matcher":"^(apply_patch|Bash)$"}]}}
"#;
    let apply = |text: &str, reuse| {
        fs::write(&path, text).unwrap();
        let binary = Path::new("/pinned/slop");
        codex("", "repo", &ws, binary, &[], reuse).map(|(next, _)| next.unwrap())
    };
    let trust = apply(old, true).unwrap();
    for name in ["pre_tool_use", "permission_request"] {
        assert!(trust.contains(&format!("{}:{name}:0:0", path.display())));
    }
    assert!(!trust.contains(":stop:"));
    // A new workspace never starts with it.
    assert!(apply(old, false).is_err());
    let mut lacks_request: serde_json::Value = serde_json::from_str(old).unwrap();
    let events = lacks_request["hooks"].as_object_mut().unwrap();
    events.remove("PermissionRequest").unwrap();
    for other in [
        old.replace("/pinned/slop", "/other/slop"),
        old.replace("hook guard", "hook state"),
        old.replace("\"timeout\":30,", "\"timeout\":31,"),
        old.trim_end().to_owned(),
        format!("{lacks_request}\n"),
    ] {
        assert!(apply(&other, true).is_err(), "{other}");
    }
}
