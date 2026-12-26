use super::*;
use crate::config::bots::{self as manifest, Manifest};
use regex::Regex;
use sha2::{Digest as _, Sha256};
use slop_core::api::{lock::Lock, paths::Paths, release::Digest};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::sync::LazyLock;
use std::time::Duration;

const PUBLIC: &[(&str, &[u8], u32)] = include!(concat!(env!("OUT_DIR"), "/public.rs"));

/// The folder of each shared skill by its older name, which its `name:` line keeps.
pub(crate) fn former() -> &'static BTreeMap<&'static str, &'static str> {
    static FORMER: LazyLock<BTreeMap<&str, &str>> = LazyLock::new(|| {
        let skill = |(name, bytes, _): &(&'static str, &'static [u8], u32)| {
            let folder = name
                .strip_prefix("src/skills/")?
                .strip_suffix("/SKILL.md")?;
            let old = sources::field(std::str::from_utf8(bytes).ok()?, "name")?;
            (old != folder).then_some((old, folder))
        };
        PUBLIC.iter().filter_map(skill).collect()
    });
    &FORMER
}

/// The folder of a skill, which its older name also finds.
pub(crate) fn folder(id: &str) -> &str {
    former().get(id).copied().unwrap_or(id)
}

/// The older name of the shared skill in this folder.
pub(crate) fn old_name(folder: &str) -> Option<&'static str> {
    let mut all = former().iter();
    all.find_map(|(old, new)| (*new == folder).then_some(*old))
}

pub(crate) fn twice(first: &str, second: &str) -> io::Error {
    io::Error::other(format!(
        "{first} and {second} are two names of one skill, keep one folder"
    ))
}

/// Leads the links of a private text to the present folders.
pub(crate) fn relink(text: &str, skill: bool) -> String {
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        let old: Vec<_> = former().keys().map(|v| regex::escape(v)).collect();
        // Another folder or a web address before `skills/` or `../` is not a skill of this program.
        let root = r"(?:(?:\.\.?|~|\.claude|\.agents|src|assets)/)*skills/|\.\./";
        let start = r#"^|[\s(<\[`"']"#;
        Regex::new(&format!(r"({start})({root})({})/", old.join("|"))).unwrap()
    });
    LINK.replace_all(text, |c: &regex::Captures| {
        // Outside a skill, `../` leads to a folder of the project.
        if skill || &c[2] != "../" {
            format!("{}{}{}/", &c[1], &c[2], folder(&c[3]))
        } else {
            c[0].to_owned()
        }
    })
    .into_owned()
}

/// Keeps the older name in the header, so that both words still reach a private version.
fn keep_name(text: &str, old: &str) -> String {
    let Some((header, body)) = text
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
    else {
        return text.into();
    };
    let rest = header.lines().filter(|l| !l.starts_with("name:"));
    let header: Vec<_> = std::iter::once(format!("name: {old}"))
        .chain(rest.map(str::to_owned))
        .collect();
    format!("---\n{}\n---\n{body}", header.join("\n"))
}

/// Moves private skills from their older folder names to the present ones.
fn modern(files: Tree) -> io::Result<Tree> {
    let at = |path: &Path| {
        let parts: Vec<_> = path.iter().filter_map(|c| c.to_str()).collect();
        match parts[..] {
            ["src", "skills", _, _, ..] => Some(2),
            ["plots", _, "skills", _, _, ..] => Some(3),
            _ => None,
        }
    };
    let part = |path: &Path, i: usize| {
        path.iter()
            .nth(i)
            .and_then(|c| c.to_str())
            .map(String::from)
    };
    let mut out = Tree::new();
    let mut seen = BTreeMap::new();
    for (path, (mut bytes, mode)) in files {
        let mut target = path.clone();
        if let Some((i, id)) = at(&path).and_then(|i| Some((i, part(&path, i)?))) {
            let parent: PathBuf = path.iter().take(i).collect();
            target = parent
                .join(folder(&id))
                .join(path.iter().skip(i + 1).collect::<PathBuf>());
            let first = seen
                .entry(parent.join(folder(&id)))
                .or_insert_with(|| id.clone());
            if *first != id {
                return Err(twice(first, &id));
            }
            if target.iter().skip(i + 1).eq(["SKILL.md"])
                && let Some(old) = old_name(folder(&id))
                && let Ok(text) = std::str::from_utf8(&bytes)
            {
                bytes = keep_name(text, old).into_bytes();
            }
        }
        if path.extension().is_some_and(|e| e == "md")
            && let Ok(text) = std::str::from_utf8(&bytes)
        {
            bytes = relink(text, at(&path).is_some()).into_bytes();
        }
        out.insert(target, (bytes, mode));
    }
    Ok(out)
}

fn write(root: &Path, name: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap())?;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(mode)
        .open(path)?;
    file.write_all(bytes)?;
    file.set_permissions(fs::Permissions::from_mode(mode))
}

pub(super) fn private(dir: &Path) -> io::Result<()> {
    let m = dir.symlink_metadata()?;
    if !m.is_dir() || m.uid() != rustix::process::getuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(io::Error::other("unsafe distribution directory"));
    }
    Ok(())
}

fn inputs(paths: &Paths, overlay: &Path) -> io::Result<Tree> {
    let mut inputs = Tree::new();
    for name in ["plots", "skills"] {
        let dir = overlay.join(name);
        crate::install::parents(&dir, false)?;
        if dir.try_exists()? {
            let mut rows = Tree::new();
            read_tree(&dir, &dir, &mut rows)?;
            let prefix = Path::new(if name == "plots" {
                "plots"
            } else {
                "src/skills"
            });
            for (file, data) in rows {
                inputs.insert(prefix.join(file), data);
            }
        }
    }
    for (name, target) in [
        ("permissions.toml", "src/permissions.toml"),
        ("config.toml", "config.toml"),
        ("spine.toml", "spine.toml"),
    ] {
        for parent in [overlay, &paths.config()] {
            let path = parent.join(name);
            if path.is_symlink() {
                return Err(io::Error::other("unsafe workspace setting"));
            }
            if path.try_exists()? {
                let m = path.symlink_metadata()?;
                if !m.is_file()
                    || m.len() > 1024 * 1024
                    || m.uid() != rustix::process::getuid().as_raw()
                    || m.mode() & 0o022 != 0
                {
                    return Err(io::Error::other("unsafe workspace settings"));
                }
                let key = if parent == overlay {
                    target.to_string()
                } else {
                    format!("host/{name}")
                };
                inputs.insert(key.into(), (fs::read(path)?, 0o600));
            }
        }
    }
    modern(inputs)
}

fn render(root: &Path, manifest: Option<&Manifest>) -> io::Result<Tree> {
    let mut files = build(root, |client, source| {
        slop_policy::api::render(client, source)
            .map_err(|_| io::Error::other("invalid permission source"))
    })?;
    if let Some(m) = manifest {
        for &(tool, name, label) in CLIENTS {
            let path = Path::new(tool).join(name);
            if let Some((bytes, _)) = files.get_mut(&path) {
                *bytes = m.rules.replace("{{TOOL}}", label).into_bytes();
            }
        }
        // A manifest bot replaces the shipped job of the same name, ignoring case,
        // so `Lead` and `lead` never both land on a case-insensitive filesystem.
        files.retain(|path, _| {
            let shipped = path
                .strip_prefix("orca/bots")
                .ok()
                .and_then(|p| p.iter().next());
            !shipped.is_some_and(|name| {
                m.bots
                    .iter()
                    .any(|bot| name.eq_ignore_ascii_case(bot.name.get_ref()))
            })
        });
        for bot in &m.bots {
            let path = Path::new("orca/bots")
                .join(bot.name.get_ref())
                .join("SOUL.md");
            files.insert(path, (bot.soul.as_bytes().to_vec(), 0o600));
        }
    }
    Ok(files)
}

fn stage_inputs(root: &Path, files: &Tree) -> io::Result<()> {
    for (name, (bytes, mode)) in files {
        if name.starts_with("src") || name.starts_with("plots") {
            write(root, name, bytes, *mode)?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn unpack(root: &Path) -> io::Result<()> {
    for &(name, bytes, mode) in PUBLIC {
        write(root, Path::new(name), bytes, mode)?;
    }
    Ok(())
}

pub(crate) fn public(root: &Path) -> bool {
    root.join("assets/permissions.toml").is_file()
        && !root.join("models.toml").is_file()
        && !root.join("permissions.toml").is_file()
}

pub(crate) fn source(root: &Path, name: &Path) -> PathBuf {
    if public(root) {
        let assets = root.join("assets");
        if let Ok(path) = name.strip_prefix("plots/home") {
            return assets.join("home").join(path);
        }
        return assets.join(name.strip_prefix("src").unwrap_or(name));
    }
    root.join(name)
}

pub(crate) fn staged(root: &Path) -> io::Result<Tree> {
    let root = root.canonicalize()?;
    // Only the private stage below may read host overlays.
    if public(&root) {
        let stage = tempfile::tempdir()?;
        for name in ["src/skills", "plots", "plots/home"] {
            let dir = source(&root, Path::new(name));
            crate::install::parents(&dir, false)?;
            let mut rows = Tree::new();
            read_tree(&dir, &dir, &mut rows)?;
            for (file, (bytes, mode)) in rows {
                write(stage.path(), &Path::new(name).join(file), &bytes, mode)?;
            }
        }
        for name in ["src/permissions.toml", "src/claude/settings.json"] {
            let file = source(&root, Path::new(name));
            crate::install::parents(file.parent().unwrap(), false)?;
            write(
                stage.path(),
                Path::new(name),
                &crate::quality::read(&file, false)?,
                0o600,
            )?;
        }
        return render(stage.path(), None);
    }
    if !root.join("src/permissions.toml").try_exists()? {
        return render(&root, None);
    }
    for ancestor in root.ancestors() {
        if ancestor.join(".git").try_exists()? || ancestor.join("Cargo.toml").try_exists()? {
            return render(&root, None);
        }
    }
    let paths = Paths::new(&crate::config::home()?)?;
    let overlay = paths.overlay_root()?;
    if !overlay.try_exists()? {
        return render(&root, None);
    }
    private(&root)?;
    let mut files = Tree::new();
    for name in ["src", "plots"] {
        let dir = root.join(name);
        if dir.try_exists()? {
            crate::install::parents(&dir, false)?;
            read_tree(&root, &dir, &mut files)?;
        }
    }
    files.extend(inputs(&paths, &overlay)?);
    let stage = tempfile::tempdir_in(&root)?;
    stage_inputs(stage.path(), &files)?;
    let bots = manifest::load_at(&overlay, &root, true)?;
    render(stage.path(), bots.as_ref())
}

pub(crate) fn produce(paths: &Paths, release: &Digest) -> io::Result<PathBuf> {
    produce_at(paths, release, &paths.overlay_root()?, false).map(|(dist, _)| dist)
}

pub(crate) fn produce_with_manifest(
    paths: &Paths,
    release: &Digest,
) -> io::Result<(PathBuf, Option<Manifest>)> {
    produce_at(paths, release, &paths.overlay_root()?, true)
}

pub(super) fn produce_at(
    paths: &Paths,
    release: &Digest,
    overlay: &Path,
    skills: bool,
) -> io::Result<(PathBuf, Option<Manifest>)> {
    let inputs = inputs(paths, overlay)?;
    let base = paths.data().join("dist");
    crate::install::parents(&base, true)?;
    private(&base)?;
    let stage = tempfile::tempdir_in(&base)?;
    let root = stage.path();
    let public = || -> io::Result<()> {
        for &(name, bytes, mode) in PUBLIC {
            if !inputs.contains_key(Path::new(name)) {
                write(root, Path::new(name), bytes, mode)?;
            }
        }
        Ok(())
    };
    // A manifest can refer to shipped templates as well as private jobs.
    let bots = if manifest::path(overlay)?.try_exists()? {
        public()?;
        manifest::load_at(overlay, root, skills)?
    } else {
        None
    };
    let mut hash = Sha256::new();
    hash.update(release.as_str());
    if let Some(m) = &bots {
        hash.update(Sha256::digest(crate::quality::read(&m.path, false)?));
        hash.update(Sha256::digest(&m.rules));
        for bot in &m.bots {
            hash.update(Sha256::digest(&bot.soul));
        }
    }
    for (path, (bytes, mode)) in &inputs {
        let path = path.as_os_str().as_encoded_bytes();
        hash.update((path.len() as u64).to_le_bytes());
        hash.update(path);
        hash.update(mode.to_le_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let target = base.join(hex(&hash.finalize()));
    let lock = base.join("render.lock");
    // Launches that start together share this lock for one short render each.
    let _guard = Lock::within(Duration::from_secs(10), || Lock::acquire(&lock)).map_err(|e| {
        if e.kind() == io::ErrorKind::WouldBlock {
            io::Error::new(e.kind(), "render.lock still held after 10s")
        } else {
            e
        }
    })?;
    if target.try_exists()? {
        private(&target)?;
        let mut tree = Tree::new();
        read_tree(&target, &target, &mut tree)?;
        let saved = tree
            .remove(Path::new(".digest"))
            .ok_or_else(|| io::Error::other("missing distribution checksum"))?;
        if checksum(&tree) != saved.0 {
            return Err(io::Error::other("changed distribution"));
        }
        return Ok((target, bots));
    }
    if bots.is_none() {
        public()?;
    }
    stage_inputs(root, &inputs)?;
    let mut rendered = render(root, bots.as_ref())?;
    rendered.insert(
        "permissions.toml".into(),
        (fs::read(root.join("src/permissions.toml"))?, 0o600),
    );
    for hook in ["bot-housekeeping-hook.sh", "notes-after-compaction.sh"] {
        let path = Path::new("plots/home/claude").join(hook);
        rendered.insert(path.clone(), (fs::read(root.join(path))?, 0o600));
    }
    let plots = root.join("plots");
    for name in sources::dirs(&plots)? {
        let file = Path::new("plots").join(name).join("plot.toml");
        if root.join(&file).is_file() {
            rendered.insert(file.clone(), (fs::read(root.join(file))?, 0o600));
        }
    }
    let next = root.join("new");
    fs::DirBuilder::new().mode(0o700).create(&next)?;
    for (name, (bytes, mode)) in &rendered {
        write(&next, name, bytes, *mode)?;
    }
    write(&next, Path::new(".digest"), &checksum(&rendered), 0o600)?;
    fs::rename(next, &target)?;
    Ok((target, bots))
}

pub(super) fn checksum(tree: &Tree) -> Vec<u8> {
    let mut hash = Sha256::new();
    for (path, (bytes, mode)) in tree {
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(mode.to_le_bytes());
        hash.update(Sha256::digest(bytes));
    }
    hash.finalize().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_private_skill_and_its_links_take_the_present_names() {
        let link = "[a](../harvest/x) [b](skills/harvest/SKILL.md)";
        let other = "docs/skills/harvest/a.md https://example.test/skills/harvest/?a=../harvest/";
        let head = "---\nname: other\n---\n";
        let rows = [
            ("src/skills/harvest/SKILL.md", head),
            ("src/skills/harvest/sub/SKILL.md", head),
            ("src/skills/harvest/more.md", link),
            ("plots/example/project.md", link),
            ("plots/example/target.md", other),
        ];
        let files = rows.map(|(path, text)| (PathBuf::from(path), (text.into(), 0o600)));
        let out = modern(files.into_iter().collect()).unwrap();
        for (path, text) in [
            ("src/skills/dock/SKILL.md", "---\nname: harvest\n---\n"),
            ("src/skills/dock/sub/SKILL.md", head),
            (
                "src/skills/dock/more.md",
                "[a](../dock/x) [b](skills/dock/SKILL.md)",
            ),
            (
                "plots/example/project.md",
                "[a](../harvest/x) [b](skills/dock/SKILL.md)",
            ),
            ("plots/example/target.md", other),
        ] {
            let (bytes, _) = &out[Path::new(path)];
            assert_eq!(std::str::from_utf8(bytes).unwrap(), text, "{path}");
        }
        assert_eq!(out.len(), 5);
    }
}
