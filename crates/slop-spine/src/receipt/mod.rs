use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["spine", "receipt"],
    flags: &[("run", 1)],
}];
use crate::{Result, candidate, digest, lock::Session, profile::Hook};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize, Deserialize, Debug)]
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
    pub fn check(&self, s: &Session, kind: &str, id: &str) -> Result<()> {
        if (matches!(kind, "gate" | "bench") && self.run != s.launch.run)
            || self.kind != kind
            || self.owner != s.binding()
            || self.candidate != id
        {
            return Err(format!("foreign {kind} record"));
        }
        if self.code != 0 {
            return Err(format!("failed {kind} record"));
        }
        if kind == "gate" && s.settings.profile.stability == "high" && self.depth != "mutation" {
            return Err("gate requires mutation depth".into());
        }
        if matches!(kind, "tester" | "recheck")
            && (self.run == s.launch.run || !s.launch.proof_runs.contains(&self.run))
        {
            return Err("proof must be from an independent proof session".into());
        }
        Ok(())
    }
}
pub fn hook(s: &Session, kind: &str, hook: &Hook, depth: &str) -> Result<serde_json::Value> {
    let c = candidate::current(s)?;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    candidate::checkout(s, &c, dir.path())?;
    let (cmd, args) = hook.command.split_first().ok_or("missing hook command")?;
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
    record.check(s, kind, &c.id)?;
    Ok(serde_json::json!(record))
}
pub fn accept(s: &Session, kind: &str, run: &str) -> Result<serde_json::Value> {
    if !matches!(kind, "tester" | "recheck") || !crate::valid_id(run) {
        return Err("expected tester or recheck and a proof Run".into());
    }
    let proof: Record = s.load(&format!("proof-{run}-{kind}.json"))?;
    let c = candidate::current(s)?;
    if proof.run != run || run == s.launch.run || !s.launch.proof_runs.iter().any(|r| r == run) {
        return Err("foreign proof Run".into());
    }
    if proof.candidate != c.id || proof.owner != s.binding() || proof.kind != kind {
        return Err("foreign proof receipt".into());
    }
    s.save(&format!("{kind}.json"), &proof)?;
    proof.check(s, kind, &c.id)?;
    Ok(serde_json::json!(proof))
}
