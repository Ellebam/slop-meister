use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["check"],
    flags: &[
        ("kind", 1),
        ("skip", 1),
        ("report", 1),
        ("list", 0),
        ("inventory", 0),
        ("root", 1),
        ("pr-text", 1),
        ("mutate", 0),
    ],
}];
pub(crate) mod markdown;
mod mutate;
mod parity;

use crate::{api::Module, quality, render};
use clap::ArgMatches;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

fn invalid(path: &Path, line: usize, why: &str) -> io::Error {
    io::Error::other(format!("{}:{line}: {why}", path.display()))
}

fn budget(path: &Path, text: &str, budgets: &toml::Table) -> io::Result<()> {
    let name = path.file_name().unwrap().to_string_lossy();
    let (category, limit, part) = match name.as_ref() {
        "global.md" | "AGENTS.md" | "CLAUDE.md" => ("global", 5500, text),
        "SKILL.md" => (
            "skill",
            3500,
            text.split_once("\n---\n").map_or(text, |(head, _)| head),
        ),
        "role.md" => ("role", 2000, text),
        "bot.md" => ("bot", 3000, text),
        "CONTEXT.md" => ("router", 2500, text),
        "CUSTOMER.md" | "tickets.md" => ("constraints", 3000, text),
        _ if path.components().any(|v| v.as_os_str() == "bots") => ("delta", 1000, text),
        _ if path.components().any(|v| v.as_os_str() == "plots") => ("plot", 6000, text),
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

fn interfaces(root: &Path, modules: &[Module]) -> io::Result<BTreeMap<String, &'static Command>> {
    let path = root.join("permissions.toml");
    let spec = render::table(&path)?;
    let commands = spec
        .get("commands")
        .and_then(|v| v.as_table())
        .ok_or_else(|| invalid(&path, 1, "missing commands"))?;
    let mut map = BTreeMap::new();
    for (id, values) in commands {
        let error = || invalid(&path, 1, "command or flag mismatch");
        let declared = modules
            .iter()
            .flat_map(|m| m.0.iter())
            .flat_map(|cs| cs.iter())
            .find(|c| c.path.join(" ") == *id)
            .ok_or_else(error)?;
        let flags: BTreeSet<String> = declared.flags.iter().map(|(f, _)| f.to_string()).collect();
        let wanted = values.as_array().ok_or_else(error)?;
        if flags.len() != wanted.len()
            || !flags
                .iter()
                .all(|f| wanted.iter().any(|v| v.as_str() == Some(f)))
        {
            return Err(error());
        }
        map.insert(id.clone(), declared);
    }
    for id in ["render", "check"] {
        if !map.contains_key(id) {
            return Err(invalid(&path, 1, "missing command declaration"));
        }
    }
    Ok(map)
}

fn reference<'a>(
    call: &str,
    commands: &'a BTreeMap<String, &'static Command>,
    path: &Path,
) -> io::Result<Option<&'a str>> {
    let words: Vec<_> = call.split_whitespace().collect();
    let words = words.strip_prefix(&["--json"]).unwrap_or(&words);
    if matches!(words, ["help"] | ["--help"] | ["--version"]) {
        return Ok(None);
    }
    let words = words.strip_prefix(&["help"]).unwrap_or(words);
    let (id, command) = commands
        .iter()
        .filter(|(_, cmd)| words.starts_with(cmd.path))
        .max_by_key(|(_, cmd)| cmd.path.len())
        .ok_or_else(|| invalid(path, 1, "unknown command"))?;
    for word in &words[command.path.len()..] {
        // Clap supplies help and the global JSON switch outside the command declarations.
        if matches!(*word, "--help" | "--json") {
            continue;
        }
        if let Some(flag) = word.strip_prefix("--") {
            let (name, value) = flag
                .split_once('=')
                .map_or((flag, false), |(k, _)| (k, true));
            if !command
                .flags
                .iter()
                .any(|&(key, arity)| key == name && (!value || arity == 1))
            {
                return Err(invalid(path, 1, "unknown flag"));
            }
        }
    }
    Ok(Some(id))
}

pub(crate) fn run(args: &ArgMatches, modules: &[Module], check: bool) -> io::Result<String> {
    let kind = args.get_one::<String>("kind").map_or("all", String::as_str);
    let mut stages = match kind {
        "all" if check => vec!["quality", "render", "fence"],
        "all" | "lint" | "quality" => vec!["quality"],
        "tests" if check => vec!["render", "fence"],
        _ => return Err(io::Error::other("unknown check kind")),
    };
    for skip in args.get_many::<String>("skip").into_iter().flatten() {
        if !stages.contains(&skip.as_str()) {
            return Err(io::Error::other("unknown or unselected check"));
        }
        stages.retain(|name| name != skip);
    }
    let mutate = check && args.get_flag("mutate");
    if stages.is_empty() || mutate && !stages.contains(&"fence") {
        return Err(io::Error::other("missing required check"));
    }
    if args.get_flag("list") {
        return Ok(stages.join("\n"));
    }
    let result = inspect(args, modules, &stages, mutate);
    if let Some(path) = args.get_one::<String>("report") {
        let payload = serde_json::json!({"v":1,"checks":stages,"ok":result.is_ok(),"message":result.as_ref().map(String::as_str).unwrap_or("failed")});
        crate::install::atomic(
            &std::env::current_dir()?.join(path),
            &serde_json::to_vec(&payload)?,
            None,
        )?;
    }
    result
}
fn inspect(
    args: &ArgMatches,
    modules: &[Module],
    stages: &[&str],
    mutations: bool,
) -> io::Result<String> {
    let root = Path::new(args.get_one::<String>("root").map_or(".", String::as_str))
        .canonicalize()
        .ok()
        .filter(|p| p.is_dir())
        .ok_or_else(|| io::Error::other("set --root to a readable workspace directory"))?;
    let files = quality::inventory(&root, args.get_one::<String>("pr-text").map(String::as_str))?;
    if args.get_flag("inventory") {
        if mutations {
            return Err(io::Error::other("inventory cannot run mutations"));
        }
        let markdown = files
            .iter()
            .filter(|p| p.extension().is_some_and(|s| s == "md"))
            .count();
        return Ok(format!(
            "{} files, {markdown} Markdown documents",
            files.len()
        ));
    }
    let lean = root.join("models.toml").is_file()
        || root.join("permissions.toml").is_file()
        || !root.join("src/permissions.toml").is_file();
    let mut docs = BTreeMap::new();
    let mut owners = BTreeSet::new();
    let mut bodies = BTreeSet::new();
    let mut script = None;
    let mut instructions = String::new();
    let mut used = BTreeSet::new();
    let mut budgets = toml::Table::new();
    let mut commands = BTreeMap::new();
    if lean {
        if !root.join("permissions.toml").is_file() || !root.join("models.toml").is_file() {
            return Err(io::Error::other(
                "set --root to a workspace with permissions.toml and models.toml or use --inventory for leak checks alone",
            ));
        }
        commands = interfaces(&root, modules)?;
        budgets = render::table(&root.join("models.toml"))?
            .get("tokens")
            .and_then(|v| v.as_table())
            .cloned()
            .ok_or_else(|| invalid(&root.join("models.toml"), 1, "missing token budgets"))?;
    }
    static CALLS: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"`slop ([a-z-][^`]*)`").unwrap());
    let calls = &*CALLS;
    for path in &files {
        let relative = path.strip_prefix(&root).map_err(io::Error::other)?;
        if lean && path.ends_with("plot.toml") {
            let table = render::table(path)?;
            let list = table
                .get("plot")
                .and_then(|v| v.get("owns"))
                .and_then(|v| v.as_array())
                .ok_or_else(|| invalid(path, 1, "missing owns"))?;
            if list.is_empty() {
                return Err(invalid(path, 1, "missing owns"));
            }
            for owner in list {
                let owner = owner
                    .as_str()
                    .filter(|s| render::safe_name(s))
                    .ok_or_else(|| invalid(path, 1, "invalid owner"))?;
                if !owners.insert(owner.to_string()) {
                    return Err(invalid(path, 1, "duplicate owner"));
                }
            }
        }
        if path.extension().is_none_or(|s| s != "md") {
            continue;
        }
        let text = fs::read_to_string(path)?;
        let mut doc = markdown::parse(path, &text)?;
        if lean && relative.starts_with("src/skills") {
            // Compare client trees at their delivered depth. Validate source links in place.
            if let Some(delivered) = doc.relocated(&text, relative, 1) {
                doc.blocks = markdown::parse(path, &delivered)?.blocks;
            }
        }
        if lean {
            budget(relative, &text, &budgets)?;
            if relative.starts_with("plots") || relative.starts_with("src/skills") {
                let rules = doc
                    .body
                    .split_once("\n---\n")
                    .map_or(doc.body.as_str(), |(_, body)| body);
                for (line, rule) in rules.lines().enumerate() {
                    let rule = rule.trim();
                    if !rule.starts_with('#')
                        && !rule.is_empty()
                        && !bodies.insert(rule.split_whitespace().collect::<Vec<_>>().join(" "))
                    {
                        return Err(invalid(path, line + 1, "duplicate rule body"));
                    }
                }
            }
            if relative.starts_with("src/skills") && path.ends_with("SKILL.md") {
                let owner = text
                    .strip_prefix("---\n")
                    .and_then(|v| v.split_once("\n---\n"))
                    .ok_or_else(|| invalid(path, 1, "missing frontmatter"))?
                    .0
                    .lines()
                    .find_map(|s| s.strip_prefix("owns: "))
                    .filter(|s| render::safe_name(s))
                    .ok_or_else(|| invalid(path, 1, "missing owns"))?;
                if !owners.insert(owner.into()) {
                    return Err(invalid(path, 1, "duplicate owner"));
                }
                let body = doc
                    .body
                    .split_once("\n---\n")
                    .ok_or_else(|| invalid(path, 1, "missing frontmatter"))?
                    .1;
                instructions.push_str(body);
                for call in calls.captures_iter(body) {
                    if let Some(id) = reference(&call[1], &commands, path)? {
                        used.insert(id);
                    }
                }
                if let Some(body) = &doc.script
                    && script.replace(body.clone()).is_some()
                {
                    return Err(invalid(path, 1, "multiple reviewed fences"));
                }
            }
        }
        docs.insert(path.clone(), doc);
    }
    if lean {
        markdown::validate(&root, &docs)?;
        if commands.keys().any(|k| !used.contains(k.as_str())) {
            return Err(invalid(
                &root.join("permissions.toml"),
                1,
                "unused command declaration",
            ));
        }
        for marker in [
            "[relayed by manager <name> on the operator's order]",
            "## Scope",
            "## Plan",
            "## Validation",
            "**Security Lens:**",
            "Independent review:",
            "<!-- payload -->",
        ] {
            if !instructions.contains(marker) {
                return Err(invalid(
                    &root.join("src/skills"),
                    1,
                    &format!("missing {marker}"),
                ));
            }
        }
    }
    if stages.contains(&"render") {
        crate::config::bots::load(&crate::config::home()?, &root)?;
        render::run(&root, true)?;
        if lean {
            parity::check(&root, &docs)?
        }
    }
    if stages.contains(&"fence") && (lean || mutations) {
        let body =
            script.ok_or_else(|| invalid(&root.join("src/skills"), 1, "missing reviewed fence"))?;
        mutate::run(&body, mutations)?;
    }
    Ok(if mutations {
        "intact passed, caught backup, push and escape".into()
    } else {
        format!("{} files checked", files.len())
    })
}

#[test]
fn byte_limits_include_exact_boundary() {
    for (file, cap) in [
        ("global.md", 5500),
        ("plots/a.md", 6000),
        ("role.md", 2000),
        ("SKILL.md", 3500),
        ("bot.md", 3000),
        ("bots/lead.md", 1000),
    ] {
        let body = "é".repeat(cap / 2);
        let path = Path::new(file);
        budget(path, &body, &toml::Table::new()).unwrap();
        assert!(
            budget(path, &(body + "x"), &toml::Table::new())
                .unwrap_err()
                .to_string()
                .contains("byte budget")
        );
    }
}
