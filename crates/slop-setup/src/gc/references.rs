use super::*;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use slop_core::state;
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::fs::MetadataExt,
    path::PathBuf,
};

pub(super) fn reference(ws: &Path, dev: u64, ino: u64) -> String {
    let key = Sha256::digest(ws.as_os_str().as_encoded_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    format!("{key}.{dev}.{ino}.json")
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    version: u8,
    refs: BTreeMap<String, Digest>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    version: u8,
    workspace: PathBuf,
    dev: u64,
    ino: u64,
    release: Digest,
}

fn invalid() -> io::Error {
    io::Error::other("incomplete or unsafe references")
}

fn units(home: &Path, pins: &mut BTreeSet<String>) -> io::Result<()> {
    let mut budget = 4096usize;
    for root in [
        home.join(".config/systemd/user"),
        home.join("Library/LaunchAgents"),
    ] {
        install::parents(&root, false)?;
        if !root.try_exists()? {
            continue;
        }
        for item in fs::read_dir(root)? {
            budget = budget.checked_sub(1).ok_or_else(invalid)?;
            let p = item?.path();
            let name = p.file_name().and_then(|s| s.to_str()).ok_or_else(invalid)?;
            if !name.starts_with("slop-") {
                continue;
            }
            let meta = p.symlink_metadata()?;
            if !meta.is_file()
                || meta.uid() != rustix::process::getuid().as_raw()
                || meta.mode() & 0o022 != 0
                || meta.len() > 65536
            {
                return Err(invalid());
            }
            let text = fs::read_to_string(&p)?;
            for suffix in text.split("/releases/").skip(1) {
                let (id, tail) = suffix.split_once('/').ok_or_else(invalid)?;
                if !tail.starts_with("slop") {
                    return Err(invalid());
                }
                pins.insert(
                    Digest::try_from(id.to_owned())
                        .map_err(|_| invalid())?
                        .as_str()
                        .into(),
                );
            }
            if !name.ends_with(".timer")
                && !text.contains("/current/slop")
                && !text.contains("/releases/")
            {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

pub(super) fn read(home: &Path, paths: &Paths) -> io::Result<BTreeSet<String>> {
    let mut pins = BTreeSet::new();
    for link in ["current", "previous"] {
        match crate::update::release(&paths.data(), link)? {
            Some(relative) => {
                pins.insert(relative.file_name().unwrap().to_string_lossy().to_string());
            }
            None if link == "previous" => (),
            None => return Err(invalid()),
        }
    }
    let dir = paths.state();
    let mut index: Index = state::load(&dir.join("launch-index.json"))?;
    if index.version != 1 {
        return Err(invalid());
    }
    let refs = dir.join("launch-refs");
    let mut keys = BTreeSet::new();
    let m = refs.symlink_metadata()?;
    if !m.is_dir() || m.uid() != rustix::process::getuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(invalid());
    }
    for item in fs::read_dir(refs)? {
        let item = item?;
        let name = item.file_name().into_string().map_err(|_| invalid())?;
        let expected = index.refs.remove(&name).ok_or_else(invalid)?;
        let r: Pin = state::load(&item.path())?;
        let ws = &r.workspace;
        let meta = ws.symlink_metadata()?;
        if r.version != 1
            || r.release != expected
            || !meta.is_dir()
            || meta.uid() != rustix::process::getuid().as_raw()
            || ws.canonicalize()? != *ws
            || meta.dev() != r.dev
            || meta.ino() != r.ino
            || reference(ws, r.dev, r.ino) != name
            || !keys.insert(name[..64].to_owned())
        {
            return Err(invalid());
        }
        pins.insert(r.release.as_str().into());
    }
    if !index.refs.is_empty() {
        return Err(invalid());
    }
    let launch = dir.join("launch");
    install::parents(&launch, false)?;
    if launch.try_exists()? {
        for item in fs::read_dir(launch)? {
            let path = item?.path();
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| keys.contains(*s))
                .ok_or_else(invalid)?;
            let data: serde_json::Value = state::load(&path)?;
            let ws = Path::new(data["workspace"].as_str().ok_or_else(invalid)?);
            if !matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("json" | "stopped")
            ) || &reference(ws, 0, 0)[..64] != id
            {
                return Err(invalid());
            }
        }
    }
    units(home, &mut pins)?;
    Ok(pins)
}
