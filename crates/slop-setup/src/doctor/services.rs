use super::{host::row, probe, read};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

fn vault(home: &Path, history: bool) -> Vec<String> {
    let vault = std::env::var_os("SLOPMEISTER_VAULT")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".slopmeister/vault"));
    if !history && !vault.exists() {
        return vec!["vault: ok, not configured".into()];
    }
    let mut readable = true;
    let mut notes = false;
    let mut queue = vec![vault.clone()];
    while let Some(path) = queue.pop() {
        let Ok(entries) = fs::read_dir(path) else {
            readable = false;
            break;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                readable = false;
                break;
            };
            let Ok(meta) = entry.metadata() else {
                readable = false;
                break;
            };
            if meta.is_dir() {
                queue.push(entry.path())
            }
            if meta.is_file() && entry.path().extension().is_some_and(|s| s == "md") {
                notes = true;
                #[cfg(target_os = "macos")]
                {
                    use std::os::macos::fs::MetadataExt;
                    readable &= meta.st_flags() & 0x40000000 == 0;
                }
                readable &= rustix::fs::access(entry.path(), rustix::fs::Access::READ_OK).is_ok();
            }
        }
        if !readable {
            break;
        }
    }
    let mut rows = vec![row(
        "vault",
        notes && vault.join("_system").is_dir(),
        "check vault link and notes",
    )];
    if history {
        rows.push(row(
            "vault-repository",
            home.join(".vault-git/obsidian.git/HEAD").is_file(),
            "check vault repository",
        ));
        rows.push(history_row(home, &vault, cfg!(target_os = "macos")));
    }
    rows.push(if vault.is_dir() {
        row("vault-local", readable, "check local availability")
    } else {
        "vault-local: unknown, check vault".into()
    });
    rows
}

fn history_row(home: &Path, vault: &Path, mac: bool) -> String {
    let bundle = if mac {
        let Ok(config) = crate::config::load(home) else {
            return "vault-history: problem, check configuration".into();
        };
        let name = if let Some(alias) = config.get("cellar.alias") {
            alias.as_str().unwrap_or_default().to_owned()
        } else {
            let host = home.join(".config/slopmeister/host");
            if host.is_symlink() {
                return "vault-history: problem, check local alias".into();
            }
            slop_core::hosts::own(&host).unwrap_or_default()
        };
        if !slop_core::api::validate::is_slug(&name, 32) {
            return "vault-history: problem, check local alias".into();
        }
        let Ok(root) = vault.canonicalize() else {
            return "vault-history: problem, check vault link".into();
        };
        let Some(documents) = config
            .get("paths.documents")
            .and_then(|v| v.as_str())
            .map(Path::new)
            .or_else(|| root.parent())
        else {
            return "vault-history: problem, check vault link".into();
        };
        let backups = documents.join("Backups");
        let bundle = backups.join(format!("vault-history-{name}.bundle"));
        // Cellar refuses to refresh bundles inside the tree it backs up.
        if backups.is_symlink()
            || bundle.is_symlink()
            || !backups
                .canonicalize()
                .is_ok_and(|dir| !dir.starts_with(&root))
        {
            return "vault-history: problem, check backup path".into();
        }
        bundle
    } else {
        vault
            .parent()
            .unwrap_or(vault)
            .join("Backups/vault-history.bundle")
    };
    row(
        "vault-history",
        bundle.is_file()
            && bundle.metadata().and_then(|m| m.modified()).is_ok_and(|t| {
                t.elapsed()
                    .is_ok_and(|age| age <= Duration::from_secs(2 * 86400))
            }),
        "check backup age",
    )
}

fn launchd(text: &str, continuous: bool) -> &'static str {
    let value = |key: &str| {
        text.lines()
            .filter_map(|s| s.trim().split_once(" = "))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
    };
    if value("runs")
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|n| n >= 3)
        && value("last exit code").is_some_and(|v| v != "0")
        && value("state") != Some("running")
    {
        "problem, restart loop"
    } else if continuous && value("state") != Some("running") {
        "problem, job stopped"
    } else {
        "ok"
    }
}

pub(super) fn rows(home: &Path, serve: bool) -> Vec<String> {
    let timers = [
        "slop-meter",
        "slop-weekly",
        "slop-glean",
        "slop-cellar",
        "slop-drive-cellar",
    ];
    let server = ["slop-collect", "slop-board-notify", "slop-grove-cleanup"];
    let uid = rustix::process::getuid().as_raw();
    let mut history = home.join(".vault-git/obsidian.git").exists();
    let mut rows = vec![];
    if cfg!(target_os = "macos") {
        let base = home.join("Library/LaunchAgents");
        if let Ok(files) = fs::read_dir(base) {
            for file in files.flatten() {
                let path = file.path();
                if path.extension().is_none_or(|v| v != "plist") {
                    continue;
                }
                let Some(label) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !matches!(
                    label,
                    "local.claude-remote-control" | "local.vault-commit" | "local.host-meter"
                ) && !timers.contains(&label)
                    && !(serve && server.contains(&label))
                {
                    continue;
                }
                if label == "slop-cellar" {
                    rows.push(
                        "launchd:slop-cellar: problem, duplicate of local.vault-commit".into(),
                    );
                    continue;
                }
                let continuous = label == "local.claude-remote-control"
                    || read(&path, false).is_ok_and(|b| {
                        String::from_utf8_lossy(&b).contains("<key>KeepAlive</key><true/>")
                    });
                let status = probe("launchctl", &["print", &format!("gui/{uid}/{label}")])
                    .map_or("problem, check launchd", |b| {
                        launchd(&String::from_utf8_lossy(&b), continuous)
                    });
                rows.push(format!("launchd:{label}: {status}"));
            }
        }
    } else {
        let dir = home.join(".config/systemd/user");
        let installed = |name: &str| {
            ["timer", "service"]
                .iter()
                .any(|ext| dir.join(format!("{name}.{ext}")).exists())
        };
        let sync = home.join(".local/bin/slopmeister-drive-sync");
        let drive = installed("drive-sync-vault");
        let documents = installed("drive-sync-documents");
        let phone = installed("claude-remote-control");
        let meter = installed("slopmeister-host-meter");
        let sweep = installed("vault-commit");
        history |= sweep;
        let slop = timers
            .into_iter()
            .chain(server.into_iter().filter(|_| serve))
            .filter(|name| installed(name))
            .collect::<Vec<_>>();
        if history || drive || documents || phone || meter || !slop.is_empty() {
            rows.push(
                match probe(
                    "loginctl",
                    &["show-user", &uid.to_string(), "-p", "Linger", "--value"],
                ) {
                    Some(s) => row("linger", s.trim_ascii() == b"yes", "check user lingering"),
                    None => "linger: unknown, check loginctl".into(),
                },
            );
        }
        let legacy = [
            (
                phone,
                "systemd:claude-remote-control",
                "claude-remote-control",
            ),
            (meter, "host-meter", "slopmeister-host-meter"),
            (sweep, "vault-sweep", "vault-commit"),
            (drive, "vault-sync", "drive-sync-vault"),
            (documents, "documents-sync", "drive-sync-documents"),
        ];
        let legacy = legacy
            .into_iter()
            .filter(|(enabled, _, _)| *enabled)
            .map(|(_, name, unit)| (name.to_owned(), unit));
        for (name, unit) in legacy.chain(
            slop.into_iter()
                .map(|unit| (format!("systemd:{unit}"), unit)),
        ) {
            let service = format!("{unit}.service");
            let target = if matches!(
                unit,
                "claude-remote-control" | "slop-collect" | "slop-board-notify"
            ) {
                service.clone()
            } else {
                format!("{unit}.timer")
            };
            let check = |query: &str, file: &str, wanted: &[u8]| {
                probe("systemctl", &["--user", query, file])
                    .is_some_and(|b| b.trim_ascii() == wanted)
            };
            let ok = check("is-active", &target, b"active")
                && check("is-enabled", &target, b"enabled")
                && !check("is-failed", &service, b"failed");
            rows.push(row(&name, ok, "check the user service"));
        }
        if drive || documents {
            rows.push(row(
                "vault-delete-guard",
                read(&sync, false)
                    .is_ok_and(|b| String::from_utf8_lossy(&b).contains("--max-delete")),
                "check sync deletion limit",
            ))
        }
    }
    rows.extend(vault(home, history));
    rows
}

#[test]
fn detects_restarting_jobs_without_reading_log_contents() {
    let text = "state = waiting\nruns = 4\nlast exit code = 1";
    assert!(launchd(text, true).contains("restart loop"));
    assert_eq!(
        launchd("state = running\nruns = 40\nlast exit code = 1", true),
        "ok"
    );
    assert_eq!(
        launchd("state = waiting\nruns = 5\nlast exit code = 0", false),
        "ok"
    );
}

#[test]
fn linked_vault_history() {
    let tmp = tempfile::tempdir().unwrap();
    let home_dir = tmp.path().canonicalize().unwrap();
    let home = home_dir.as_path();
    let root = home.join("drive/notes");
    let link = home.join("vault");
    let alias = home.join(".config/slopmeister/host");
    for path in [
        &root,
        &home.join("drive/Backups"),
        &home.join("Backups"),
        alias.parent().unwrap(),
    ] {
        fs::create_dir_all(path).unwrap();
    }
    crate::install::atomic(&alias, b"sample\n", None).unwrap();
    std::os::unix::fs::symlink(&root, &link).unwrap();
    let name = "Backups/vault-history-sample.bundle";
    fs::write(home.join(name), "decoy").unwrap();
    let check = || history_row(home, &link, true);
    assert!(check().contains("problem"));
    let bundle = home.join("drive").join(name);
    let backups = bundle.parent().unwrap();
    fs::remove_dir(backups).unwrap();
    std::os::unix::fs::symlink(home.join("Backups"), backups).unwrap();
    assert!(check().contains("problem"));
    fs::remove_file(backups).unwrap();
    fs::create_dir(backups).unwrap();
    std::os::unix::fs::symlink(home.join(name), &bundle).unwrap();
    assert!(check().contains("problem"));
    fs::remove_file(&bundle).unwrap();
    let file = fs::File::create(&bundle).unwrap();
    assert_eq!(check(), "vault-history: ok");
    let config = home.join(".config/slop/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    crate::install::atomic(&config, b"cellar.alias = 'configured'\n", None).unwrap();
    assert!(check().contains("problem"));
    let configured = fs::File::create(backups.join("vault-history-configured.bundle")).unwrap();
    assert_eq!(check(), "vault-history: ok");
    configured
        .set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    assert!(check().contains("problem"));
    fs::write(&config, "paths.documents = '~/elsewhere'\n").unwrap();
    assert!(check().contains("problem"));
    fs::create_dir_all(home.join("elsewhere/Backups")).unwrap();
    fs::write(home.join("elsewhere").join(name), "current").unwrap();
    assert_eq!(check(), "vault-history: ok");
    fs::create_dir(root.join("Backups")).unwrap();
    fs::write(root.join(name), "current").unwrap();
    for folder in ["drive/notes", "vault"] {
        fs::write(&config, format!("paths.documents = '~/{folder}'\n")).unwrap();
        assert!(check().contains("problem"));
    }
    fs::remove_file(root.join(name)).unwrap();
    fs::remove_dir(root.join("Backups")).unwrap();
    fs::write(&config, "cellar.alias = '../unsafe'\n").unwrap();
    assert!(check().contains("alias"));
    fs::remove_file(config).unwrap();
    assert_eq!(check(), "vault-history: ok");
    file.set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    assert!(check().contains("problem"));
    fs::remove_dir(root).unwrap();
    assert!(check().contains("problem"));
    fs::write(&alias, "../bad").unwrap();
    assert!(check().contains("alias"));
    fs::write(home.join("Backups/vault-history.bundle"), "local").unwrap();
    assert_eq!(history_row(home, &link, false), "vault-history: ok");
}
