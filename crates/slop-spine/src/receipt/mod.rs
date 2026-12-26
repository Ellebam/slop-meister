use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["spine", "receipt"],
    flags: &[
        ("run", 1),
        ("candidate", 1),
        ("verdict", 1),
        ("evidence-file", 1),
    ],
}];
pub(crate) mod carry;
use crate::{Result, candidate, digest, gate::place::Places, lock::Session, profile::Hook};
use serde::{Deserialize, Serialize};
use slop_core::api::{lock::Lock, process};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub kind: String,
    pub owner: String,
    pub candidate: String,
    pub code: i32,
    pub output: String,
    pub run: String,
    pub depth: String,
    pub at: i64,
}
impl Record {
    pub(crate) fn require(s: &Session, kind: &str, id: &str) -> Result<()> {
        let r: Self = s.load(&format!("{kind}.json"))?;
        r.check(s, kind, id)?;
        if matches!(kind, "tester" | "recheck")
            && s.load::<Self>(&format!("proof-{}-{kind}.json", r.run))? != r
        {
            return Err("proof changed since pickup".into());
        }
        Ok(())
    }

    pub fn check(&self, s: &Session, kind: &str, id: &str) -> Result<()> {
        self.validate(s, kind, id)?;
        self.success()
    }

    fn success(&self) -> Result<()> {
        if self.code != 0 {
            return Err(format!("failed {} record", self.kind));
        }
        Ok(())
    }

    fn validate(&self, s: &Session, kind: &str, id: &str) -> Result<()> {
        if (matches!(kind, "gate" | "bench") && self.run != s.launch.run)
            || self.kind != kind
            || self.owner != s.binding()
            || self.candidate != id
        {
            return Err(format!("foreign {kind} record"));
        }
        if kind == "gate" && s.settings.profile.stability == "high" && self.depth != "mutation" {
            return Err("gate requires mutation depth".into());
        }
        if matches!(kind, "tester" | "recheck")
            && (self.depth != "independent"
                || !crate::valid_id(&self.run)
                || self.run == s.launch.run
                || !s.launch.proof_runs.contains(&self.run))
        {
            return Err("proof must be from an independent proof session".into());
        }
        Ok(())
    }
}
pub fn gate_root(home: &Path, task: &str) -> Result<PathBuf> {
    if !crate::valid_id(task) {
        return Err("invalid gate task".into());
    }
    // Bound the parent path for tools that create Unix sockets under TMPDIR.
    // Task names never contain a dot, so the digest form cannot match a short name.
    // Keep to [A-Za-z0-9_.-], because some project checks refuse other path characters.
    let name = if task.len() > 20 {
        format!(".{}", &digest(task)[..16])
    } else {
        task.into()
    };
    Ok(home.join(format!(".slop-gate-{name}")))
}

/// The folder that versions before #299 used for a long task name.
pub fn legacy_gate_root(home: &Path, task: &str) -> Result<Option<PathBuf>> {
    let root = gate_root(home, task)?;
    let name = root.file_name().and_then(|v| v.to_str());
    let digest = name.and_then(|v| v.strip_prefix(".slop-gate-."));
    Ok(digest.map(|digest| home.join(format!(".slop-gate-~{digest}"))))
}

const RUN: &str = ".run-";
const LOCK: &str = "lock";

fn owned(path: &Path, mask: u32) -> bool {
    path.symlink_metadata().is_ok_and(|m| {
        m.is_dir() && m.uid() == rustix::process::getuid().as_raw() && m.mode() & mask == 0
    })
}

pub(crate) fn private_root(s: &Session) -> Result<PathBuf> {
    // The launcher sets TMPDIR inside the source checkout. Node searches all parents.
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("missing HOME")?);
    let root = gate_root(&home, &s.launch.task)?;
    if !owned(&home, 0o022)
        || home.canonicalize().as_ref().ok() != Some(&home)
        || root.starts_with(s.repo())
    {
        return Err("unsafe gate home or root inside workspace".into());
    }
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&root)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(format!(
            "cannot create private gate directory {}: {e}",
            root.display()
        ));
    }
    // A package or config here would affect every copy below this root.
    check_root(&root)?;
    Ok(root)
}

/// Accepts only a private folder that holds nothing but gate copies and failure logs.
fn check_root(root: &Path) -> Result<()> {
    if !owned(root, 0o077) {
        return Err("unsafe gate directory".into());
    }
    for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        if !(ty.is_dir() && name.starts_with(RUN)
            || ty.is_file() && name.starts_with("failure-") && name.ends_with(".log"))
        {
            return Err(format!(
                "unexpected entry in gate directory {}",
                root.display()
            ));
        }
    }
    Ok(())
}

/// The copies in a gate folder that have a lock. A copy without one comes from an older version and
/// goes with the workspace.
fn locked_runs(root: &Path) -> Result<Vec<PathBuf>> {
    let mut runs = Vec::new();
    for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
        let run = entry.map_err(|e| e.to_string())?.path();
        if run.join(LOCK).symlink_metadata().is_ok() {
            runs.push(run);
        }
    }
    Ok(runs)
}

/// Deletes a folder that can hold read-only folders, such as a module cache.
pub(crate) fn remove_tree(root: &Path) -> Result<()> {
    // The removal itself names what stays in the way.
    let _ = make_writable(root, None);
    match fs::remove_dir_all(root) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn discard(run: &Path) {
    if let Err(e) = remove_tree(run) {
        eprintln!("left {}: {e}", run.display());
    }
}

/// Removes the copies of killed gates. Repositories with the same task name share the folder, so
/// only the lock inside a copy tells whether its gate still runs.
fn clean(root: &Path) -> Result<()> {
    for run in locked_runs(root)? {
        if let Ok(_ended) = Lock::acquire(&run.join(LOCK)) {
            discard(&run);
        }
    }
    Ok(())
}

/// Deletes the gate folder of a removed workspace, unless a gate still runs in it or it holds other
/// files.
pub fn remove_gate_root(root: &Path) -> Result<()> {
    check_root(root)?;
    let mut ended = Vec::new();
    for run in locked_runs(root)? {
        let lock = Lock::acquire(&run.join(LOCK));
        ended.push(lock.map_err(|e| format!("a gate may still run in it: {e}"))?);
    }
    remove_tree(root)
}

fn make_writable_fd(
    fd: &rustix::fd::OwnedFd,
    display: &Path,
    uid: u32,
    expected_id: Option<(u64, u64)>,
    depth: usize,
) -> Result<()> {
    use rustix::fs::{Dir, Mode, OFlags, fchmod, fstat, openat};
    use rustix::io::Errno;

    if depth > 128 {
        return Err(format!(
            "directory nesting too deep before removal: {}",
            crate::gate::sanitize(&display.to_string_lossy())
        ));
    }
    let st = fstat(fd).map_err(|e| {
        format!(
            "cannot inspect {} before removal: {}",
            crate::gate::sanitize(&display.to_string_lossy()),
            crate::gate::sanitize(&e.to_string())
        )
    })?;
    if let Some((dev, ino)) = expected_id
        && (st.st_dev as u64, st.st_ino as u64) != (dev, ino)
    {
        return Err("workspace replaced".into());
    }
    let mode = (st.st_mode as u32) & 0o7777;
    if mode & 0o700 != 0o700 {
        if st.st_uid != uid {
            return Err(format!(
                "cannot make directory owned by another user writable before removal: {}",
                crate::gate::sanitize(&display.to_string_lossy())
            ));
        }
        let target = Mode::from_raw_mode((mode | 0o700) as _);
        fchmod(fd, target).map_err(|e| {
            format!(
                "cannot make {} writable before removal: {}",
                crate::gate::sanitize(&display.to_string_lossy()),
                crate::gate::sanitize(&e.to_string())
            )
        })?;
    }
    let mut names = Vec::new();
    let mut reader = Dir::read_from(fd).map_err(|e| {
        format!(
            "cannot inspect {} before removal: {}",
            crate::gate::sanitize(&display.to_string_lossy()),
            crate::gate::sanitize(&e.to_string())
        )
    })?;
    for entry in &mut reader {
        let entry = entry.map_err(|e| {
            format!(
                "cannot inspect workspace entry in {}: {}",
                crate::gate::sanitize(&display.to_string_lossy()),
                crate::gate::sanitize(&e.to_string())
            )
        })?;
        let name = entry.file_name();
        if name.to_bytes() == b"." || name.to_bytes() == b".." {
            continue;
        }
        if entry.file_type() == rustix::fs::FileType::Directory
            || entry.file_type() == rustix::fs::FileType::Unknown
        {
            names.push(name.to_owned());
        }
    }
    drop(reader);
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    for name in names {
        let child_path = display.join(OsStr::from_bytes(name.as_bytes()));
        match openat(fd, name.as_c_str(), flags, Mode::empty()) {
            Ok(child_fd) => make_writable_fd(&child_fd, &child_path, uid, None, depth + 1)?,
            Err(Errno::NOTDIR | Errno::LOOP | Errno::NOENT) => continue,
            Err(e) => {
                return Err(format!(
                    "cannot inspect {} before removal: {}",
                    crate::gate::sanitize(&child_path.to_string_lossy()),
                    crate::gate::sanitize(&e.to_string())
                ));
            }
        }
    }
    Ok(())
}

pub fn make_writable(root: &Path, expected_id: Option<(u64, u64)>) -> Result<()> {
    use rustix::fs::{Mode, OFlags, open};

    let uid = rustix::process::getuid().as_raw();
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = open(root, flags, Mode::empty()).map_err(|e| {
        format!(
            "cannot inspect {} before removal: {}",
            crate::gate::sanitize(&root.to_string_lossy()),
            crate::gate::sanitize(&e.to_string())
        )
    })?;
    make_writable_fd(&fd, root, uid, expected_id, 0)
}

fn gate_dir(s: &Session) -> Result<(tempfile::TempDir, Lock)> {
    let root = private_root(s)?;
    clean(&root)?;
    let dir = tempfile::Builder::new()
        .prefix(RUN)
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)
        .map_err(|e| e.to_string())?;
    // The lock gets its name only when it is held, so no other gate takes this copy for a dead one.
    let new = dir.path().join("lock.new");
    let lock = Lock::acquire(&new).map_err(|e| e.to_string())?;
    fs::rename(new, dir.path().join(LOCK)).map_err(|e| e.to_string())?;
    Ok((dir, lock))
}

fn verify_setup(s: &Session, tree: &str, copy: &Path, index: &Path) -> Result<()> {
    use crate::ship;
    let changed = "gate setup changed the frozen tree";
    if ship::output(ship::git_command(copy)?.arg("write-tree"))? != tree {
        return Err(changed.into());
    }
    // A fresh index sees edits even when setup has marked files assume-unchanged.
    let git = |args: &[&str]| {
        ship::output(
            ship::git_command(copy)?
                .env("GIT_INDEX_FILE", index)
                .args([
                    "-c",
                    "core.fsmonitor=false",
                    "-c",
                    "core.untrackedCache=false",
                ])
                .args(args),
        )
    };
    git(&["read-tree", tree])?;
    if let Some(slot) = &s.launch.allocation {
        // Git refuses to exclude an ignored path, and add skips that path anyway.
        let ignored = git(&[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--",
            slot,
        ])?;
        if ignored.is_empty() {
            git(&["add", "-A", "--", ".", ":(exclude,top,literal).slot.env"])?;
        } else {
            git(&["add", "-A", "--", "."])?;
        }
    } else {
        git(&["add", "-A", "--", "."])?;
    }
    if git(&["write-tree"])? != tree {
        return Err(changed.into());
    }
    // checkout validates the allocation name and stages this one private file. A Git filter can
    // change it, so compare it after the last Git call.
    if let Some(slot) = &s.launch.allocation
        && crate::read(&copy.join(slot), true)? != crate::read(&s.repo().join(slot), true)?
    {
        return Err("gate setup changed the slot allocation".into());
    }
    Ok(())
}

fn run_gate(
    s: &Session,
    c: &candidate::Candidate,
    hook: &Hook,
    dir: &Path,
    places: Option<&Places>,
) -> Result<(&'static str, process::Output)> {
    let copy = dir.join("copy");
    let scratch = dir.join("tmp");
    fs::create_dir(&scratch).map_err(|e| e.to_string())?;
    candidate::checkout(s, c, &copy).map_err(|e| format!("gate checkout: {e}"))?;
    let start = Instant::now();
    let run = |phase: &str, command: &[String]| {
        let (cmd, args) = command.split_first().ok_or("missing hook command")?;
        let mut child = crate::ship::child(&copy, cmd)?;
        if let Some(path) = crate::gate::child_path() {
            child.env("PATH", path);
        }
        child
            .env("PWD", &copy)
            .env("TMPDIR", &scratch)
            .env("TEMP", &scratch)
            .env("TMP", &scratch)
            .envs(places.map(|_| ("SLOP_FULL_TEST", "1")))
            .env_remove("NODE_PATH")
            .env_remove("SLOPMEISTER_SESSION_WORKSPACE")
            .env_remove("INIT_CWD")
            .env_remove("OLDPWD");
        let started = |group| places.map_or(Ok(()), |places| places.save(Some(group)));
        let remaining = Duration::from_secs(hook.timeout_s).saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Err("gate setup exhausted the gate timeout".to_string());
        }
        process::run_group(child.args(args), remaining, 1024 * 1024, started).map_err(|e| {
            if e.kind() == std::io::ErrorKind::FileTooLarge {
                format!("{phase} output exceeded 1 MiB per stream")
            } else {
                format!("cannot run {phase} {cmd}: {e}")
            }
        })
    };
    if let Some(setup) = &hook.setup {
        let out = run("gate setup", setup)?;
        if out.code != 0 {
            return Ok(("gate setup", out));
        }
        verify_setup(s, &c.tree, &copy, &dir.join("index"))
            .map_err(|e| format!("gate setup verification: {e}"))?;
    }
    Ok(("gate", run("gate", &hook.command)?))
}

pub fn hook(s: &Session, kind: &str, hook: &Hook, depth: &str) -> Result<serde_json::Value> {
    let c = candidate::current(s)?;
    let mut record = Record {
        kind: kind.into(),
        owner: s.binding(),
        candidate: c.id.clone(),
        code: 125,
        output: String::new(),
        run: s.launch.run.clone(),
        depth: depth.into(),
        at: crate::now(),
    };
    let file = format!("{kind}.json");
    s.save(&file, &record)?;
    let (phase, out) = if kind == "gate" {
        let places = Places::wait(s, hook)?;
        candidate::current(s)?;
        let start = Instant::now();
        let ran = gate_dir(s).and_then(|(dir, _lock)| {
            let out = run_gate(s, &c, hook, dir.path(), places.as_ref());
            discard(dir.path());
            out
        });
        let code = ran.as_ref().ok().map(|(_, out)| out.code);
        let row = serde_json::json!({"kind": kind, "depth": depth, "exit_code": code});
        crate::cost(s, start.elapsed(), row);
        ran.map_err(|e| crate::gate::failure(s, &c, &e, None))
    } else {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        candidate::checkout(s, &c, dir.path())?;
        let (cmd, args) = hook.command.split_first().ok_or("missing hook command")?;
        let out = process::run(
            crate::ship::child(dir.path(), cmd)?.args(args),
            Duration::from_secs(hook.timeout_s),
            1024 * 1024,
        )
        .map_err(|_| format!("{kind} did not complete"))?;
        Ok((kind, out))
    }?;
    record.code = out.code;
    record.output = digest([out.stdout.as_slice(), out.stderr.as_slice()].concat());
    if c != candidate::current(s)? {
        return Err("candidate changed during hook".into());
    }
    s.save(&file, &record)?;
    record.check(s, kind, &c.id).map_err(|e| {
        let message = format!("{e} ({phase} exit {}). Inspect ikarus spine explain and retry ikarus spine {kind} after fixing the cause.", record.code);
        if kind == "gate" {
            crate::gate::failure(s, &c, &message, Some(&out))
        } else {
            message
        }
    })?;
    Ok(serde_json::json!(record))
}
fn kind(args: &clap::ArgMatches) -> Result<&str> {
    let mut operands = args
        .get_many::<std::ffi::OsString>("operands")
        .into_iter()
        .flatten();
    let value = operands.next().and_then(|v| v.to_str());
    if let Some(kind @ ("tester" | "recheck")) = value
        && operands.next().is_none()
    {
        return Ok(kind);
    }
    Err("expected tester or recheck, see ikarus spine receipt --help".into())
}

pub fn submit(
    args: &clap::ArgMatches,
    run: &str,
    paths: &[std::path::PathBuf],
) -> Result<serde_json::Value> {
    use crate::{arg, read};
    let kind = kind(args)?;
    if arg(args, "run").is_some() || !crate::valid_id(run) {
        return Err("--run is only for pickup in the owner workspace".into());
    }
    let id = arg(args, "candidate")
        .ok_or("supply --candidate from ikarus candidate status in the owner workspace")?;
    let code = match arg(args, "verdict") {
        Some("pass") => 0,
        Some("fail") => 1,
        _ => return Err("supply --verdict pass or --verdict fail".into()),
    };
    let path = std::path::Path::new(
        arg(args, "evidence-file")
            .ok_or("supply --evidence-file with the tester's observations")?,
    );
    let evidence = read(path, true)
        .map_err(|_| "use an owned, private evidence file (mode 600, at most 1 MiB)")?;
    if evidence.trim().is_empty() {
        return Err("empty proof evidence".into());
    }
    for path in paths {
        // The worker can be running its gate or review. Only lock the proof
        // handoff here. Pickup rechecks the candidate under the worker's guard.
        let s = Session::related(path, "proof.guard")?;
        if !s.launch.proof_runs.iter().any(|r| r == run) || s.launch.run == run {
            return Err("unregistered proof Run".into());
        }
        if !s
            .dir
            .join("candidate.json")
            .try_exists()
            .map_err(|e| e.to_string())?
            || s.load::<candidate::Candidate>("candidate.json")?.id != id
        {
            continue;
        }
        let c = candidate::current(&s)?;
        if c.id != id {
            return Err("candidate changed during proof submission".into());
        }
        let proof = Record {
            kind: kind.into(),
            owner: s.binding(),
            candidate: c.id,
            code,
            output: digest(evidence),
            run: run.into(),
            depth: "independent".into(),
            at: crate::now(),
        };
        s.save(&format!("proof-{run}-{kind}.json"), &proof)?;
        return Ok(
            serde_json::json!({"run":run,"kind":kind,"candidate":id,"code":code,
            "next":format!("ikarus spine receipt {kind} --run {run}")}),
        );
    }
    Err("unknown candidate, check ikarus candidate status in the owner's worktree".into())
}

pub fn accept(s: &Session, args: &clap::ArgMatches) -> Result<serde_json::Value> {
    let kind = kind(args)?;
    let run = crate::arg(args, "run").ok_or(
        "supply --run from the confirmed proof launch, or see ikarus spine receipt --help",
    )?;
    if !crate::valid_id(run) || run == s.launch.run || !s.launch.proof_runs.iter().any(|r| r == run)
    {
        return Err("foreign proof Run, launch an independent tester with --proof-for".into());
    }
    let _guard = proof_guard(s)?;
    let proof: Record = s.load(&format!("proof-{run}-{kind}.json")).map_err(|e| {
        format!("{e}, ask the proof session to submit {kind} for the current candidate")
    })?;
    if proof.run != run {
        return Err("foreign proof Run".into());
    }
    proof.validate(s, kind, &candidate::current(s)?.id)?;
    // A verified failure must replace any prior pass and trigger recheck on a fix.
    s.save(&format!("{kind}.json"), &proof)?;
    proof.success().map_err(|e| {
        format!(
            "{e} saved, fix the failure, freeze the corrected candidate and request fresh proof"
        )
    })?;
    Ok(serde_json::json!(proof))
}

pub(crate) fn proof_guard(s: &Session) -> Result<slop_core::api::lock::Lock> {
    slop_core::api::lock::Lock::acquire(&s.dir.join("proof.guard"))
        .map_err(|_| "proof handoff busy or unsafe, check the session and retry".into())
}

#[cfg(test)]
mod tests {
    use super::gate_root;
    use std::path::Path;

    #[test]
    fn gate_root_keeps_short_names_and_digests_long_names() {
        let home = Path::new("/home/u");
        let short = "a".repeat(20);
        assert_eq!(
            gate_root(home, &short).unwrap(),
            home.join(format!(".slop-gate-{short}"))
        );
        let long = gate_root(home, &"a".repeat(21)).unwrap();
        let name = long.file_name().unwrap().to_str().unwrap();
        let digest = name.strip_prefix(".slop-gate-.").unwrap();
        assert!(digest.len() == 16 && digest.bytes().all(|c| c.is_ascii_hexdigit()));
        assert!(gate_root(home, "a.b").is_err());
    }
}
