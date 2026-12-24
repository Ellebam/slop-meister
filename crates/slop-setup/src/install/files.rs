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
            Ok(_) => {
                return Err(io::Error::other(format!(
                    "unsafe parent directory {}",
                    path.to_string_lossy().escape_default()
                )));
            }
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

const PRESERVE_UNSAFE: &str = "preserve file with unsafe mode, first run chmod go-w on";

fn unsafe_mode(relative: &Path) -> io::Error {
    io::Error::other(format!(
        "unsafe install file mode, first run chmod go-w on {}",
        relative.to_string_lossy().escape_default()
    ))
}

impl Install {
    pub(super) fn plan_link(&mut self, name: &str, explicit: bool) -> io::Result<bool> {
        const PYTHON_OP: &str = "c247277129f9e2883946603728b1f3e40bd42ad505c7bce66432567b69659e26";
        let root = Paths::new(&self.home)?.data();
        if crate::update::release(&root, "current")?.is_none() {
            if explicit {
                return Err(io::Error::other(format!(
                    "install a release of Ikarus before linking {name}"
                )));
            }
            return Ok(false);
        }
        if name == IKARUS && !crate::update::answers(&root, "current", "ikarus")? {
            self.plan_unlink(&root)?;
            return Ok(true);
        }
        let path = self.home.join(name);
        let before = Snapshot::inspect(&path)?;
        // A shell wrapper would rediscover itself on PATH. The Rust alias skips its own inode.
        let target = PathBuf::from("../share/slop/current/slop");
        let adopt = match &before.value {
            Entry::Missing => false,
            Entry::File(hash, mode)
                if name == OP
                    && mode & 0o7022 == 0
                    && slop_core::api::hex::encode(hash) == PYTHON_OP =>
            {
                true
            }
            Entry::Link(link) if *link == target || *link == root.join("current/slop") => {
                return Ok(true);
            }
            _ => {
                self.report("preserve foreign", &path);
                return Ok(true);
            }
        };
        self.report(if adopt { "review replacement" } else { "link" }, &path);
        self.actions.push(Change {
            path,
            before,
            after: Entry::Link(target),
            bytes: vec![],
            adopt,
        });
        Ok(true)
    }

    /// The rules of a release from before the second name know only `slop`, so that name must not start such a release.
    fn plan_unlink(&mut self, root: &Path) -> io::Result<()> {
        let path = self.home.join(IKARUS);
        let before = Snapshot::inspect(&path)?;
        let ours = |link: &Path| {
            link == Path::new("../share/slop/current/slop") || link == root.join("current/slop")
        };
        if matches!(&before.value, Entry::Link(link) if ours(link)) {
            self.report("unlink", &path);
            self.actions.push(Change {
                path,
                before,
                after: Entry::Missing,
                bytes: vec![],
                adopt: false,
            });
        }
        Ok(())
    }

    pub(super) fn plan_file(
        &mut self,
        path: PathBuf,
        before: Snapshot,
        mut bytes: Vec<u8>,
        reset: bool,
    ) -> io::Result<()> {
        let relative = path.strip_prefix(&self.home).map_err(io::Error::other)?;
        let client = settings::client(relative);
        let soul = path.ends_with("SOUL.md");
        let bot = relative.starts_with(".orca/bots");
        let mut mode = if path.extension().is_some_and(|ext| ext == "sh") {
            0o700
        } else {
            0o600
        };
        let mut adopt = false;
        if matches!(before.value, Entry::Link(_)) {
            return Err(io::Error::other("unsafe install link"));
        }
        let manifest = path.ends_with("bot.json");
        let detail = self.detail.is_some() && (manifest || path.ends_with("settings.json"));
        let old = if client || detail {
            existing(&path)?
        } else {
            None
        };
        if detail {
            // Never describe bytes other than the ones bound to the review digest.
            match (&before.value, &old) {
                (Entry::Missing, None) => (),
                (Entry::File(hash, _), Some(data)) if *hash == Sha256::digest(data).as_slice() => {}
                _ => return Err(io::Error::other("target changed during preview")),
            }
        }
        if client {
            bytes = settings::merge(&self.home, relative, &bytes, old.as_deref())?;
        }
        let hash = Sha256::digest(&bytes).to_vec();
        if let Entry::File(current, old_mode) = &before.value {
            if *current == hash {
                return Ok(());
            }
            let starter = soul && bots::is_starter(&path, &read(&path, false)?)?;
            let edited = !self.state.owns(&path, &before) && !starter;
            if edited && (client || bot) && !reset && old_mode & 0o7022 != 0 {
                self.report(PRESERVE_UNSAFE, &path);
                return Ok(());
            }
            if old_mode & 0o7002 != 0
                || old_mode & 0o020 != 0 && path.extension().is_none_or(|ext| ext != "md")
            {
                return Err(unsafe_mode(relative));
            }
            if path.ends_with(".codex/hooks.json")
                || path.ends_with(".gemini/config/hooks.json")
                || path.ends_with(".codex/config.toml")
                || path.ends_with(".claude/settings.json")
            {
                mode = *old_mode;
            }
            if edited {
                let approved = if soul {
                    !self.preview
                        && (reset || self.ask_souls)
                        && crate::onboard::ask(&format!(
                            "Back up and replace your edited {}? Type yes to replace it.",
                            path.display().to_string().escape_default()
                        ))? == "yes"
                } else {
                    reset
                };
                if !approved {
                    if !(client || bot) || reset || self.ask_souls {
                        self.report("preserve edited file, confirm selected reset for", &path);
                        return Ok(());
                    }
                    adopt = true;
                }
            }
        }
        let verb = if adopt {
            if client {
                "review merge"
            } else {
                "review replacement"
            }
        } else if client && before.value != Entry::Missing {
            "merge"
        } else {
            "install"
        };
        self.report(verb, &path);
        if detail && let Some(count) = &mut self.detail {
            diff::summary(
                manifest,
                // Local edits can put arbitrary data in a digest field.
                self.state.owns(&path, &before),
                old.as_deref().unwrap_or(b"{}"),
                &bytes,
                &mut self.changes,
                count,
            );
        }
        self.actions.push(Change {
            path,
            before,
            after: Entry::File(hash, mode),
            bytes,
            adopt,
        });
        Ok(())
    }

    pub(super) fn finish(&mut self, names: &[&Path], approval: Approval<'_>) -> io::Result<()> {
        let review = self.actions.iter().any(|change| change.adopt);
        let reviewed = matches!(approval, Approval::Reviewed(_));
        if review || reviewed {
            // A plain install can replace starter Markdown under umask 0002.
            // Never authorize those group-writable files with a review code.
            if (reviewed || self.preview)
                && let Some(change) = self.actions.iter().find(
                    |change| matches!(change.before.value, Entry::File(_, mode) if mode & 0o022 != 0),
                )
            {
                let relative = change.path.strip_prefix(&self.home).map_err(io::Error::other)?;
                if reviewed {
                    return Err(unsafe_mode(relative));
                }
                self.changes.push(format!(
                    "{}, run install first then repeat install --diff",
                    unsafe_mode(relative)
                ));
                return Ok(());
            }
            let selection = names.iter().collect::<std::collections::BTreeSet<_>>();
            let digest =
                slop_core::api::hex::sha256(serde_json::to_vec(&(selection, &self.actions))?);
            match approval {
                Approval::Reviewed(code) if !review || code != digest => {
                    if let Some(reason) = self
                        .changes
                        .iter()
                        .find(|line| line.starts_with(PRESERVE_UNSAFE))
                    {
                        return Err(io::Error::other(format!("{reason}, repeat install --diff")));
                    }
                    return Err(io::Error::other("review changed, repeat install --diff"));
                }
                Approval::Reviewed(_) => {
                    for message in &mut self.changes {
                        if message.starts_with("review ") {
                            *message = message.replacen("review ", "apply ", 1);
                        }
                    }
                }
                _ if self.preview => self.changes.push(format!(
                    "To apply reviewed changes use --adopt {digest} with the same selection"
                )),
                _ => self
                    .changes
                    .push("preserved edited files, review with install --diff".into()),
            }
        }
        if self.preview {
            return Ok(());
        }
        for change in &self.actions {
            if Snapshot::inspect(&change.path)? != change.before {
                return Err(io::Error::other("target changed after review"));
            }
        }
        for change in std::mem::take(&mut self.actions) {
            if !change.adopt || reviewed {
                self.commit(change, None)?;
            }
        }
        Ok(())
    }
}
