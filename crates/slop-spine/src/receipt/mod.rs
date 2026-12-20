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
use std::time::Duration;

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
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    candidate::checkout(s, &c, dir.path())?;
    let (cmd, args) = hook.command.split_first().ok_or("missing hook command")?;
    let out = slop_core::api::process::run(
        crate::ship::child(dir.path(), cmd)?.args(args),
        Duration::from_secs(hook.timeout_s),
        1024 * 1024,
    )
    .map_err(|_| format!("{kind} did not complete"))?;
    record.code = out.code;
    record.output = digest([out.stdout, out.stderr].concat());
    if c != candidate::current(s)? {
        return Err("candidate changed during hook".into());
    }
    s.save(&file, &record)?;
    record.check(s, kind, &c.id).map_err(|e| format!(
        "{e} (exit {}). Inspect the pinned command with slop spine explain, reproduce it on the frozen tree and run slop spine {kind} again after fixing the cause.", record.code
    ))?;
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
