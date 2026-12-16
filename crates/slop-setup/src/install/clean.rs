use super::*;

// Only retire exact copies of the old entry points. Mixed settings need a migration.
const LEGACY: &[(&str, &[u8])] = &[
    (
        ".local/bin/slopmeister-prompt",
        include_bytes!("../../../../plots/home/bin/slopmeister-prompt"),
    ),
    (
        ".local/bin/slopmeister-vault",
        include_bytes!("../../../../plots/vault/bin/slopmeister-vault"),
    ),
    (
        ".vault-git/bin/slopmeister-vault",
        include_bytes!("../../../../plots/vault/bin/slopmeister-vault"),
    ),
    (
        ".vault-git/bin/vault-lock.py",
        include_bytes!("../../../../plots/vault/bin/vault-lock.py"),
    ),
];

pub(crate) fn run(home: &Path, apply: bool) -> io::Result<String> {
    let state = Paths::new(home)?.state();
    parents(&state, apply)?;
    let _guard = if apply {
        Some(Lock::acquire(&state.join("install.lock"))?)
    } else {
        None
    };
    let mut report = vec![];
    let mut remove = vec![];
    let mut blocked = false;
    for name in [
        ".codex/hooks.json",
        ".gemini/config/hooks.json",
        ".claude/settings.json",
    ] {
        let file = home.join(name);
        parents(file.parent().unwrap(), false)?;
        if let Some(data) = existing(&file)? {
            let text = String::from_utf8_lossy(&data);
            if [
                "slopmeister-prompt",
                "slopmeister-vault",
                "slopmeister-op/",
                "vault-lock.py",
            ]
            .iter()
            .any(|needle| text.contains(needle))
            {
                report.push(format!("review legacy references in {name}"));
                blocked = true;
            }
        }
    }
    for &(name, expected) in LEGACY {
        let file = home.join(name);
        parents(file.parent().unwrap(), false)?;
        if file.is_symlink() {
            report.push(format!("preserve link {name}"));
            continue;
        }
        let Some(data) = existing(&file)? else {
            continue;
        };
        if data == expected {
            report.push(format!("retire {name}"));
            remove.push((file, expected));
        } else {
            report.push(format!("preserve edited {name}"));
        }
    }
    if apply && !remove.is_empty() {
        if blocked {
            return Err(io::Error::other(
                "legacy references remain, nothing retired",
            ));
        }
        let backups = state.join("backups");
        parents(&backups, true)?;
        let meta = backups.symlink_metadata()?;
        if meta.mode() & 0o077 != 0 || meta.uid() != rustix::process::getuid().as_raw() {
            return Err(io::Error::other("unsafe backup directory"));
        }
        let saved = tempfile::Builder::new()
            .prefix("retired-")
            .tempdir_in(backups)?
            .keep();
        for (file, expected) in remove {
            let relative = file.strip_prefix(home).map_err(io::Error::other)?;
            let target = saved.join(relative);
            parents(target.parent().unwrap(), true)?;
            parents(file.parent().unwrap(), false)?;
            if existing(&file)?.as_deref() != Some(expected) {
                return Err(io::Error::other("entry changed before retirement"));
            }
            fs::rename(file, target)?;
        }
        report.push(format!("saved under {}", saved.display()));
    }
    Ok(if report.is_empty() {
        "no legacy entries".into()
    } else {
        report.join("\n")
    })
}

#[test]
fn legacy_cleanup_preserves_edits_and_stops_on_live_references() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let file = home.join(LEGACY[0].0);
    let other = home.join(LEGACY[1].0);
    let hooks = home.join(".codex/hooks.json");
    atomic(&file, LEGACY[0].1, None).unwrap();
    atomic(&other, b"mine", None).unwrap();
    atomic(&hooks, b"slopmeister-prompt", None).unwrap();
    assert!(run(&home, false).unwrap().contains("retire"));
    assert!(run(&home, true).is_err());
    assert!(file.is_file());
    fs::remove_file(hooks).unwrap();
    assert!(run(&home, true).unwrap().contains("saved under"));
    assert!(!file.exists());
    assert_eq!(fs::read(other).unwrap(), b"mine");
}
