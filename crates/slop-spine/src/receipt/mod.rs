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
use crate::{Result, candidate, digest, lock::Session, profile::Hook};
use serde::{Deserialize, Serialize};
use slop_core::api::{lock::Lock, process};
use std::fs;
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

pub(crate) fn private_root(s: &Session) -> Result<PathBuf> {
    // The launcher sets TMPDIR inside the source checkout. Node searches all parents.
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("missing HOME")?);
    let root = gate_root(&home, &s.launch.task)?;
    let owned = |path: &Path, mask| {
        path.symlink_metadata().is_ok_and(|m| {
            m.is_dir() && m.uid() == rustix::process::getuid().as_raw() && m.mode() & mask == 0
        })
    };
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
    if !owned(&root, 0o077) {
        return Err("unsafe gate directory".into());
    }
    // A package or config here would affect every copy below this root.
    for entry in fs::read_dir(&root).map_err(|e| e.to_string())? {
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
    Ok(root)
}

/// Removes the copies of killed gates. Repositories with the same task name share the folder, so
/// only the lock inside a copy tells whether its gate still runs.
fn clean(root: &Path) -> Result<()> {
    for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
        let run = entry.map_err(|e| e.to_string())?.path();
        let lock = run.join(LOCK);
        // A copy without a lock comes from an older version and goes with the workspace.
        if lock.symlink_metadata().is_err() {
            continue;
        }
        if let Ok(_ended) = Lock::acquire(&lock)
            && let Err(e) = fs::remove_dir_all(&run)
        {
            eprintln!("left {}: {e}", run.display());
        }
    }
    Ok(())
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
    if ship::git(copy, &["write-tree"])? != tree {
        return Err(changed.into());
    }
    // A fresh index sees edits even when setup has marked files assume-unchanged.
    let git = |args: &[&str]| {
        ship::output(
            ship::child(copy, "git")?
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
            .env_remove("NODE_PATH")
            .env_remove("SLOPMEISTER_SESSION_WORKSPACE")
            .env_remove("INIT_CWD")
            .env_remove("OLDPWD");
        let remaining = Duration::from_secs(hook.timeout_s).saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Err("gate setup exhausted the gate timeout".to_string());
        }
        process::run(child.args(args), remaining, 1024 * 1024).map_err(|e| {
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
        gate_dir(s)
            .and_then(|(dir, _lock)| run_gate(s, &c, hook, dir.path()))
            .map_err(|e| crate::gate::failure(s, &c, &e, None))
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
        let message = format!("{e} ({phase} exit {}). Inspect slop spine explain and retry slop spine {kind} after fixing the cause.", record.code);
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
    Err("expected tester or recheck, see slop spine receipt --help".into())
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
        .ok_or("supply --candidate from slop candidate status in the owner workspace")?;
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
            "next":format!("slop spine receipt {kind} --run {run}")}),
        );
    }
    Err("unknown candidate, check slop candidate status in the owner's worktree".into())
}

pub fn accept(s: &Session, args: &clap::ArgMatches) -> Result<serde_json::Value> {
    let kind = kind(args)?;
    let run = crate::arg(args, "run")
        .ok_or("supply --run from the confirmed proof launch, or see slop spine receipt --help")?;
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
