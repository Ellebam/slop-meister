use super::{invalid, quality, render};
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub(super) fn check(path: &Path, text: &str, budgets: &toml::Table) -> io::Result<()> {
    let name = path.file_name().unwrap().to_string_lossy();
    let (category, limit, part) = match name.as_ref() {
        "global.md" | "AGENTS.md" | "CLAUDE.md" => ("global", 6200, text),
        "SKILL.md" => (
            "skill",
            136,
            text.split_once("\n---\n").map_or(text, |(head, _)| head),
        ),
        "role.md" => ("role", 2000, text),
        "bot.md" => ("bot", 2900, text),
        "CONTEXT.md" => ("router", 2500, text),
        "CUSTOMER.md" | "tickets.md" => ("constraints", 3000, text),
        _ if path.components().any(|v| v.as_os_str() == "bots") => ("delta", 900, text),
        _ if path.components().any(|v| v.as_os_str() == "plots") => ("plot", 5700, text),
        _ => return Ok(()),
    };
    if part.len() > limit {
        return Err(invalid(path, 1, "UTF-8 byte budget exceeded"));
    }
    if !budgets.is_empty()
        && matches!(category, "global" | "plot" | "skill")
        && !budgets.contains_key(category)
    {
        return Err(invalid(path, 1, "missing token budget"));
    }
    if let Some(cap) = budgets.get(category) {
        let max = cap
            .as_integer()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| invalid(path, 1, "invalid token budget"))?;
        if text.len() > max {
            return Err(invalid(
                path,
                1,
                "token budget exceeded (UTF-8 upper bound)",
            ));
        }
    }
    Ok(())
}

const SKILL_BYTES: usize = 315_000;

pub(super) fn public_asset_budgets(root: &Path, files: &[PathBuf]) -> io::Result<()> {
    // Compose the inventoried public plots with the real renderer, isolated from
    // both the checkout's legacy dist and the user's private overlay.
    let stage = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let dir = stage.path();
    fs::create_dir(dir.join("src"))?;
    fs::write(dir.join("src/permissions.toml"), "")?;
    fs::write(dir.join("Cargo.toml"), "")?;
    let mut skills = 0;
    let budgets = toml::Table::new();
    let assets = root.join("assets");
    for path in files {
        let Ok(name) = path.strip_prefix(&assets) else {
            continue;
        };
        let markdown = name.extension().is_some_and(|ext| ext == "md");
        if !markdown && !name.ends_with("plot.toml") {
            continue;
        }
        let text = String::from_utf8(quality::read(path, false)?).map_err(io::Error::other)?;
        if markdown {
            check(name, &text, &budgets)?;
            if name.starts_with("skills") {
                skills += text.len();
                if skills > SKILL_BYTES {
                    return Err(invalid(
                        &assets.join("skills"),
                        1,
                        "UTF-8 byte budget exceeded",
                    ));
                }
            }
        }
        let target = if name == Path::new("home/global.md") {
            dir.join("plots/home/global.md")
        } else if name.starts_with("plots") {
            dir.join(name)
        } else {
            continue;
        };
        fs::create_dir_all(target.parent().unwrap())?;
        fs::write(target, text)?;
    }
    render::run(dir, false)?;
    for client in ["claude", "codex"] {
        for entry in fs::read_dir(dir.join("dist").join(client).join("plots"))? {
            let file = entry?;
            check(
                &Path::new("plots").join(file.file_name()),
                &fs::read_to_string(file.path())?,
                &budgets,
            )?;
        }
    }
    Ok(())
}

#[test]
fn byte_limits_include_exact_boundary() {
    for (file, cap) in [
        ("global.md", 6200),
        ("plots/a.md", 5700),
        ("role.md", 2000),
        ("SKILL.md", 136),
        ("bot.md", 2900),
        ("bots/lead.md", 900),
    ] {
        let body = "é".repeat(cap / 2);
        let path = Path::new(file);
        check(path, &body, &toml::Table::new()).unwrap();
        assert!(
            check(path, &(body + "x"), &toml::Table::new())
                .unwrap_err()
                .to_string()
                .contains("byte budget")
        );
    }
}

#[test]
fn public_asset_budgets_match_measured_limits() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = vec![];
    let mut dirs = vec![root.join("assets")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                dirs.push(entry.path());
            } else {
                files.push(entry.path());
            }
        }
    }
    public_asset_budgets(&root, &files).unwrap();

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut files = vec![];
    for (name, body) in [
        ("home/global.md", "rules"),
        ("plots/base/plot.md", "{{FILL:part}}"),
        ("plots/task/plot.toml", "[plot]\nbase = 'base'"),
        ("plots/task/part.md", &"x".repeat(5699)),
        ("skills/guide.md", &"é".repeat(SKILL_BYTES / 2 - 1)),
        ("skills/other.md", "ab"),
    ] {
        let path = root.join("assets").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
        files.push(path);
    }
    public_asset_budgets(root, &files).unwrap();
    // Composition adds the final newline even when the fragment fits.
    fs::write(root.join("assets/plots/task/part.md"), "x".repeat(5700)).unwrap();
    let error = public_asset_budgets(root, &files).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("plots/task.md:1: UTF-8 byte budget exceeded")
    );
    fs::write(root.join("assets/plots/task/part.md"), "short").unwrap();
    fs::write(root.join("assets/skills/other.md"), "abc").unwrap();
    let error = public_asset_budgets(root, &files).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("assets/skills:1: UTF-8 byte budget exceeded")
    );
}
