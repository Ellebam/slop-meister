use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["cellar", "adopt"],
    flags: &[],
}];

use crate::{
    commit, drive,
    repo::{Repo, Result, fail, usage},
};
use serde_json::Value;
use std::{collections::BTreeSet, time::SystemTime};

pub(crate) fn run(r: &mut Repo, names: &[&str]) -> Result<String> {
    commit::validate(r, names)?;
    let own = drive::alias(r)?;
    let old = r.head()?;
    let mut proofs = Vec::new();
    for entry in drive::backups(r)?.read_dir()? {
        let file = entry?.path();
        let Some(alias) = file
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("vault-head-"))
            .and_then(|s| s.strip_suffix(".json"))
        else {
            continue;
        };
        if alias == own || !drive::valid(alias) {
            continue;
        }
        let Ok(text) = drive::read(&file, 16 * 1024 * 1024) else {
            continue;
        };
        let Ok(list) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(time) = list["committed"].as_f64() else {
            continue;
        };
        if list["alias"] != alias || !list["blobs"].is_object() {
            continue;
        }
        for &name in names {
            let Some(id) = list["blobs"][name].as_str() else {
                continue;
            };
            if proofs.iter().any(|(path, _, _)| *path == name)
                || !matches!(id.len(), 40 | 64)
                || !id.bytes().all(|b| b.is_ascii_hexdigit())
            {
                continue;
            }
            let path = r.root.join(name);
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            if !meta.is_file()
                || meta
                    .modified()?
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .map_err(|_| usage())?
                    .as_secs_f64()
                    > time
                || r.output(&["diff", "--quiet", "--cached", "--", name])?.code != 0
            {
                continue;
            }
            if r.git(&["hash-object", "-w", "--", name])?.trim() == id {
                proofs.push((name, id.to_owned(), alias.to_owned()));
            }
        }
    }
    if proofs.is_empty() {
        return Err(fail("no proven notes"));
    }
    let tmp = tempfile::tempdir_in(&r.dir)?;
    r.index = Some(tmp.path().join("index"));
    r.git(&["read-tree", &old])?;
    let mut aliases = BTreeSet::new();
    let mut paths = Vec::new();
    for (name, id, alias) in &proofs {
        // Use the proven object, never reread a file the mirror could have replaced.
        r.git(&["update-index", "--add", "--cacheinfo", "100644", id, name])?;
        aliases.insert(alias.as_str());
        paths.push(*name);
    }
    let message = format!(
        "Adopt notes committed on {}",
        aliases.into_iter().collect::<Vec<_>>().join(" and ")
    );
    r.git(&["commit", "-qm", &message])?;
    r.index = None;
    r.git(&[&["reset", "-q", "HEAD", "--"][..], &paths].concat())?;
    let result = commit::receipt(r)?;
    if proofs.len() != names.len() {
        return Err(fail(&format!("{result}unproven notes left unchanged")));
    }
    Ok(result)
}
