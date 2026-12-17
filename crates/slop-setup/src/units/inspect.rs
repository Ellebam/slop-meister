use super::*;
use std::{collections::BTreeSet, os::unix::fs::MetadataExt};

pub(super) struct Change {
    pub path: PathBuf,
    pub text: String,
    pub before: Option<Vec<u8>>,
}

impl Change {
    pub fn restore(&self) -> io::Result<()> {
        if let Some(before) = &self.before {
            return install::atomic(&self.path, before, Some(self.text.as_bytes()));
        }
        install::parents(self.path.parent().unwrap(), false)?;
        if read(&self.path, false)? != self.text.as_bytes() {
            return Err(io::Error::other("unit changed during activation"));
        }
        std::fs::remove_file(&self.path)
    }
}

pub(super) struct Job {
    pub label: &'static str,
    pub user: bool,
    pub target: String,
    pub changes: Vec<Change>,
    pub conflict: Option<&'static str>,
}

fn present(path: &Path) -> bool {
    !matches!(path.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

// The applet has its own Drive grant. Reject replaceable paths before trusting its helper.
fn trusted(home: &Path, relative: &str, executable: bool) -> bool {
    let file = home.join(relative);
    let mut path = home.to_owned();
    for component in Path::new(relative).components() {
        path.push(component);
        let Ok(meta) = path.symlink_metadata() else {
            return false;
        };
        if meta.uid() != rustix::process::getuid().as_raw() || meta.mode() & 0o022 != 0 {
            return false;
        }
        if path == file {
            return meta.is_file() && (!executable || meta.mode() & 0o100 != 0);
        }
        if !meta.is_dir() {
            return false;
        }
    }
    false
}

fn applet(home: &Path, errors: &mut Vec<String>) {
    const APP: &str = ".vault-git/VaultCommit.app/Contents/MacOS/applet";
    const HELPER: &str = ".vault-git/bin/vault-commit.sh";
    const EXEC: &str =
        r#"exec "$HOME/.local/share/slop/current/slop" cellar sweep --kind scheduled"#;
    if !trusted(home, APP, true) {
        errors.push(format!("{APP}: missing or unsafe applet executable"));
    }
    if !trusted(home, HELPER, false)
        || !read(&home.join(HELPER), false).is_ok_and(|data| {
            let Ok(script) = std::str::from_utf8(&data) else {
                return false;
            };
            let script = script.strip_prefix("#!/bin/bash\n").unwrap_or(script);
            script.strip_suffix('\n').unwrap_or(script) == EXEC
        })
    {
        errors.push(format!(
            "{HELPER}: missing, unsafe or drifted helper, expected {EXEC}"
        ));
    }
}

fn conflicts(base: &Path, name: &str, mac: bool, errors: &mut Vec<String>) {
    let files = if mac {
        vec![format!("{name}.plist")]
    } else {
        vec![
            format!("{name}.service"),
            format!("{name}.timer"),
            format!("timers.target.wants/{name}.timer"),
        ]
    };
    for file in files {
        let path = base.join(&file);
        if install::parents(path.parent().unwrap(), false).is_err() || present(&path) {
            errors.push(format!("{file}: duplicate or conflicting schedule"));
        }
    }
}

pub(super) fn plan(
    home: &Path,
    units: &[&Unit],
    mac: bool,
    check: bool,
    secondary: bool,
) -> io::Result<Vec<Job>> {
    let user_dir = home.join(if mac {
        "Library/LaunchAgents"
    } else {
        ".config/systemd/user"
    });
    let mut errors = Vec::new();
    let mut jobs = Vec::new();
    let mut names = BTreeSet::new();
    if secondary {
        for name in ["slop-weekly", "slop-glean"] {
            conflicts(&user_dir, name, mac, &mut errors);
        }
    }
    for unit in units {
        validate(unit)?;
        if !names.insert(unit.name) {
            errors.push(format!("{}: duplicate unit declaration", unit.name));
            continue;
        }
        let conflict = match (mac, unit.name) {
            (true, "slop-meter") => Some("local.host-meter"),
            (true, "slop-cellar") => Some("slop-cellar"),
            (true, "slop-weekly") => Some("local.weekly"),
            (true, "slop-glean") => Some("local.glean"),
            (false, "slop-meter") => Some("slopmeister-host-meter"),
            (false, "slop-cellar") => Some("vault-commit"),
            (false, "slop-drive-cellar") => Some("drive-sync-vault"),
            _ => None,
        };
        if let Some(name) = conflict {
            conflicts(&user_dir, name, mac, &mut errors);
        }
        if unit.schedule == Schedule::Weekly
            && present(&home.join(format!(".config/slopmeister/{}.json", unit.args[0])))
            && !trusted(home, ".local/bin/slopmeister-weekly", true)
        {
            errors.push(format!(
                "{}: missing or unsafe slopmeister-weekly helper",
                unit.name
            ));
        }
        let user = unit.account == Account::Agent;
        let base = if user {
            user_dir.as_path()
        } else {
            Path::new("/etc/systemd/system")
        };
        let verify_only = mac && unit.name == "slop-cellar";
        let label = if verify_only {
            applet(home, &mut errors);
            "local.vault-commit"
        } else {
            unit.name
        };
        let files = if mac {
            if !user {
                errors.push(format!("{label}: server units require Linux"));
                continue;
            }
            vec![(
                format!("{label}.plist"),
                plist(
                    unit,
                    home.to_str()
                        .ok_or_else(|| io::Error::other("invalid home"))?,
                ),
            )]
        } else {
            systemd(unit)
        };
        let target = files.last().unwrap().0.clone();
        let mut changes = vec![];
        for (name, text) in files {
            let path = base.join(&name);
            let before = match install::parents(base, false).and_then(|()| read(&path, false)) {
                Ok(data) if data == text.as_bytes() => continue,
                Ok(data) => Some(data),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => {
                    errors.push(format!("{name}: {e}"));
                    continue;
                }
            };
            if check || verify_only {
                let problem = if before.is_none() {
                    "missing unit"
                } else {
                    "unit drift"
                };
                errors.push(format!("{}: {problem}", path.display()));
            } else {
                changes.push(Change { path, text, before });
            }
        }
        jobs.push(Job {
            label,
            user,
            target,
            changes,
            conflict,
        });
    }
    if errors.is_empty() {
        Ok(jobs)
    } else {
        Err(io::Error::other(errors.join("\n")))
    }
}
