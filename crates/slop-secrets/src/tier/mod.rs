use rustix::fs::{Mode, OFlags, open, openat};
use serde_json::Value;
use std::{
    env,
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

pub(crate) type Result<T> = std::result::Result<T, &'static str>;
pub(crate) const UNSAFE: &str = "unsafe or missing private file";
pub(crate) const LIMIT: u64 = 1024 * 1024;
pub(crate) fn home() -> Result<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .and_then(|p| p.canonicalize().ok())
        .ok_or(UNSAFE)
}

pub(crate) fn directory() -> Result<PathBuf> {
    Ok(home()?.join(".config/slopmeister/op"))
}

pub(crate) fn private(path: &Path) -> Result<Vec<u8>> {
    let parent = path.parent().ok_or(UNSAFE)?;
    if !path.is_absolute() || parent.canonicalize().map_err(|_| UNSAFE)? != parent {
        return Err(UNSAFE);
    }
    let flags =
        OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY;
    let dir =
        File::from(open(parent, flags | OFlags::DIRECTORY, Mode::empty()).map_err(|_| UNSAFE)?);
    let meta = dir.metadata().map_err(|_| UNSAFE)?;
    let uid = rustix::process::getuid().as_raw();
    if meta.uid() != uid || meta.mode() & 0o7777 != 0o700 {
        return Err(UNSAFE);
    }
    let file = File::from(
        openat(&dir, path.file_name().ok_or(UNSAFE)?, flags, Mode::empty()).map_err(|_| UNSAFE)?,
    );
    let meta = file.metadata().map_err(|_| UNSAFE)?;
    if !meta.is_file() || meta.uid() != uid || meta.nlink() != 1 || meta.mode() & 0o7777 != 0o600 {
        return Err(UNSAFE);
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNSAFE)?;
    if bytes.is_empty() || bytes.len() as u64 > LIMIT {
        return Err(UNSAFE);
    }
    Ok(bytes)
}

const TIERS: &str = "invalid tier lists";
pub(crate) fn select<'a>(vaults: impl Iterator<Item = &'a str>) -> Result<&'static str> {
    let data: Value =
        serde_json::from_slice(&private(&directory()?.join("tiers.json"))?).map_err(|_| TIERS)?;
    let names = |tier: &str| -> Result<Vec<String>> {
        let mut names = vec![];
        for item in data[tier].as_array().ok_or(TIERS)? {
            for key in ["name", "id"] {
                if let Some(value) = item.get(key) {
                    names.push(
                        value
                            .as_str()
                            .filter(|v| !v.is_empty())
                            .ok_or(TIERS)?
                            .to_lowercase(),
                    );
                }
            }
        }
        Ok(names)
    };
    let one = names("tier-one")?;
    let two = names("tier-two")?;
    let mut tier = "tier-one";
    for vault in vaults {
        let v = vault.to_lowercase();
        if !one.contains(&v) {
            if !two.contains(&v) {
                return Err("vault is in no tier on this machine");
            }
            tier = "tier-two";
        }
    }
    Ok(tier)
}

pub(crate) fn token(tier: &str) -> Result<String> {
    let raw = private(&directory()?.join(format!("{tier}.token")))?;
    let text = std::str::from_utf8(&raw).map_err(|_| UNSAFE)?.trim();
    if text.is_empty() || text.contains(['\0', '\n', '\r']) {
        return Err(UNSAFE);
    }
    Ok(text.to_owned())
}

#[test]
fn only_single_link_private_files_are_admitted() {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("settings");
    fs::write(&path, "fixture").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(private(&path).is_ok());
    symlink(&path, root.join("link")).unwrap();
    assert_eq!(private(&root.join("link")), Err(UNSAFE));
    for mode in [0o640, 0o666, 0o400] {
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(private(&path), Err(UNSAFE));
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&path, vec![0; LIMIT as usize + 1]).unwrap();
    assert_eq!(private(&path), Err(UNSAFE));
    fs::write(&path, "fixture").unwrap();
    fs::hard_link(&path, root.join("second")).unwrap();
    assert_eq!(private(&path), Err(UNSAFE));
}
