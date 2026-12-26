use super::*;
use slop_core::{state, validate::is_word};
use std::collections::BTreeSet;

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

fn digest(id: &serde_json::Value) -> Option<Digest> {
    Digest::try_from(id.as_str()?.to_owned()).ok()
}

fn saved(ws: &Path) -> Option<serde_json::Value> {
    let link = ws.join(".git").symlink_metadata();
    let dir = if link.is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        ws.join(".slopmeister-config")
    } else {
        let dir = slop_spine::ship::git(ws, &["rev-parse", "--absolute-git-dir"]).ok()?;
        Path::new(&dir).join("slopmeister-config")
    };
    let saved: serde_json::Value = state::load(&dir.join("state.json")).ok()?;
    if saved["worktree"].as_str() != ws.to_str() {
        return None;
    }
    Some(saved)
}

/// The release that a restart of this workspace runs, and its planet.
pub(crate) fn worker(ws: &Path) -> Option<(String, String)> {
    let saved = saved(ws)?;
    let planet = saved["plot"]
        .as_str()
        .filter(|p| is_word(p, 80) && !p.starts_with('-'))?;
    Some((digest(&saved["release"])?.as_str().into(), planet.into()))
}

/// The release that the session state of a workspace names, and the one before it while a file that
/// a stopped upgrade did not move still names that one.
fn releases(ws: &Path) -> Option<Vec<String>> {
    let saved = saved(ws)?;
    let mut used = vec![digest(&saved["release"])?.as_str().to_owned()];
    let previous = &saved["previous"];
    for name in previous["files"].as_object().into_iter().flatten() {
        let old = digest(&previous["release"])?.as_str().to_owned();
        match fs::read_to_string(ws.join(name.0)) {
            Ok(text) if text.contains(&old) => used.push(old),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return None,
            _ => (),
        }
    }
    Some(used)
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
    let refs = paths.state().join("launch-refs");
    install::parents(&refs, false)?;
    // Lost records look the same as a host that never launched, so both keep all releases.
    if !refs.try_exists()? {
        return Err(io::Error::other(format!("no launch records in {refs:?}")));
    }
    for ws in state::workspaces(&paths.state())? {
        // Only a folder that is not found is gone. Any other error can hide a used release.
        if let Err(e) = ws.symlink_metadata()
            && e.kind() == io::ErrorKind::NotFound
        {
            continue;
        }
        let used = releases(&ws).ok_or_else(|| {
            io::Error::other(format!(
                "cannot read the release that {ws:?} uses. If this is not the launched folder any more, \
                 move it away, run ikarus workspace remove {ws:?} and move it back"
            ))
        })?;
        pins.extend(used);
    }
    units(home, &mut pins)?;
    Ok(pins)
}
