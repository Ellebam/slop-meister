use super::*;
use std::os::unix::fs::PermissionsExt;
pub(crate) fn parents(dir: &Path, create: bool) -> io::Result<()> {
    let mut path = PathBuf::new();
    for part in dir.components() {
        if matches!(part, std::path::Component::ParentDir) {
            return Err(io::Error::other("unsafe parent traversal"));
        }
        path.push(part);
        match path.symlink_metadata() {
            Ok(meta) if meta.is_dir() => (),
            Ok(_) => return Err(io::Error::other("unsafe parent directory")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return Ok(());
                }
                fs::DirBuilder::new().mode(0o700).create(&path)?;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub(super) fn existing(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match read(path, false) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) fn atomic(path: &Path, data: &[u8], before: Option<&[u8]>) -> io::Result<()> {
    let parent = path.parent().unwrap();
    parents(parent, true)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    if before.is_some()
        && [
            ".codex/hooks.json",
            ".gemini/config/hooks.json",
            ".codex/config.toml",
            ".claude/settings.json",
        ]
        .iter()
        .any(|name| path.ends_with(name))
    {
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || meta.mode() & 0o7022 != 0 {
            return Err(io::Error::other("unsafe hook file mode"));
        }
        tmp.as_file().set_permissions(meta.permissions())?;
    }
    if path.ends_with(".claude/bot-housekeeping-hook.sh")
        || path.ends_with(".claude/notes-after-compaction.sh")
    {
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))?;
    }
    tmp.as_file().sync_all()?;
    parents(parent, false)?;
    if existing(path)?.as_deref() != before {
        return Err(io::Error::other("file changed before replacement"));
    }
    if before.is_none() {
        tmp.persist_noclobber(path)?;
    } else {
        tmp.persist(path)?;
    }
    fs::File::open(parent)?.sync_all()
}
