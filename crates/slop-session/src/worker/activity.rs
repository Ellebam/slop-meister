use regex::Regex;
use rustix::fs::OFlags;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use slop_core::api::{hex, process, state, validate};
use std::os::unix::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    process::Command,
    sync::LazyLock,
    time::Duration,
};

static OWNER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(host:[a-z0-9][a-z0-9-]{0,63}|bot:[A-Za-z0-9][A-Za-z0-9_-]{0,63}|run:run_[a-zA-Z0-9_-]{1,128})$",
    )
    .unwrap()
});

const MAX_FILES: usize = 50000;
const MAX_NOTES: usize = 1 << 20;
fn own(m: &fs::Metadata) -> bool {
    m.uid() == rustix::process::getuid().as_raw()
}

pub(crate) fn head(ws: &Path) -> Option<String> {
    let file = ws.join(format!("{}-NOTES.md", ws.file_name()?.to_str()?));
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(file)
        .ok()?;
    let m = f.metadata().ok()?;
    if !m.is_file() || !own(&m) {
        return None;
    }
    let mut bytes = vec![];
    f.take(MAX_NOTES as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > MAX_NOTES {
        bytes.truncate(bytes.iter().rposition(|b| *b == b'\n').map_or(0, |p| p + 1))
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub(crate) fn values<'a>(head: &'a str, prefix: &str) -> Vec<&'a str> {
    head.lines()
        .filter_map(|line| {
            let line = line.trim();
            let plain = ["- ", "* ", "+ "]
                .iter()
                .find_map(|p| line.strip_prefix(p))
                .unwrap_or(line);
            plain.strip_prefix(prefix).map(str::trim)
        })
        .collect()
}
pub(crate) fn owner(head: &str) -> Option<&str> {
    let owners = values(head, "Context recovery owner:");
    let [address] = owners.as_slice() else {
        return None;
    };
    OWNER.is_match(address).then_some(*address)
}

fn git(ws: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    let mut cmd = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.as_bytes().starts_with(b"GIT_") {
            cmd.env_remove(name);
        }
    }
    cmd.current_dir(ws)
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(args);
    let out = process::run(&mut cmd, Duration::from_secs(3), 8 << 20)?;
    if out.code == 1 && args[0] == "rev-parse" && out.stderr.is_empty() {
        return Ok(vec![]);
    }
    if out.code != 0 || !out.stderr.is_empty() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(out.stdout)
}

#[derive(Default)]
struct Activity {
    digest: Sha256,
    files: usize,
    work: u64,
    pending: Vec<PathBuf>,
}

fn stamp(meta: &fs::Metadata, work: bool) -> u64 {
    let mtime = meta.mtime() * 1000 + meta.mtime_nsec() / 1000000;
    let ctime = meta.ctime() * 1000 + meta.ctime_nsec() / 1000000;
    if work { mtime.max(ctime) } else { mtime }
        .try_into()
        .unwrap_or(0)
}

fn note(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|s| s.as_bytes().ends_with(b"-NOTES.md"))
}

impl Activity {
    fn count(&mut self) -> io::Result<()> {
        self.files += 1;
        if self.files > MAX_FILES {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        Ok(())
    }
    fn file(&mut self, path: &Path, meta: Option<&fs::Metadata>, now: u64) {
        self.digest.update(path.as_os_str().as_bytes());
        self.digest.update([0]);
        self.digest
            .update(meta.map_or(0, MetadataExt::mode).to_le_bytes());
        if let Some(m) = meta.filter(|m| own(m) && (m.is_file() || m.is_symlink())) {
            let t = stamp(m, true);
            if t <= now {
                self.work = self.work.max(t)
            }
        }
    }

    fn repository(&mut self, ws: &Path, now: u64) -> io::Result<()> {
        let index = git(ws, &["ls-files", "-z", "--stage"])?;
        let others = git(ws, &["ls-files", "-z", "--others", "--exclude-standard"])?;
        self.digest.update(Sha256::digest(&index));
        let head = git(ws, &["rev-parse", "-q", "--verify", "HEAD^{commit}"])?;
        self.digest.update(&head);
        if !head.is_empty()
            && let Ok(log) = git(
                ws,
                &[
                    "log",
                    "-g",
                    "-1",
                    "--no-show-signature",
                    "--format=%gD",
                    "--date=unix",
                    "HEAD",
                ],
            )
            && let Some(t) = std::str::from_utf8(&log)
                .ok()
                .and_then(|v| {
                    v.trim()
                        .strip_prefix("HEAD@{")?
                        .strip_suffix('}')?
                        .parse::<u64>()
                        .ok()?
                        .checked_mul(1000)
                })
                .filter(|n| *n <= now)
        {
            self.work = self.work.max(t)
        }
        // Many files share a folder, so each folder is resolved once.
        let mut folders = BTreeMap::new();
        let gone = |e: &io::Error| {
            matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            )
        };
        for (data, tracked) in [(&index, true), (&others, false)] {
            for entry in data.split(|b| *b == 0).filter(|e| !e.is_empty()) {
                self.count()?;
                let name = if tracked {
                    entry
                        .splitn(2, |b| *b == b'\t')
                        .nth(1)
                        .ok_or(io::ErrorKind::InvalidData)?
                } else {
                    entry
                };
                let relative = Path::new(std::ffi::OsStr::from_bytes(name));
                if !relative
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
                {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                if relative.components().count() == 1 && note(relative) {
                    continue;
                }
                let path = ws.join(relative);
                let parent = path.parent().ok_or(io::ErrorKind::InvalidData)?;
                let real = match folders.get(parent) {
                    Some(real) => *real,
                    None => {
                        let real = match parent.canonicalize() {
                            Ok(dir) => dir == parent,
                            Err(e) if gone(&e) => false,
                            Err(e) => return Err(e),
                        };
                        folders.insert(parent.to_owned(), real);
                        real
                    }
                };
                let meta = match real.then(|| path.symlink_metadata()) {
                    Some(Ok(m)) => Some(m),
                    Some(Err(e)) if !gone(&e) => return Err(e),
                    _ => None,
                };
                self.file(&path, meta.as_ref(), now);
                if tracked
                    && entry.starts_with(b"160000 ")
                    && meta.is_some_and(|m| m.is_dir())
                    && path.join(".git").try_exists()?
                {
                    self.pending.push(path)
                }
            }
        }
        Ok(())
    }
    fn directory(&mut self, ws: &Path, now: u64) -> io::Result<()> {
        let mut queue = vec![ws.to_owned()];
        while let Some(dir) = queue.pop() {
            let mut paths = Vec::new();
            for entry in fs::read_dir(dir)? {
                self.count()?;
                paths.push(entry?.path());
            }
            paths.sort();
            for p in paths {
                let m = p.symlink_metadata()?;
                if m.is_dir() {
                    if !p.file_name().unwrap().as_bytes().starts_with(b".") {
                        queue.push(p)
                    }
                } else if p.parent() != Some(ws) || !note(&p) {
                    self.file(&p, Some(&m), now)
                }
            }
        }
        Ok(())
    }
}
fn git_text(ws: &Path, args: &[&str]) -> Option<String> {
    let bytes = git(ws, args).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn session(ws: &Path) -> Option<Value> {
    let dir = if ws.join(".git").is_symlink() {
        return None;
    } else if ws.join(".git").try_exists().ok()? {
        PathBuf::from(git_text(ws, &["rev-parse", "--absolute-git-dir"])?)
            .join("slopmeister-config")
    } else {
        ws.join(".slopmeister-config")
    };
    crate::workspace::private(&dir).ok()?;
    let saved: Value = state::load(&dir.join("state.json")).ok()?;
    (saved["version"] == 3 && saved["worktree"] == json!(ws)).then_some(saved)
}

fn ci_target(ws: &Path, saved: &Value) -> Option<Value> {
    if saved["directory"] != false || !saved["proof_owner"].is_null() {
        return None;
    }
    let ship = &saved["ship_target"];
    let remote = ship["remote"].as_str().filter(|s| !s.is_empty())?;
    let local_branch = ship["branch"].as_str().filter(|s| !s.is_empty())?;
    if git_text(ws, &["remote", "get-url", "--push", "--all", "origin"]).as_deref() != Some(remote)
        || git_text(ws, &["branch", "--show-current"]).as_deref() != Some(local_branch)
    {
        return None;
    }
    let head = git_text(ws, &["rev-parse", "-q", "--verify", "HEAD^{commit}"])?;
    if !validate::is_git_sha(&head) {
        return None;
    }
    let branch = ship["push"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(local_branch);
    let (provider, host, project) = super::ci::parse_remote(remote)?;
    // An order for one session opens its delivery only. CI writes follow the plot.
    let shipping = crate::workspace::plot_shipping(saved) == "allow";
    Some(json!({
        "provider": provider,
        "host": host,
        "project": project,
        "branch": branch,
        "head": head,
        "shipping": shipping,
    }))
}

pub(super) fn read(ws: &Path, now: u64) -> io::Result<Value> {
    let mut a = Activity::default();
    if ws.canonicalize()? != ws || !own(&ws.symlink_metadata()?) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    a.pending.push(ws.to_owned());
    let mut notes = Vec::new();
    for entry in fs::read_dir(ws)? {
        a.count()?;
        let p = entry?.path();
        if note(&p) {
            notes.push(p)
        }
    }
    let notes_at = if let [p] = notes.as_slice() {
        let m = p.symlink_metadata()?;
        let t = stamp(&m, false);
        (m.is_file() && own(&m) && t > 0 && t <= now).then_some(t)
    } else {
        None
    };
    let repos = ws.join(".slopmeister-repos");
    if repos.is_symlink() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if repos.try_exists()? {
        for entry in fs::read_dir(repos)? {
            a.count()?;
            let dir = entry?.path();
            if dir.join(".git").try_exists()? {
                a.pending.push(dir)
            }
        }
        a.pending.sort();
    }
    while let Some(dir) = a.pending.pop() {
        if dir.canonicalize()? != dir || !own(&dir.symlink_metadata()?) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if dir.join(".git").try_exists()? {
            a.repository(&dir, now)?
        } else {
            a.directory(&dir, now)?
        }
    }
    let saved = session(ws).unwrap_or_default();
    // Without any notes file the worker waits for nothing. Notes that cannot be read stay unknown.
    let text = head(ws).or_else(|| notes.is_empty().then(String::new));
    // The outer option is a failed read of the notes, the inner one a worker that waits for nothing.
    let waiting = text.as_deref().map(|h| {
        values(h, "Waiting on:")
            .into_iter()
            .find(|reason| !reason.eq_ignore_ascii_case("none"))
    });
    let waiting_on = waiting.flatten().map(|line| {
        line.chars()
            .filter(|c| !c.is_control())
            .take(1000)
            .collect::<String>()
    });
    let task = saved["task"].as_str().filter(|s| crate::plots::name(s));
    Ok(
        json!({"notesAt":notes_at,"workAt":(a.work>0).then_some(a.work),"removed":hex::encode(&a.digest.finalize()),
        "owner":text.as_deref().and_then(owner),"waiting":waiting.map(|line| line.is_some()),"waitingOn":waiting_on,"ci":ci_target(ws, &saved),"release":saved["release"],"task":task,"taken":saved["taken"]}),
    )
}
