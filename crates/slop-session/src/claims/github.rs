use crate::plots;
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, state};
use slop_spine::ship::{child, git, output};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::LazyLock,
};

static GITHUB_REMOTE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"^(?:git@github\.com:|https://github\.com/)([A-Za-z0-9_-][A-Za-z0-9_.-]*/[A-Za-z0-9_-][A-Za-z0-9_.-]*?)(?:\.git)?$",
    )
    .unwrap()
});

pub const CLAIM: &str = "agent:claimed";

pub struct Repo {
    pub root: PathBuf,
    pub name: String,
    pub remote: String,
    common: PathBuf,
}

pub fn labels(issue: &Value) -> Result<Vec<&str>, String> {
    if !matches!(issue["state"].as_str(), Some("open" | "closed"))
        || issue.get("pull_request").is_some()
    {
        return Err("invalid issue".into());
    }
    issue["labels"]
        .as_array()
        .ok_or("invalid issue labels")?
        .iter()
        .map(|l| {
            l.as_str()
                .or_else(|| l["name"].as_str())
                .ok_or_else(|| "invalid label".to_string())
        })
        .collect()
}

impl Repo {
    pub fn open(path: &Path) -> Result<Self, String> {
        let root = path.canonicalize().map_err(|_| "missing repository")?;
        let remote = git(&root, &["remote", "get-url", "--all", "origin"])
            .map_err(|_| "repository origin missing")?;
        let name = GITHUB_REMOTE
            .captures(&remote)
            .ok_or("one explicit GitHub repository required")?[1]
            .to_ascii_lowercase();
        if remote != git(&root, &["remote", "get-url", "--push", "--all", "origin"])? {
            return Err("repository destinations disagree".into());
        }
        let common = PathBuf::from(git(
            &root,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?);
        if root != Path::new(&git(&root, &["rev-parse", "--show-toplevel"])?)
            || common.canonicalize().map_err(|_| "invalid repository")? != common
        {
            return Err("invalid repository root".into());
        }
        Ok(Self {
            root,
            remote,
            name,
            common,
        })
    }
    pub fn lock(&self, id: u64) -> Result<Lock, String> {
        let dir = self.common.join("slopmeister-claims");
        if id == 0 || dir.is_symlink() {
            return Err("invalid claim lock".into());
        }
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&dir)
            .map_err(|_| "claim lock unavailable")?;
        Lock::acquire(&dir.join(format!("{id}.lock"))).map_err(|_| "issue busy or unsafe".into())
    }
    pub fn call(&self, method: &str, endpoint: &str, fields: &[&str]) -> Result<Value, String> {
        let mut cmd = child(&self.root, "gh")?;
        cmd.args([
            "api",
            "--hostname",
            "github.com",
            "-X",
            method,
            &format!("repos/{}/{endpoint}", self.name),
        ]);
        for field in fields {
            cmd.args(["-f", field]);
        }
        let raw = output(&mut cmd)?;
        if raw.is_empty() && method == "DELETE" {
            return Ok(Value::Null);
        }
        serde_json::from_str(&raw).map_err(|_| "invalid GitHub reply".into())
    }
    pub fn issue(&self, id: u64) -> Result<Value, String> {
        let item = self.call("GET", &format!("issues/{id}"), &[])?;
        if item["number"] != id {
            return Err("wrong issue returned".into());
        }
        labels(&item)?;
        Ok(item)
    }
    pub fn pages(&self, endpoint: &str) -> Result<Vec<Value>, String> {
        let mut result = Vec::new();
        for page in 1..=1000 {
            let v = self.call("GET", &format!("{endpoint}?per_page=100&page={page}"), &[])?;
            let rows = v.as_array().ok_or("invalid GitHub list")?;
            result.extend_from_slice(rows);
            if rows.len() < 100 {
                return Ok(result);
            }
        }
        Err("incomplete GitHub list".into())
    }
    pub fn records(&self) -> Result<Vec<Value>, String> {
        let mut records = Vec::new();
        let mut entries = vec![(
            self.common.clone(),
            self.common
                .parent()
                .ok_or("invalid common directory")?
                .to_owned(),
        )];
        let linked = self.common.join("worktrees");
        if linked.is_symlink() {
            return Err("unsafe worktrees metadata".into());
        }
        if linked.try_exists().map_err(|e| e.to_string())? {
            for entry in fs::read_dir(linked).map_err(|e| e.to_string())? {
                let path = entry.map_err(|e| e.to_string())?.path();
                if path.is_symlink() {
                    return Err("unsafe worktree metadata".into());
                }
                let gitdir = fs::read_to_string(path.join("gitdir"))
                    .map_err(|_| "invalid worktree metadata")?;
                let ws = Path::new(gitdir.trim_end())
                    .parent()
                    .ok_or("invalid worktree path")?
                    .to_owned();
                entries.push((path, ws));
            }
        }
        for (dir, ws) in entries {
            let config = dir.join("slopmeister-config");
            let path = config.join("issue.json");
            if config.is_symlink() || path.is_symlink() {
                return Err("unsafe issue evidence".into());
            }
            if !path.try_exists().map_err(|e| e.to_string())? {
                continue;
            }
            let receipt: Value = state::load(&path).map_err(|_| "unreadable issue receipt")?;
            if receipt["repository"] != self.name
                || receipt["workspace"] != json!(ws)
                || !receipt["issue"].as_u64().is_some_and(|n| n > 0)
            {
                return Err("foreign issue receipt".into());
            }
            match receipt["phase"].as_str() {
                Some("pending" | "claimed" | "abandoning" | "closing") => records.push(receipt),
                Some("closed" | "released") => (),
                _ => return Err("invalid claim phase".into()),
            }
        }
        Ok(records)
    }

    pub fn backlog(&self, plot: &str) -> Result<Value, String> {
        if plots::get(plot)?["target"]["tasks"].as_str() != Some("github") {
            return Err("requires GitHub planet".into());
        }
        let records = self.records()?;
        let mut issues = Vec::new();
        for item in self.pages("issues")? {
            if item.get("pull_request").is_some() {
                continue;
            }
            let id = item["number"].as_u64().ok_or("missing issue number")?;
            let names = labels(&item)?;
            let owners: Vec<_> = records.iter().filter(|r| r["issue"] == id).collect();
            let claimed = names.contains(&CLAIM);
            let owned = claimed || !owners.is_empty();
            let deps = self.pages(&format!("issues/{id}/dependencies/blocked_by"))?;
            let blockers: Vec<_> = deps
                .iter()
                .filter(|v| v["state"] == "open")
                .map(|v| v.get("html_url").unwrap_or(&v["number"]))
                .collect();
            let blocked = names.contains(&"blocked") || !blockers.is_empty();
            let unknown = owners.len() > 1
                || owners
                    .iter()
                    .any(|r| !claimed || r["phase"] != "claimed" || r["delivery"].is_null());
            let category = if item["state"] == "closed" {
                "closed"
            } else if unknown {
                "unknown"
            } else if blocked {
                "blocked"
            } else if owned {
                "claimed"
            } else {
                "available"
            };
            issues.push(json!({"number":id,"title":item["title"],"category":category,"owned":owned,"blocked":blocked,"blocked_by":blockers,"recommend":category=="available","priority":names.contains(&"priority:high")}));
        }
        Ok(json!({"repository":self.name,"issues":issues,"warnings":[]}))
    }
}
