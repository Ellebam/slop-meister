use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["plots", "list"],
        flags: &[],
    },
    Command {
        path: &["plots", "show"],
        flags: &[("tasks", 0), ("commit", 0), ("shipping", 0), ("slots", 0)],
    },
    Command {
        path: &["plots", "declare"],
        flags: &[],
    },
];

mod validate;
use clap::ArgMatches;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use toml::{Table, Value};
use validate::validate;
pub(crate) use validate::{acceptance, name};

pub(crate) fn root() -> PathBuf {
    let local = Path::new("plots");
    if local
        .symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        && Path::new("assets")
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir())
        && Path::new("assets/plots").is_dir()
    {
        return selected_root("assets/plots");
    }
    selected_root("plots")
}

pub(crate) fn inspection_root(render: crate::api::Renderer) -> Result<PathBuf, String> {
    let source = root();
    if std::env::var_os("PLOT_DECLARATIONS").is_some_and(|p| !p.is_empty())
        || !source
            .symlink_metadata()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        return Ok(source);
    }

    // Only the installed renderer may resolve a linked overlay and merge shipped plots.
    let paths = crate::workspace::home()?;
    let pin = crate::launch::pin::Pin::select(None)
        .map_err(|e| format!("cannot inspect installed planets: {e}"))?;
    render(&paths, &pin.release)
        .map(|dist| dist.join("plots"))
        .map_err(|e| {
            let path = paths.overlay().join("plots");
            let retry = if e.kind() == io::ErrorKind::WouldBlock {
                ", retry after render"
            } else {
                ""
            };
            format!(
                "{}: cannot render installed planets: {e}{retry}",
                safe(&path.to_string_lossy())
            )
        })
}

fn selected_root(default: &str) -> PathBuf {
    std::env::var_os("PLOT_DECLARATIONS")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(default))
}

fn safe(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            match c {
                '\n' => "\\n".to_string(),
                '\r' => "\\r".into(),
                '\t' => "\\t".into(),
                '\\' => "\\\\".into(),
                ' '..='~' => c.to_string(),
                c if (c as u32) < 256 => format!("\\x{:02x}", c as u32),
                c if (c as u32) < 65536 => format!("\\u{:04x}", c as u32),
                c => format!("\\U{:08x}", c as u32),
            }
            .chars()
            .collect::<Vec<_>>()
        })
        .collect()
}

pub(crate) fn load(root: &Path) -> Result<BTreeMap<String, Table>, String> {
    let source = safe(&root.to_string_lossy());
    let invalid = |reason: &str| {
        format!("{source}: <document>.<path>: expected a regular declaration directory ({reason})")
    };
    match root.symlink_metadata() {
        Ok(m) if m.is_symlink() => return Err(invalid("symlink")),
        Ok(m) if !m.is_dir() => return Err(invalid("not a directory")),
        Err(e) => return Err(invalid(&e.to_string())),
        _ => (),
    }
    let mut plots = BTreeMap::new();
    let mut dirs = fs::read_dir(root)
        .map_err(|e| invalid(&e.to_string()))?
        .map(|e| e.map(|d| d.path()))
        .collect::<io::Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;
    dirs.sort();
    for dir in dirs {
        let path = dir.join("plot.toml");
        let p = safe(&path.to_string_lossy());
        if dir.is_symlink() {
            return Err(format!(
                "{p}: <document>.<path>: symlinks are not allowed in planet sources"
            ));
        }
        if !dir.is_dir() {
            continue;
        }
        let key = dir
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid planet name")?;
        if path.is_symlink() {
            return Err(format!(
                "{p}: <document>.<path>: symlinks are not allowed in declaration sources"
            ));
        }
        let data = if path.try_exists().map_err(|e| e.to_string())? {
            if !name(key) {
                return Err(format!(
                    "{p}: <document>.<name>: planet name must match [a-z0-9][a-z0-9-]*"
                ));
            }
            if !path.is_file() {
                return Err(format!(
                    "{p}: <document>.<path>: expected a regular plot.toml file"
                ));
            }
            if dir.join("plot.md").symlink_metadata().is_ok() {
                return Err(format!(
                    "{p}: <document>.<path>: a planet cannot carry both plot.md and plot.toml"
                ));
            }
            let text = fs::read_to_string(&path)
                .map_err(|_| format!("{p}: <document>.<syntax>: cannot read UTF-8 TOML"))?;
            let data = toml::from_str::<Table>(&text).map_err(|e| {
                let offset = e.span().map_or(text.len(), |s| s.start);
                let before = &text[..offset];
                let location = if offset == text.len() {
                    "end of document".into()
                } else {
                    format!(
                        "line {}, column {}",
                        before.matches('\n').count() + 1,
                        before.rsplit('\n').next().unwrap().chars().count() + 1
                    )
                };
                format!("{p}: <document>.<syntax>: invalid TOML (at {location})")
            })?;
            validate(&data).map_err(|e| format!("{p}: {}", safe(&e)))?;
            data
        } else {
            Table::new()
        };
        plots.insert(key.to_string(), data);
    }
    Ok(plots)
}

pub(crate) fn get(key: &str) -> Result<Table, String> {
    if !name(key) {
        return Err("invalid planet name".into());
    }
    lookup(&root(), key)
}

fn lookup(root: &Path, key: &str) -> Result<Table, String> {
    load(root)?.remove(key).filter(|t| t.contains_key("target")).ok_or_else(|| {
        format!("{}/{key}/plot.toml: target: no launchable planet declared; use ikarus plots declare <name>", safe(&root.to_string_lossy()))
    })
}

fn describe(data: &Table, opt: &str) -> String {
    let Some(t) = data.get("target") else {
        return "template\t-\t-".into();
    };
    let repo = t.get("repository");
    let field = |k: &str| repo.and_then(|r| r.get(k)).and_then(Value::as_str);
    let kind = if repo.is_some() { "inject" } else { "-" };
    let tasks = t["tasks"].as_str().unwrap();
    let commit = field("commit").unwrap_or("-");
    match opt {
        "tasks" => tasks.into(),
        "commit" => commit.into(),
        "shipping" => field("shipping").unwrap_or("deny").into(),
        "list" => format!("{kind}\t{tasks}\t{commit}"),
        "slots" => {
            let slots = &data["slots"];
            if slots.get("none").is_some() {
                return "none\t-\t-".into();
            }
            let mut rows: Vec<_> = slots["ports"]
                .as_table()
                .unwrap()
                .iter()
                .map(|(k, v)| format!("port\t{k}\t{v}"))
                .collect();
            if let Some(compose) = slots.get("compose") {
                rows.push(format!("compose\t-\t{}", compose.as_str().unwrap()));
            }
            if let Some(setup) = slots.get("setup") {
                let args = setup
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| serde_json::to_string(s).unwrap())
                    .collect::<Vec<_>>()
                    .join(", ");
                rows.push(format!("setup\t-\t[{args}]"));
            }
            rows.push(format!(
                "slots\tmax\t{}",
                slots.get("max").and_then(Value::as_integer).unwrap_or(6)
            ));
            rows.join("\n")
        }
        _ => kind.into(),
    }
}

fn declare(root: &Path, key: &str, json: bool) -> Result<String, String> {
    use rustix::fs::{Mode, OFlags, mkdirat, open, openat};
    let path = root.join(key).join("plot.toml");
    let p = safe(&path.to_string_lossy());
    if load(root)?.get(key).is_some_and(|t| !t.is_empty()) {
        return Ok(format!("planet '{key}' is already declared, nothing to do"));
    }
    if path.with_extension("md").symlink_metadata().is_ok() {
        return Err(format!(
            "{p}: <document>.<path>: cannot turn an existing plot.md base into a declaration"
        ));
    }
    let ask = |prompt: &str| -> Result<String, String> {
        let mut out: Box<dyn Write> = if json {
            Box::new(io::stderr())
        } else {
            Box::new(io::stdout())
        };
        write!(out, "{prompt}")
            .and_then(|_| out.flush())
            .map_err(|e| e.to_string())?;
        let mut line = String::new();
        if io::stdin()
            .read_line(&mut line)
            .map_err(|e| e.to_string())?
            == 0
        {
            return Err(format!(
                "{p}: <document>.<confirmation>: input ended, nothing declared"
            ));
        }
        Ok(line.trim_end_matches(['\n', '\r']).to_owned())
    };
    let tasks = ask("Task source (github, vault, manual): ")?;
    let (base, extra) = match ask("Does this planet have a repository? (yes/no): ")?.as_str() {
        "no" => ("freeform", String::new()),
        "yes" => {
            let commit = ask("Agent commit permission (allow, deny): ")?;
            if !matches!(commit.as_str(), "allow" | "deny") {
                return Err(format!(
                    "{p}: target.repository.commit: required string, expected allow, deny"
                ));
            }
            (
                "inject",
                format!("\n[target.repository]\ncommit = \"{commit}\"\n\n[slots]\nnone = true\n"),
            )
        }
        _ => {
            return Err(format!(
                "{p}: target.repository: required string, expected yes, no"
            ));
        }
    };
    if !matches!(tasks.as_str(), "vault" | "github" | "manual") {
        return Err(format!(
            "{p}: target.tasks: required string, expected github, vault, manual"
        ));
    }
    let text = format!("[plot]\nbase = \"{base}\"\n\n[target]\ntasks = \"{tasks}\"\n{extra}");
    if ask(&format!(
        "\nDeclaration for {p}:\n{text}Write this declaration? (yes/no): "
    ))? != "yes"
    {
        return Err(format!(
            "{p}: <document>.<confirmation>: not confirmed, nothing declared"
        ));
    }
    load(root)?;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let parent = open(root, flags, Mode::empty()).map_err(|e| e.to_string())?;
    if let Err(e) = mkdirat(&parent, key, Mode::from_raw_mode(0o755))
        && e != rustix::io::Errno::EXIST
    {
        return Err(e.to_string());
    }
    let dir = openat(parent, key, flags, Mode::empty()).map_err(|e| e.to_string())?;
    if !matches!(
        rustix::fs::statat(&dir, "plot.md", rustix::fs::AtFlags::SYMLINK_NOFOLLOW),
        Err(rustix::io::Errno::NOENT)
    ) {
        return Err(format!(
            "{p}: <document>.<path>: plot.md appeared, nothing declared"
        ));
    }
    let fd = openat(
        dir,
        "plot.toml",
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW,
        Mode::from_raw_mode(0o644),
    )
    .map_err(|e| e.to_string())?;
    fs::File::from(fd)
        .write_all(text.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(format!("\ndeclared: {key}"))
}

pub(crate) fn run(
    command: &str,
    args: &[&str],
    m: &ArgMatches,
    render: crate::api::Renderer,
) -> Result<String, String> {
    let root = root();
    match (command, args) {
        ("list", []) => Ok(load(&inspection_root(render)?)?
            .into_iter()
            .filter(|(k, _)| !k.starts_with('.'))
            .map(|(k, t)| format!("{k}\t{}", describe(&t, "list")))
            .collect::<Vec<_>>()
            .join("\n")),
        (_, [key]) if !name(key) => Err(format!(
            "{}/{}/plot.toml: <document>.<name>: planet name must match [a-z0-9][a-z0-9-]*",
            root.display(),
            safe(key)
        )),
        ("declare", [key]) => {
            let root = selected_root("plots");
            declare(&root, key, m.get_flag("json")).map_err(|e| {
                if root.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
                    let dir = crate::workspace::home().map_or_else(|_| "~/.config/ikarus".into(), |p| p.config_shown());
                    format!("{e}\nFor your own project run: (umask 077; mkdir -p {dir}/overlay/plots) && cd {dir}/overlay && ikarus plots declare {}", safe(key))
                } else {
                    e
                }
            })
        }
        ("show", [key]) => {
            let mut opts = ["tasks", "commit", "shipping", "slots"]
                .into_iter()
                .filter(|s| m.get_flag(s));
            let opt = opts.next().unwrap_or("");
            if opts.next().is_some() {
                return Err("select only one planet query".into());
            }
            let root = inspection_root(render)?;
            let t = lookup(&root, key)?;
            if opt == "slots" && !t.contains_key("slots") {
                return Err(format!(
                    "{}/{key}/plot.toml: slots: requires target.repository",
                    root.display()
                ));
            }
            Ok(describe(&t, opt))
        }
        _ => Err("expected plots list, show <name> or declare <name>".into()),
    }
}
