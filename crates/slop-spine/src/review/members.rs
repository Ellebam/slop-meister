use super::{Result, Session, candidate, digest, snapshot};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

// Ask the pinned launcher to verify Git registration, permissions and backlinks.
// The same check applies when board pickup opens a session outside CLI dispatch.
fn inventory(s: &Session) -> Result<Vec<Value>> {
    crate::ship::workspace(s)?;
    let primary = s.launch.session.as_deref().unwrap_or(s.repo());
    let mut cmd = std::process::Command::new(crate::home()?.release(&s.launch.release));
    if s.guided_claude {
        super::git_env(&mut cmd);
    }
    let text=crate::ship::output(cmd
        .current_dir(s.repo())
        .args(["--json","workspace","repository","status","--workspace"]).arg(primary))
        .map_err(|_|"primary or companion changed, check slop workspace repository status --workspace PRIMARY")?;
    let mut reply: Value =
        serde_json::from_str(&text).map_err(|_| "invalid workspace inventory")?;
    if reply["v"] != 1 || reply["ok"] != true || reply["exit_code"] != 0 {
        return Err("unverified workspace inventory".into());
    }
    serde_json::from_value(reply["result"]["repositories"].take())
        .map_err(|_| "missing repository list".into())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(super) struct Binding {
    repository: String,
    candidate: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    head: String,
}

pub(crate) struct Group {
    pub primary: Session,
    pub current: usize,
}

impl Group {
    pub fn open(s: Session) -> Result<Self> {
        let mut current = 0;
        let mut sessions = Vec::new();
        if s.launch.session.is_some() || s.launch.repositories.is_some() {
            let rows = inventory(&s)?;
            current = rows
                .iter()
                .position(|row| row["worktree"] == serde_json::json!(s.repo()))
                .ok_or("workspace not in verified inventory")?;
            for (index, row) in rows.iter().enumerate() {
                if index == current {
                    continue;
                }
                let path = Path::new(row["worktree"].as_str().ok_or("invalid member")?);
                let member = Session::discover(path, "spine.guard", s.guided_claude)?;
                if member.launch.task != s.launch.task
                    || member.launch.run != s.launch.run
                    || member.launch.release != s.launch.release
                    || member.launch.spine_digest != s.launch.spine_digest
                {
                    return Err("member launch or profile changed".into());
                }
                sessions.push(member);
            }
            let first = if current == 0 { &s } else { &sessions[0] };
            if first.launch.repositories.as_ref() != Some(&rows) {
                return Err("repository members changed".into());
            }
        }
        sessions.insert(current, s);
        let mut iter = sessions.into_iter();
        let mut primary = iter.next().ok_or("missing primary")?;
        primary.companions = iter.collect();
        Ok(Self { primary, current })
    }

    pub(super) fn verify(&self) -> Result<()> {
        if let Some(rows) = &self.primary.launch.repositories
            && inventory(&self.primary)? != *rows
        {
            return Err("repository members changed".into());
        }
        Ok(())
    }
}

impl Session {
    pub(crate) fn members(&self) -> impl Iterator<Item = &Session> {
        std::iter::once(self).chain(&self.companions)
    }

    pub(super) fn bindings(&self, mode: &str) -> Result<Vec<Binding>> {
        let Some(rows) = self.launch.repositories.as_ref().filter(|_| mode != "plan") else {
            return Ok(Vec::new());
        };
        rows.iter()
            .zip(self.members())
            .map(|(row, s)| {
                let head = s.git(&["rev-parse", "HEAD"])?;
                let c = candidate::current(s)
                    .or_else(|error| {
                        // Only a later commit can verify against the frozen base.
                        if s.guided_claude
                            && s.load::<candidate::Candidate>("candidate.json")?.base == head
                        {
                            return Err(error);
                        }
                        candidate::verify(s, &head)
                    })
                    .map_err(|e| format!("{}: {e}, check slop candidate status", s.label()))?;
                Ok(Binding {
                    repository: digest(row.to_string()),
                    candidate: c.id,
                    head: if mode == "end" { head } else { String::new() },
                })
            })
            .collect()
    }

    // Approval and replay use the same subject before and after the operator commits.
    pub(crate) fn review_id(&self, id: &str) -> Result<String> {
        if self.companions.is_empty() {
            return Ok(id.into());
        }
        let members = self.bindings("diff")?;
        if members[0].candidate != id {
            return Err("candidate changed".into());
        }
        Ok(digest(serde_json::json!(members).to_string()))
    }

    pub(super) fn copies(
        &self,
        mode: &str,
        members: &[Binding],
        prompt: &mut String,
        directories: &mut Vec<PathBuf>,
    ) -> Result<Vec<tempfile::TempDir>> {
        let mut copies = Vec::new();
        for (s, b) in self.members().zip(members).skip(1) {
            let mut c = snapshot(s, mode)?;
            if c.id != b.candidate {
                return Err("review subject changed".into());
            }
            c.base = s.git(&["rev-parse", "HEAD"])?;
            let dir = super::private_dir(s.guided_claude)?;
            candidate::checkout(s, &c, dir.path())?;
            prompt.push_str(&format!(
                "\nInclude companion {} at {} (candidate {}) in this verdict.",
                s.label(),
                dir.path().display(),
                c.id
            ));
            if mode == "diff" && s.settings.profile.performance == "high" {
                let bench: crate::receipt::Record = s.load("bench.json")?;
                bench.check(s, "bench", &c.id)?;
                prompt.push_str(&format!(" Check benchmark digest {}.", bench.output));
            }
            directories.push(dir.path().to_owned());
            copies.push(dir);
        }
        Ok(copies)
    }
}
