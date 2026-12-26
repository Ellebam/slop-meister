use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["render"],
    flags: &[
        ("check", 0),
        ("overlay", 1),
        ("revision", 1),
        ("rollback", 0),
    ],
}];

use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

type Tree = BTreeMap<PathBuf, (Vec<u8>, u32)>;

fn read_tree(root: &Path, path: &Path, files: &mut Tree) -> io::Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            read_tree(root, &path, files)?;
        } else if kind.is_file() {
            files.insert(
                path.strip_prefix(root).unwrap().to_owned(),
                (
                    fs::read(&path)?,
                    entry.metadata()?.permissions().mode() & 0o755,
                ),
            );
        } else {
            return Err(io::Error::other(format!(
                "{}: unsafe entry",
                path.display()
            )));
        }
    }
    Ok(())
}

// A private checkout can mask group and world reads. Keep checking executable bits.
fn difference<'a>(files: &'a Tree, actual: &'a Tree) -> Option<&'a PathBuf> {
    files
        .keys()
        .chain(actual.keys())
        .find(|p| match (files.get(*p), actual.get(*p)) {
            (Some((a, mode)), Some((b, other))) => a != b || (mode ^ other) & !0o044 != 0,
            _ => true,
        })
}

pub fn run(root: &Path, check: bool) -> io::Result<String> {
    let files = workspace::staged(root)?;
    let dest = root.join("dist");
    let mut actual = Tree::new();
    if dest.is_symlink() {
        return Err(io::Error::other("dist: refusing symlink"));
    }
    if dest.try_exists()? {
        read_tree(&dest, &dest, &mut actual)?;
    }
    let Some(path) = difference(&files, &actual) else {
        return Ok("dist/ is up to date".into());
    };
    if check {
        return Err(io::Error::other(format!(
            "dist/{} is stale",
            path.display()
        )));
    }
    if !actual.is_empty()
        && !actual
            .get(Path::new("manifest.tsv"))
            .is_some_and(|(bytes, _)| bytes.starts_with(b"kind\tname\tplot\n"))
    {
        return Err(io::Error::other(
            "dist: refusing to replace unmanaged directory",
        ));
    }
    let stage = tempfile::tempdir_in(root)?;
    let next = stage.path().join("new");
    fs::create_dir(&next)?;
    for (name, (bytes, mode)) in &files {
        let target = next.join(name);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(*mode)
            .open(&target)?
            .write_all(bytes)?;
    }
    let old = stage.path().join("old");
    if dest.try_exists()? {
        fs::rename(&dest, &old)?;
    }
    if let Err(error) = fs::rename(next, &dest) {
        if old.exists() && fs::rename(&old, &dest).is_err() {
            return Err(io::Error::other(format!(
                "restore dist from {}/old",
                stage.keep().display()
            )));
        }
        return Err(error);
    }
    Ok(format!("rendered {} files", files.len()))
}

pub(crate) mod bots;
mod sources;
pub(crate) mod stored;
use slop_policy::api::Client;

type Destination = (&'static str, &'static str, &'static str);
const CLIENTS: &[Destination] = &[
    ("claude", "CLAUDE.md", "Claude Code"),
    ("codex", "AGENTS.md", "Codex"),
    ("agy", "AGENTS.md", "agy"),
    ("opencode", "AGENTS.md", "OpenCode"),
];

pub(crate) fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn optional_text(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}
pub(crate) fn table(path: &Path) -> io::Result<toml::Table> {
    toml::from_str(&fs::read_to_string(path)?)
        .map_err(|_| io::Error::other(format!("{}: invalid TOML", path.display())))
}

struct Output {
    files: Tree,
    manifest: String,
    clients: &'static [Destination],
}
impl Output {
    fn add(&mut self, path: &str, data: impl Into<Vec<u8>>) -> io::Result<()> {
        if self
            .files
            .insert(path.into(), (data.into(), 0o644))
            .is_some()
        {
            return Err(io::Error::other(format!("duplicate output {path}")));
        }
        Ok(())
    }
    fn record(&mut self, kind: &str, name: &str, plot: &str) {
        self.manifest.push_str(&format!("{kind}\t{name}\t{plot}\n"));
    }
}

fn build(root: &Path, policy: impl Fn(Client, &str) -> io::Result<Vec<u8>>) -> io::Result<Tree> {
    let plots = root.join("plots");
    let lean = root.join("models.toml").is_file()
        || root.join("permissions.toml").is_file()
        || !root.join("src/permissions.toml").is_file();
    let mut out = Output {
        files: Tree::new(),
        manifest: "kind\tname\tplot\n".into(),
        clients: if lean { CLIENTS } else { &CLIENTS[..2] },
    };
    for src in [&plots, &root.join("src")] {
        if src.is_symlink() {
            return Err(io::Error::other("source symlink"));
        }
        if src.try_exists()? {
            check_sources(src)?;
        }
    }
    sources::skills(root, None, lean, &mut out)?;
    let mut declarations = BTreeMap::new();
    for name in sources::dirs(&plots)? {
        let file = plots.join(&name).join("plot.toml");
        if !file.is_file() {
            continue;
        }
        let spec = table(&file)?;
        let mut text = sources::compose(&plots, &name, 0)?;
        if lean {
            let id = spec
                .get("plot")
                .and_then(|v| v.get("name"))
                .and_then(|v| v.as_str())
                .filter(|s| *s == name)
                .ok_or_else(|| {
                    io::Error::other(format!("{}: invalid planet name", file.display()))
                })?;
            let models = table(&root.join("models.toml"))?;
            let permissions = table(&root.join("permissions.toml"))?;
            let tier = models
                .get("model")
                .and_then(|t| t.get("tier"))
                .and_then(|s| s.as_str())
                .filter(|s| safe_name(s))
                .ok_or_else(|| io::Error::other("models.toml: invalid tier"))?;
            let shipping = permissions
                .get("repository")
                .and_then(|t| t.get("shipping"))
                .and_then(|s| s.as_str())
                .filter(|s| matches!(*s, "deny" | "allow"))
                .ok_or_else(|| io::Error::other("permissions.toml: invalid shipping"))?;
            text.push_str(&format!(
                "\nPlot {id}. Model tier {tier}. Shipping {shipping}.\n"
            ));
        }
        if spec
            .get("plot")
            .and_then(|v| v.get("open-points"))
            .is_none()
        {
            for &(tool, _, label) in out.clients {
                out.add(
                    &format!("{tool}/plots/{name}.md"),
                    text.replace("{{TOOL}}", label),
                )?;
            }
            out.record("plot", &name, &name);
            sources::skills(root, Some(&name), lean, &mut out)?;
        }
        declarations.insert(name, spec);
    }
    let text = fs::read_to_string(plots.join("home/global.md"))?;
    // agy reads the Codex plots and skills, but its global rules from its own file.
    let global = if lean { CLIENTS } else { &CLIENTS[..3] };
    for &(tool, filename, label) in global {
        out.add(
            &format!("{tool}/{filename}"),
            text.replace("{{TOOL}}", label),
        )?;
        out.record("home", filename, "home");
    }
    let config = plots.join("home/codex/config.toml.tmpl");
    if config.is_file() {
        if table(&config)?.contains_key("reasoning_effort") {
            return Err(io::Error::other(
                "replace reasoning_effort with model_reasoning_effort",
            ));
        }
        out.add("codex/config.toml", fs::read(config)?)?;
        out.record("home", "config.toml", "home");
    }
    if root.join("src/claude/settings.json").is_file() {
        let source = fs::read_to_string(root.join("src/permissions.toml"))?;
        for (c, path, kind, name, scope) in [
            (
                Client::Codex,
                "codex/rules/permissions.rules",
                "rules",
                "permissions.rules",
                "all",
            ),
            (
                Client::OpenCode,
                "opencode/permission.json",
                "rules",
                "permission.json",
                "all",
            ),
            (
                Client::Agy,
                "agy/settings.json",
                "rules",
                "agy-settings.json",
                "all",
            ),
            (
                Client::Claude,
                "claude/settings.json",
                "settings",
                "settings.json",
                "code",
            ),
        ] {
            out.add(path, policy(c, &source)?)?;
            out.record(kind, name, scope);
        }
    }
    bots::render(&plots, &declarations, &mut out)?;
    out.files
        .insert("manifest.tsv".into(), (out.manifest.into_bytes(), 0o644));
    Ok(out.files)
}

fn check_sources(path: &Path) -> io::Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            check_sources(&entry.path())?
        } else if !kind.is_file() {
            return Err(io::Error::other(format!(
                "{}: unsafe source",
                entry.path().display()
            )));
        }
    }
    Ok(())
}

#[test]
fn public_render_matches_installed_assets_and_carries_operator_guards() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let actual = workspace::staged(&source).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let expected = crate::render::test_dist(scratch.path());
    let mut files = Tree::new();
    read_tree(&expected, &expected, &mut files).unwrap();
    assert_eq!(difference(&files, &actual), None);
    for name in ["claude/CLAUDE.md", "codex/AGENTS.md"] {
        let text = std::str::from_utf8(&actual[Path::new(name)].0).unwrap();
        for rule in [
            "An operator order beats every text rule",
            "[relayed by manager <name> on the operator's order]",
            "need an order that starts with `override:` or `plow:`, given after you named the risk once",
            "No order opens a code gate",
            "Never work around it",
            "start it once more at once",
            "These actions need an operator order that names action and target",
            "Silence is never consent",
            "ikarus cellar status --porcelain -- <vault-relative path>",
        ] {
            assert!(text.contains(rule), "{name}: {rule}");
        }
    }
    for name in ["lead", "dispatcher"] {
        let file = format!("orca/bots/{name}/SOUL.md");
        let text = std::str::from_utf8(&actual[Path::new(&file)].0).unwrap();
        assert!(text.contains("Apply global Operator orders and Real-world changes"));
        assert!(text.contains("never use or release tier two"));
    }
}

#[test]
fn refuses_unmanaged_output() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir_all(root.join("plots/home")).unwrap();
    fs::write(root.join("plots/home/global.md"), "global").unwrap();
    fs::create_dir(root.join("dist")).unwrap();
    fs::write(root.join("dist/sentinel"), "mine").unwrap();
    assert!(
        run(root, false)
            .unwrap_err()
            .to_string()
            .contains("unmanaged directory")
    );
    assert_eq!(fs::read(root.join("dist/sentinel")).unwrap(), b"mine");
}

#[cfg(test)]
pub(crate) fn test_dist(root: &Path) -> PathBuf {
    workspace::unpack(root).unwrap();
    fs::write(root.join("Cargo.toml"), "").unwrap();
    run(root, false).unwrap();
    assert_eq!(run(root, true).unwrap(), "dist/ is up to date");
    root.join("dist")
}

pub(crate) mod overlay;
pub(crate) mod workspace;
