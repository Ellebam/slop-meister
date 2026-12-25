use super::*;
use serde_json::{Value, json};

const CLAUDE: &str = ".claude/settings.json";
const AGY: &str = ".gemini/antigravity-cli/settings.json";
const RULES: &str = ".codex/rules/permissions.rules";

fn invalid() -> io::Error {
    io::Error::other("invalid client settings")
}

fn invalid_agy() -> io::Error {
    io::Error::other(format!("invalid client settings in ~/{AGY}"))
}

fn object(bytes: &[u8]) -> io::Result<Value> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if !value.is_object() {
        return Err(invalid());
    }
    Ok(value)
}

fn section<'a>(value: &'a mut Value, key: &str) -> io::Result<&'a mut Value> {
    let section = value
        .as_object_mut()
        .ok_or_else(invalid)?
        .entry(key)
        .or_insert(json!({}));
    if !section.is_object() {
        return Err(invalid());
    }
    Ok(section)
}

fn append(value: &mut Value, key: &str, items: &Value, hooks: bool) -> io::Result<()> {
    let list = value
        .as_object_mut()
        .ok_or_else(invalid)?
        .entry(key)
        .or_insert(json!([]))
        .as_array_mut()
        .ok_or_else(invalid)?;
    let wanted = items.as_array().ok_or_else(invalid)?;
    if list.iter().chain(wanted).any(|item| {
        if hooks {
            !item["hooks"].is_array()
        } else {
            !item.is_string()
        }
    }) {
        return Err(invalid());
    }
    for item in wanted {
        if !list.contains(item) {
            list.push(item.clone());
        }
    }
    Ok(())
}

fn claude(host: &mut Value, source: &Value) -> io::Result<()> {
    host["autoMemoryEnabled"] = json!(false);
    let mut deny = source["permissions"]
        .get("deny")
        .cloned()
        .unwrap_or(json!([]));
    let entries = deny.as_array_mut().ok_or_else(invalid)?;
    if entries.iter().any(|rule| !rule.is_string()) {
        return Err(invalid());
    }
    // Rendered allows, questions and the other tool restrictions are session-only.
    entries.retain(|rule| rule.as_str().is_some_and(|s| s.starts_with("Bash(")));
    for path in slop_policy::rules::parse(slop_policy::rules::SOURCE)
        .map_err(|_| invalid())?
        .private_memory
        .paths
    {
        entries.push(json!(format!("Edit({path}/**)")));
    }
    append(section(host, "permissions")?, "deny", &deny, false)?;
    if let Some(mut soft) = source["autoMode"].get("soft_deny").cloned() {
        if host["permissions"]["defaultMode"] == "bypassPermissions"
            && host["skipDangerousModePermissionPrompt"] == true
            && host["autoMode"]["soft_deny"]
                .as_array()
                .is_some_and(|rules| !rules.is_empty())
        {
            soft.as_array_mut()
                .ok_or_else(invalid)?
                .retain(|rule| rule != "$defaults");
        }
        let auto = section(host, "autoMode")?;
        // Homes set up before the new name keep each rule, but show it under the new name.
        let held = auto.get_mut("soft_deny").and_then(Value::as_array_mut);
        for rule in held.into_iter().flatten() {
            if let Some(rest) = rule
                .as_str()
                .and_then(|s| s.strip_prefix("Slopmeister guarded actions"))
            {
                *rule = json!(format!("Ikarus guarded actions{rest}"));
            }
        }
        append(auto, "soft_deny", &soft, false)?;
    }
    hooks::rewrite(host)?;
    if let Some(groups) = source.get("hooks") {
        for (event, wanted) in groups.as_object().ok_or_else(invalid)? {
            append(section(host, "hooks")?, event, wanted, true)?;
        }
    }
    Ok(())
}

fn agy(home: &Path, host: &mut Value, mut source: Value) -> io::Result<()> {
    let policy = slop_policy::rules::parse(slop_policy::rules::SOURCE).map_err(|_| invalid())?;
    let mut roots = vec![home.join(".local/state/slopmeister")];
    for path in policy.private_memory.paths {
        let mut dir = home.to_owned();
        for part in path
            .split('/')
            .skip(1)
            .take_while(|part| !part.contains('*'))
        {
            dir.push(part);
        }
        roots.push(dir);
    }
    let rules = section(&mut source, "permissions")?;
    let extra: Vec<_> = roots
        .iter()
        .map(|dir| format!("write_file({})", dir.display()))
        .collect();
    append(rules, "deny", &json!(extra), false)?;
    let held = host["permissions"]["deny"].as_array().map_or(0, Vec::len);
    for (name, value) in rules.as_object().ok_or_else(invalid)? {
        append(
            section(host, "permissions").map_err(|_| invalid_agy())?,
            name,
            value,
            false,
        )
        .map_err(|_| invalid_agy())?;
    }
    // A deny the guard cannot evaluate makes it refuse every command, so name it instead of installing it.
    let denies: Vec<String> =
        serde_json::from_value(host["permissions"]["deny"].clone()).map_err(|_| invalid_agy())?;
    if let Some(rule) = slop_policy::hooks::agy_unusable(&denies) {
        // The merge appends the rules of the build, so a later number is not a rule of the home file.
        let build = rules["deny"].as_array().filter(|_| rule > held);
        if let Some(n) = build.and_then(|own| own.iter().position(|own| *own == denies[rule - 1])) {
            return Err(io::Error::other(format!(
                "dist/agy/settings.json of this build has invalid deny rule #{}. In a checkout run ikarus render again, or run the command in ~/.local/share/slop/current",
                n + 1
            )));
        }
        return Err(io::Error::other(format!(
            "~/{AGY} has invalid deny rule #{rule}, check its command syntax"
        )));
    }
    for (key, value) in source.as_object().ok_or_else(invalid)? {
        if key == "permissions" {
            continue;
        }
        if matches!(key.as_str(), "enableTerminalSandbox" | "useG1Credits") && value == false {
            host.as_object_mut().unwrap().remove(key);
        } else {
            host[key] = value.clone();
        }
    }
    Ok(())
}

fn codex(old: &[u8], source: &[u8]) -> io::Result<Vec<u8>> {
    let mut text = std::str::from_utf8(old).map_err(|_| invalid())?.to_owned();
    for line in std::str::from_utf8(source).map_err(|_| invalid())?.lines() {
        // Match the renderer's two JSON arguments without evaluating a rules file.
        let Some((pattern, decision)) = line
            .strip_prefix("prefix_rule(pattern=")
            .and_then(|rule| rule.strip_suffix(')'))
            .and_then(|rule| rule.split_once(", decision="))
        else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<Vec<String>>(pattern) else {
            continue;
        };
        let tokens: Vec<_> = parsed.iter().map(String::as_str).collect();
        let suffix = if let Some(rest) = decision.strip_prefix(r#""forbidden""#) {
            rest
        } else if let Some(rest) = decision.strip_prefix(r#""allow""#)
            && matches!(
                tokens.as_slice(),
                ["op", "run"]
                    | [
                        "slop" | "ikarus",
                        "action",
                        "jira-read" | "confluence-read" | "asc-read"
                    ]
                    | ["az", "repos", "list" | "show"]
                    | ["az", "repos", "pr", "list" | "show"]
                    | ["az", "pipelines", "build" | "runs", "list" | "show"]
            )
        {
            rest
        } else {
            continue;
        };
        if !(suffix.is_empty()
            || suffix
                .strip_prefix(", justification=")
                .is_some_and(|why| serde_json::from_str::<String>(why).is_ok()))
            || text.lines().any(|existing| existing.trim() == line)
        {
            continue;
        }
        // The same rule from before the new name gives way in its place, any other line stays.
        let before = line.replace("Ikarus", "Slopmeister");
        if text.lines().any(|held| held.trim() == before) {
            text = text
                .split_inclusive('\n')
                .map(|held| match held.trim() == before {
                    true => format!("{line}\n"),
                    false => held.to_owned(),
                })
                .collect();
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(line);
        text.push('\n');
    }
    Ok(text.into_bytes())
}

pub(super) fn client(path: &Path) -> bool {
    [CLAUDE, AGY, RULES].contains(&path.to_str().unwrap_or(""))
}

pub(super) fn merge(
    home: &Path,
    path: &Path,
    source: &[u8],
    old: Option<&[u8]>,
) -> io::Result<Vec<u8>> {
    if path == Path::new(RULES) {
        return codex(old.unwrap_or_default(), source);
    }
    let is_agy = path == Path::new(AGY);
    let original =
        object(old.unwrap_or(b"{}")).map_err(|e| if is_agy { invalid_agy() } else { e })?;
    let mut host = original.clone();
    let source = object(source)?;
    if path == Path::new(CLAUDE) {
        claude(&mut host, &source)?;
    } else {
        agy(home, &mut host, source)?;
    }
    if let Some(bytes) = old
        && host == original
    {
        return Ok(bytes.to_vec());
    }
    Ok(serde_json::to_vec_pretty(&host)?)
}
