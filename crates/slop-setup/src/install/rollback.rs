use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum Entry {
    Missing,
    File(Vec<u8>, u32),
    Link(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Snapshot {
    pub value: Entry,
    id: Option<(u64, u64)>,
}

impl Snapshot {
    pub fn inspect(path: &Path) -> io::Result<Self> {
        parents(path.parent().unwrap(), false)?;
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    value: Entry::Missing,
                    id: None,
                });
            }
            Err(e) => return Err(e),
        };
        let value = if meta.is_symlink() {
            if meta.uid() != rustix::process::getuid().as_raw() {
                return Err(io::Error::other("unsafe link owner"));
            }
            Entry::Link(fs::read_link(path)?)
        } else {
            Entry::File(
                Sha256::digest(read(path, false)?).to_vec(),
                meta.mode() & 0o7777,
            )
        };
        Ok(Self {
            value,
            id: Some((meta.dev(), meta.ino())),
        })
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Undo {
    before: Entry,
    backup: Option<PathBuf>,
    owned: bool,
    installed: Snapshot,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Intent {
    path: PathBuf,
    expected: Snapshot,
    undo: Option<Undo>,
    managed: bool,
}

#[derive(Serialize)]
pub(super) struct Change {
    pub path: PathBuf,
    pub before: Snapshot,
    pub after: Entry,
    pub adopt: bool,
    #[serde(skip)]
    pub bytes: Vec<u8>,
}

fn allowed(home: &Path, path: &Path) -> io::Result<bool> {
    let relative = path
        .strip_prefix(home)
        .ok()
        .and_then(Path::to_str)
        .ok_or_else(|| io::Error::other("invalid rollback path"))?;
    if LINKS.contains(&relative)
        || TARGETS.iter().any(|(_, target)| relative == *target)
        || matches!(
            relative,
            ".codex/hooks.json"
                | ".gemini/config/hooks.json"
                | ".claude/bot-housekeeping-hook.sh"
                | ".claude/notes-after-compaction.sh"
        )
    {
        return Ok(false);
    }
    let parts: Vec<_> = relative.split('/').collect();
    if let [".orca", "bots", bot, rest @ ..] = parts.as_slice()
        && !matches!(*bot, "" | "." | "..")
    {
        match rest {
            ["SOUL.md"] | [".claude", "settings.json"] | [".slop", "bot.json"] => return Ok(false),
            ["skills", name] if crate::render::safe_name(name) => return Ok(true),
            _ => {}
        }
    }
    Err(io::Error::other("unknown managed install path"))
}

impl Install {
    fn backup_dir(&self, create: bool) -> io::Result<PathBuf> {
        let base = self.file.parent().unwrap().join("backups");
        parents(&base, create)?;
        let info = base.symlink_metadata()?;
        if !info.is_dir()
            || info.mode() & 0o077 != 0
            || info.uid() != rustix::process::getuid().as_raw()
        {
            return Err(io::Error::other("unsafe backup directory"));
        }
        Ok(base)
    }

    fn backup(&self, path: &Path, hash: &[u8]) -> io::Result<PathBuf> {
        let old = read(path, false)?;
        if &Sha256::digest(&old)[..] != hash {
            return Err(io::Error::other("file changed before backup"));
        }
        let base = self.backup_dir(true)?;
        let mut backup = tempfile::NamedTempFile::new_in(&base)?;
        backup.write_all(&old)?;
        backup.as_file().sync_all()?;
        if read(backup.path(), true)? != old {
            return Err(io::Error::other("backup verification failed"));
        }
        let (_, saved) = backup.keep()?;
        fs::File::open(base)?.sync_all()?;
        Ok(saved)
    }

    fn original(&self, backup: &Path, hash: &[u8]) -> io::Result<Vec<u8>> {
        let base = self.backup_dir(false)?;
        if backup.parent() != Some(&base) {
            return Err(io::Error::other("unsafe backup path"));
        }
        let bytes = read(backup, true)?;
        if &Sha256::digest(&bytes)[..] != hash {
            return Err(io::Error::other("backup integrity mismatch"));
        }
        Ok(bytes)
    }

    pub(super) fn restore(&mut self, path: PathBuf) -> io::Result<()> {
        let link = allowed(&self.home, &path)?;
        let before = Snapshot::inspect(&path)?;
        let (after, bytes, managed) = if let Some(record) = self.state.undo.get(&path) {
            if record.installed != before {
                return Err(io::Error::other("installed target changed"));
            }
            let bytes = match (&record.before, &record.backup) {
                (Entry::File(hash, mode), Some(saved)) if !link && mode & 0o7002 == 0 => {
                    self.original(saved, hash)?
                }
                (Entry::Link(target), None) if link && target.is_absolute() => vec![],
                (Entry::Missing, None) => vec![],
                _ => return Err(io::Error::other("invalid rollback record")),
            };
            (record.before.clone(), bytes, record.owned)
        } else {
            // Older ledgers prove replacements only, never creation or link ownership for undo.
            let (backup, hash) = self
                .state
                .backups
                .get(&path)
                .filter(|_| !link)
                .ok_or_else(|| io::Error::other("no recorded backup"))?;
            let Entry::File(current, mode) = &before.value else {
                return Err(io::Error::other("installed file changed"));
            };
            if self.state.files.get(&path) != Some(current) || mode & 0o7022 != 0 {
                return Err(io::Error::other("installed file changed"));
            }
            (
                Entry::File(hash.clone(), *mode),
                self.original(backup, hash)?,
                false,
            )
        };
        self.report(
            if after == Entry::Missing {
                "remove"
            } else {
                "restore"
            },
            &path,
        );
        if !self.preview {
            self.commit(
                Change {
                    path,
                    before,
                    after,
                    bytes,
                    adopt: false,
                },
                Some(managed),
            )?;
        }
        Ok(())
    }

    pub(super) fn commit(&mut self, change: Change, restore: Option<bool>) -> io::Result<()> {
        let Change {
            path,
            before,
            after,
            bytes,
            ..
        } = change;
        allowed(&self.home, &path)?;
        let dir = path.parent().unwrap();
        parents(dir, true)?;
        let tmp = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(dir)?;
        let staged = tmp.path().join("payload");
        match &after {
            Entry::Missing => (),
            Entry::File(_, mode) => {
                let mut file = fs::File::create_new(&staged)?;
                file.write_all(&bytes)?;
                file.set_permissions(fs::Permissions::from_mode(*mode))?;
                file.sync_all()?;
            }
            Entry::Link(target) => symlink(target, &staged)?,
        }
        let expected = Snapshot::inspect(&staged)?;
        if expected.value != after {
            return Err(io::Error::other("invalid staged entry"));
        }
        let undo = if restore.is_none() {
            let backup = match &before.value {
                Entry::File(hash, _) => Some(self.backup(&path, hash)?),
                _ => None,
            };
            Some(Undo {
                owned: self.state.owns(&path, &before),
                before: before.value.clone(),
                backup,
                installed: expected.clone(),
            })
        } else {
            None
        };
        self.state.intent = Some(Intent {
            path: path.clone(),
            expected,
            undo,
            managed: restore.unwrap_or(true),
        });
        self.save()?;
        if Snapshot::inspect(&path)? != before {
            return Err(io::Error::other("target changed before replacement"));
        }
        if after == Entry::Missing {
            fs::remove_file(&path)?;
        } else if before.value == Entry::Missing {
            fs::hard_link(&staged, &path)?;
        } else {
            fs::rename(&staged, &path)?;
        }
        fs::File::open(dir)?.sync_all()?;
        self.reconcile(true)
    }

    // The old undo record stays live until the staged inode reaches its destination.
    pub(super) fn reconcile(&mut self, committed: bool) -> io::Result<()> {
        let Some(intent) = self.state.intent.take() else {
            return Ok(());
        };
        let path = intent.path;
        allowed(&self.home, &path)?;
        if Snapshot::inspect(&path)? == intent.expected {
            self.state.files.remove(&path);
            self.state.links.remove(&path);
            self.state.backups.remove(&path);
            self.state.undo.remove(&path);
            if intent.managed {
                match intent.expected.value {
                    Entry::File(hash, _) => {
                        self.state.files.insert(path.clone(), hash);
                    }
                    Entry::Link(target) => {
                        self.state.links.insert(path.clone(), target);
                    }
                    Entry::Missing => (),
                }
            }
            if let Some(record) = intent.undo {
                self.state.undo.insert(path, record);
            }
        } else if committed {
            return Err(io::Error::other("installed entry changed"));
        }
        if !self.preview {
            self.save()?;
        }
        Ok(())
    }
}

impl State {
    pub(super) fn owns(&self, path: &Path, snapshot: &Snapshot) -> bool {
        match &snapshot.value {
            Entry::File(hash, _) => self.files.get(path) == Some(hash),
            Entry::Link(target) => {
                self.links.get(path) == Some(target)
                    && self
                        .undo
                        .get(path)
                        .is_none_or(|record| record.installed == *snapshot)
            }
            Entry::Missing => false,
        }
    }
}

impl Install {
    pub(super) fn recover_file(&mut self) -> io::Result<()> {
        let Some((path, hash)) = self.state.writing.take() else {
            return Ok(());
        };
        if !allowed(&self.home, &path)?
            && let Entry::File(actual, _) = Snapshot::inspect(&path)?.value
            && actual == hash
        {
            self.state.files.insert(path, hash);
        }
        if !self.preview {
            self.save()?;
        }
        Ok(())
    }
}
