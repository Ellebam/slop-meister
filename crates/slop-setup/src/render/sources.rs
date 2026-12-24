use super::*;
use std::collections::BTreeSet;

pub(super) fn dirs(path: &Path) -> io::Result<Vec<String>> {
    if !path.try_exists()? {
        return Ok(vec![]);
    }
    let mut names = vec![];
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| io::Error::other("non-UTF8 directory"))?;
        if entry.file_type()?.is_dir() && !name.starts_with('.') {
            names.push(name)
        }
    }
    names.sort();
    Ok(names)
}

fn tool_body(text: &str, tool: &str, source: &Path) -> io::Result<String> {
    let mut out = String::new();
    let mut active = None;
    for (i, line) in text.split_inclusive('\n').enumerate() {
        let trimmed = line.trim_end_matches('\n');
        let error = || {
            io::Error::other(format!(
                "{}:{}: invalid tool block",
                source.display(),
                i + 1
            ))
        };
        if let Some(name) = trimmed
            .strip_prefix("{{TOOL:")
            .and_then(|s| s.strip_suffix("}}"))
        {
            if active.is_some() || !matches!(name, "claude" | "codex" | "agy" | "opencode") {
                return Err(error());
            }
            active = Some(name);
        } else if trimmed == "{{/TOOL}}" {
            active.take().ok_or_else(error)?;
        } else if active.is_none_or(|name| name == tool) {
            out.push_str(line);
        }
    }
    if active.is_some() {
        return Err(io::Error::other(format!(
            "{}: unclosed tool block",
            source.display()
        )));
    }
    Ok(out)
}

pub(super) fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|s| s.strip_prefix(key)?.strip_prefix(':').map(str::trim))
}

pub(super) fn skills(
    root: &Path,
    target: Option<&str>,
    lean: bool,
    out: &mut Output,
) -> io::Result<()> {
    let shared = root.join("src/skills");
    let (parent, base) = match target {
        Some(t) => (
            root.join("plots").join(t).join("skills"),
            format!("targets/{t}/skills"),
        ),
        None => (shared.clone(), "skills".into()),
    };
    let names = dirs(&parent)?;
    let shared_skills: BTreeSet<String> = if lean && target.is_some() {
        dirs(&shared)?.into_iter().collect()
    } else {
        BTreeSet::new()
    };
    let overlay_skills: BTreeSet<String> = if lean && target.is_some() {
        names.iter().cloned().collect()
    } else {
        BTreeSet::new()
    };
    for name in &names {
        let name = name.clone();
        let dir = parent.join(&name);
        let source = if target.is_some() && !dir.join("SKILL.md").is_file() {
            shared.join(&name)
        } else {
            dir.clone()
        };
        let path = source.join("SKILL.md");
        let text = fs::read_to_string(&path)?;
        let (header, body) = text
            .strip_prefix("---\n")
            .and_then(|s| s.split_once("\n---\n"))
            .ok_or_else(|| io::Error::other(format!("{}: invalid frontmatter", path.display())))?;
        let meta = optional_text(&source.join("skill.meta.yaml"))?;
        let mut payload = Tree::new();
        read_tree(&source, &source, &mut payload)?;
        if source != dir {
            read_tree(&dir, &dir, &mut payload)?;
        }
        // The lean client trees sit deeper than the source bundle. Relocate shared
        // workspace-root links and inherited overlay links to non-overlaid shared skills.
        let relocate = |file: &Path, text: &str| {
            if !lean || !text.contains("../") {
                return None;
            }
            let inherited = dir != source && !dir.join(file).is_file();
            let from = if inherited { &source } else { &dir };
            let from = from.strip_prefix(root).ok()?.join(file);
            let dest = Path::new("dist")
                .join(out.clients[0].0)
                .join(&base)
                .join(&name)
                .join(file);
            let extra = dest.components().count() - from.components().count();
            let doc = crate::check::markdown::parse(&from, text).ok()?;
            if inherited {
                doc.relocated_overlay(text, &from, file, extra, &shared_skills, &overlay_skills)
            } else {
                doc.relocated(text, &from, extra)
            }
        };
        let moved = relocate(Path::new("SKILL.md"), body);
        let body = moved.as_deref().unwrap_or(body);
        for (file, (bytes, _)) in &mut payload {
            if file != Path::new("SKILL.md")
                && file.extension().is_some_and(|ext| ext == "md")
                && let Ok(text) = std::str::from_utf8(bytes)
                && let Some(moved) = relocate(file, text)
            {
                *bytes = moved.into_bytes();
            }
        }
        for &(tool, _, _) in out.clients {
            let prefix = format!("{tool}/{base}/{name}");
            let body = tool_body(body, tool, &path)?;
            let rendered = if tool == "codex" {
                let desc = field(&meta, "codex_description")
                    .or_else(|| field(header, "description"))
                    .unwrap_or_default();
                // A renamed skill keeps its present name, because the hidden second one has the older.
                let own = field(&meta, "codex_name")
                    .filter(|id| target.is_some() || workspace::old_name(&name) != Some(*id));
                let id = own.unwrap_or(&name);
                let mut interface = String::new();
                for key in ["display_name", "short_description", "default_prompt"] {
                    if let Some(value) = field(&meta, &format!("codex_{key}")) {
                        if interface.is_empty() {
                            interface.push_str("interface:\n")
                        }
                        interface
                            .push_str(&format!("  {key}: {}\n", serde_json::to_string(value)?));
                    }
                }
                if field(header, "disable-model-invocation") == Some("true") {
                    interface.push_str("policy:\n  allow_implicit_invocation: false\n")
                }
                if !interface.is_empty() {
                    out.add(&format!("{prefix}/agents/openai.yaml"), interface)?;
                }
                format!(
                    "---\nname: {id}\ndescription: {desc}\n---\n\n{}",
                    body.trim_start_matches('\n')
                )
            } else {
                format!("---\n{header}\n---\n{body}")
            };
            out.add(&format!("{prefix}/SKILL.md"), rendered)?;
            for (file, value) in &payload {
                if file == Path::new("SKILL.md")
                    || file == Path::new("skill.meta.yaml")
                    || file.components().any(|c| c.as_os_str() == "__pycache__")
                {
                    continue;
                }
                let dest = Path::new(&prefix).join(file);
                if out.files.insert(dest, value.clone()).is_some() {
                    return Err(io::Error::other("skill payload collision"));
                }
            }
        }
        // Codex reads no second name from a header. A hidden skill leads the older name there.
        if target.is_none()
            && let Some(old) = field(header, "name")
            && old != name
            && safe_name(old)
            && !names.iter().any(|n| n == old)
        {
            let prefix = format!("codex/{base}/{old}");
            out.add(
                &format!("{prefix}/SKILL.md"),
                format!("---\nname: {old}\ndescription: Older name of {name}.\n---\n\nRead [{name}](../{name}/SKILL.md) and follow it with the same text. It is this skill under its present name.\n"),
            )?;
            out.add(
                &format!("{prefix}/agents/openai.yaml"),
                "policy:\n  allow_implicit_invocation: false\n",
            )?;
            out.record("alias", old, "shared");
        }
        if let Some(t) = target {
            out.record("target-skill", &format!("{t}/{name}"), t)
        } else {
            out.record("skill", &name, "shared")
        }
    }
    Ok(())
}

pub(super) fn compose(plots: &Path, name: &str, depth: u8) -> io::Result<String> {
    let dir = plots.join(name);
    if depth > 2 || !safe_name(name) {
        return Err(io::Error::other(format!(
            "{}: invalid planet base",
            dir.display()
        )));
    }
    if dir.join("plot.md").is_file() {
        return fs::read_to_string(dir.join("plot.md"));
    }
    let spec = table(&dir.join("plot.toml"))?;
    let base = spec
        .get("plot")
        .and_then(|v| v.get("base"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| io::Error::other("missing planet base"))?;
    let text = compose(plots, base, depth + 1)?;
    let mut seen = BTreeSet::new();
    let mut lines = vec![];
    for line in text.lines() {
        if let Some(key) = line
            .strip_prefix("{{FILL:")
            .and_then(|s| s.strip_suffix("}}"))
        {
            if !safe_name(key) || !seen.insert(key) {
                return Err(io::Error::other("invalid planet marker"));
            }
            let fragment = fs::read_to_string(dir.join(format!("{key}.md")))?;
            if !fragment.trim_end().is_empty() {
                lines.push(fragment.trim_end().to_owned())
            }
        } else {
            lines.push(line.to_owned())
        }
    }
    Ok(format!("{}\n", lines.join("\n").trim_end_matches('\n')))
}
