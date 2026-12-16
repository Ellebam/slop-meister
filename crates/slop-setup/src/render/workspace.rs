use super::*;
use sha2::{Digest as _, Sha256};
use slop_core::api::{lock::Lock, paths::Paths, release::Digest};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};

const PUBLIC: &[(&str, &[u8], u32)] = include!(concat!(env!("OUT_DIR"), "/public.rs"));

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

fn private(dir: &Path) -> io::Result<()> {
    let m = dir.symlink_metadata()?;
    if !m.is_dir() || m.uid() != rustix::process::getuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(io::Error::other("unsafe distribution directory"));
    }
    Ok(())
}

pub(crate) fn produce(paths: &Paths, release: &Digest) -> io::Result<PathBuf> {
    let base = paths.data().join("dist");
    crate::install::parents(&base, true)?;
    private(&base)?;
    let mut inputs = Tree::new();
    let overlay = paths.overlay();
    crate::install::parents(&overlay, false)?;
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
        for parent in [&overlay, &paths.config()] {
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
                let key = if parent == &overlay {
                    target.to_string()
                } else {
                    format!("host/{name}")
                };
                inputs.insert(key.into(), (fs::read(path)?, 0o600));
            }
        }
    }
    let mut hash = Sha256::new();
    hash.update(release.as_str());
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
    let _guard = Lock::acquire(&base.join("render.lock"))?;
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
        return Ok(target);
    }
    let stage = tempfile::tempdir_in(&base)?;
    let root = stage.path();
    for &(name, bytes, mode) in PUBLIC {
        if !inputs.contains_key(Path::new(name)) {
            write(root, Path::new(name), bytes, mode)?;
        }
    }
    for (name, (bytes, mode)) in inputs {
        if name.starts_with("src") || name.starts_with("plots") {
            write(root, &name, &bytes, mode)?;
        }
    }
    let mut rendered = build(root, |client, source| {
        slop_policy::api::render(client, source)
            .map_err(|_| io::Error::other("invalid permission source"))
    })?;
    rendered.insert(
        "permissions.toml".into(),
        (fs::read(root.join("src/permissions.toml"))?, 0o600),
    );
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
    Ok(target)
}

fn checksum(tree: &Tree) -> Vec<u8> {
    let mut hash = Sha256::new();
    for (path, (bytes, mode)) in tree {
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(mode.to_le_bytes());
        hash.update(Sha256::digest(bytes));
    }
    hash.finalize().to_vec()
}
