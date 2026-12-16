use super::*;
use std::os::unix::fs::symlink;

pub(crate) fn bots(home: &Path) -> io::Result<Vec<PathBuf>> {
    let base = home.join(".orca/bots");
    parents(&base, false)?;
    if !base.try_exists()? {
        return Ok(vec![]);
    }
    let mut bots = vec![];
    for item in fs::read_dir(base)? {
        let item = item?;
        let path = item.path();
        if item.file_type()?.is_symlink() {
            return Err(io::Error::other("unsafe bot home"));
        }
        if item.file_type()?.is_dir() && path.join("bot.json").try_exists()? {
            let record: serde_json::Value =
                serde_json::from_slice(&read(&path.join("bot.json"), false)?)
                    .map_err(|_| io::Error::other("invalid bot.json"))?;
            if !record.is_object() {
                return Err(io::Error::other("invalid bot.json"));
            }
            parents(&path.join("skills"), false)?;
            bots.push(path);
        }
    }
    bots.sort();
    Ok(bots)
}

pub(crate) fn inventory(home: &Path, dist: &Path) -> io::Result<BTreeMap<String, PathBuf>> {
    let config = crate::config::load(home)?;
    let source = config
        .get("paths.skills")
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
        .unwrap_or_else(|| dist.join("claude/skills"));
    if source
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
        || source.is_symlink()
    {
        return Err(io::Error::other("unsafe skill inventory"));
    }
    parents(&source, false)?;
    let source = source
        .canonicalize()
        .map_err(|_| io::Error::other("missing skill inventory, no cleanup"))?;
    let mut skills = BTreeMap::new();
    for item in fs::read_dir(source)? {
        let item = item?;
        let kind = item.file_type()?;
        if kind.is_symlink() {
            return Err(io::Error::other("unsafe skill source"));
        }
        if !kind.is_dir() {
            continue;
        }
        let name = item
            .file_name()
            .into_string()
            .map_err(|_| io::Error::other("invalid skill name"))?;
        let skill = item.path().join("SKILL.md");
        if !crate::render::safe_name(&name) || !skill.is_file() || skill.is_symlink() {
            return Err(io::Error::other("incomplete skill inventory, no cleanup"));
        }
        skills.insert(name, item.path());
    }
    Ok(skills)
}

fn current(link: &Path) -> io::Result<Option<PathBuf>> {
    match fs::symlink_metadata(link) {
        Ok(meta) if meta.is_symlink() => fs::read_link(link).map(Some),
        Ok(_) => Err(io::Error::other("skill path occupied")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn sync(
    install: &mut Install,
    bot: &Path,
    skills: &BTreeMap<String, PathBuf>,
) -> io::Result<()> {
    let dir = bot.join("skills");
    let mut desired: BTreeMap<_, _> = skills
        .iter()
        .map(|(name, path)| (dir.join(name), Some(path.clone())))
        .collect();
    for path in install.state.links.keys() {
        if path.parent() == Some(&dir)
            && path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(crate::render::safe_name)
        {
            desired.entry(path.clone()).or_insert(None);
        }
    }
    for (link, target) in desired {
        let owned = install.state.links.get(&link).cloned();
        let actual = match current(&link) {
            Ok(value) if value.is_none() || value == owned => value,
            _ => {
                install.report("preserve foreign skill", &link);
                continue;
            }
        };
        if actual == target && actual == owned {
            continue;
        }
        install.report(if target.is_some() { "link" } else { "unlink" }, &link);
        if install.preview {
            continue;
        }
        parents(&dir, true)?;
        let tmp = tempfile::tempdir_in(&dir)?;
        let pending = tmp.path().join("skill");
        if let Some(path) = &target {
            symlink(path, &pending)?;
            let meta = pending.symlink_metadata()?;
            install.state.pending = Some((link.clone(), path.clone(), meta.dev(), meta.ino()));
            install.save()?;
        }
        parents(&dir, false)?;
        if current(&link)? != actual {
            return Err(io::Error::other("skill changed before replacement"));
        }
        if let Some(path) = target {
            if actual.is_none() {
                fs::hard_link(&pending, &link)?
            } else {
                fs::rename(pending, &link)?
            }
            install.state.links.insert(link, path);
            install.state.pending = None;
        } else {
            if actual.is_some() {
                fs::remove_file(&link)?
            }
            install.state.links.remove(&link);
        }
        install.save()?;
    }
    Ok(())
}

pub(super) fn recover(install: &mut Install, bots: &[PathBuf]) -> io::Result<()> {
    let Some((link, target, dev, ino)) = install.state.pending.take() else {
        return Ok(());
    };
    if bots
        .iter()
        .any(|bot| link.parent() == Some(bot.join("skills").as_path()))
        && link
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(crate::render::safe_name)
        && link
            .symlink_metadata()
            .is_ok_and(|m| (m.dev(), m.ino()) == (dev, ino))
        && current(&link).ok().flatten().as_ref() == Some(&target)
    {
        install.state.links.insert(link, target);
    }
    if !install.preview {
        install.save()?;
    }
    Ok(())
}
