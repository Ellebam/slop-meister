use super::*;
use std::collections::HashMap;

impl Context {
    fn cli(&self) -> Cmd {
        let mut cmd = Cmd::new(if self.provider == Provider::Github {
            "gh"
        } else {
            "glab"
        });
        cmd.args(["api", "--hostname", &self.host]);
        cmd
    }
    pub(super) fn api(&self, path: &str, method: &str) -> Result<Value> {
        let out = self.call(self.cli().args(["--method", method, path]))?;
        if out.is_empty() && method == "POST" {
            Ok(Value::Null)
        } else {
            parse(&out)
        }
    }
    pub(super) fn logs(&self, id: u64) -> Result<String> {
        self.call(self.cli().args([
            "--allow-escape-sequences",
            "--method",
            "GET",
            &format!("repos/{}/actions/jobs/{id}/logs", self.project),
        ]))
    }
    pub(super) fn pages(&self, path: &str, key: Option<&str>) -> Result<Vec<Value>> {
        let sep = if path.contains('?') { '&' } else { '?' };
        let mut all = vec![];
        for page in 1..=100 {
            let reply = self.api(&format!("{path}{sep}per_page=100&page={page}"), "GET")?;
            let batch = rows(key.map_or(&reply, |k| &reply[k]))?;
            if batch.len() > 100 {
                return Err(INVALID);
            }
            all.extend_from_slice(batch);
            if batch.len() < 100 {
                return Ok(all);
            }
        }
        Err("provider pagination exceeds the limit")
    }
    pub(super) fn github(&self) -> Result<Run> {
        let root = format!("repos/{}", self.project);
        let prefix = format!("{root}/actions/runs/{}", self.id);
        let repo = self.api(&root, "GET")?;
        let r = self.api(&prefix, "GET")?;
        let project = number(&repo["id"])?;
        if !text(&repo["full_name"])?.eq_ignore_ascii_case(&self.project)
            || number(&r["id"])? != self.id
            || number(&r["repository"]["id"])? != project
            || number(&r["head_repository"]["id"])? != project
        {
            return Err(FOREIGN);
        }
        let default = text(&repo["default_branch"])?;
        if !self.task(text(&r["head_branch"])?, text(&r["head_sha"])?, default)? {
            let head = encode(&format!(
                "{}:{}",
                self.project.split('/').next().unwrap(),
                self.branch
            ));
            let prs = self.pages(&format!("{root}/pulls?state=closed&head={head}"), None)?;
            if r["event"] != "push"
                || prs
                    .iter()
                    .filter(|p| {
                        p["merged_at"].as_str().is_some_and(|s| !s.is_empty())
                            && p["merge_commit_sha"] == r["head_sha"]
                            && p["head"]["ref"] == self.branch
                            && p["head"]["sha"] == self.sha
                            && p["head"]["repo"]["full_name"] == self.project
                            && p["base"]["repo"]["full_name"] == self.project
                            && p["base"]["ref"] == default
                    })
                    .count()
                    != 1
            {
                return Err(FOREIGN);
            }
        }
        let mut jobs = vec![];
        for j in self.pages(&format!("{prefix}/jobs?filter=latest"), Some("jobs"))? {
            jobs.push(Job {
                id: number(&j["id"])?.to_string(),
                name: text(&j["name"])?.into(),
                result: text(if j["conclusion"].is_null() {
                    &j["status"]
                } else {
                    &j["conclusion"]
                })?
                .into(),
                attempt: number(&j["run_attempt"])?,
                native: j,
            });
        }
        Ok(Run {
            prefix,
            jobs,
            url: format!(
                "https://{}/{}/actions/runs/{}",
                self.host, self.project, self.id
            ),
            result: text(if r["conclusion"].is_null() {
                &r["status"]
            } else {
                &r["conclusion"]
            })?
            .into(),
            complete: r["status"] == "completed",
            generation: number(&r["run_attempt"])?,
            stages: vec![],
            status: format!(
                "gh run view {} --repo {}/{}",
                self.id, self.host, self.project
            ),
        })
    }
    fn gitlab_owner(&self, root: &str, project: &Value, r: &Value) -> Result<()> {
        let branch = text(&r["ref"])?;
        static MR: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
            Regex::new("^refs/merge-requests/[0-9]+/(head|merge)$").unwrap()
        });
        let mr = MR.is_match(branch) || r["source"] == "merge_request_event";
        let default = text(&project["default_branch"])?;
        if !mr && self.task(branch, text(&r["sha"])?, default)? {
            return Ok(());
        }
        let filter = if mr { "" } else { "state=merged&" };
        let path = format!(
            "{root}/merge_requests?{filter}source_branch={}",
            encode(&self.branch)
        );
        let mut found = 0;
        for m in self.pages(&path, None)? {
            if m["source_branch"] != self.branch
                || m["sha"] != self.sha
                || m["source_project_id"] != project["id"]
                || m["target_project_id"] != project["id"]
            {
                continue;
            }
            if mr {
                let id = number(&m["iid"])?;
                let pipes = self.pages(&format!("{root}/merge_requests/{id}/pipelines"), None)?;
                if pipes.iter().any(|p| p["id"] == self.id) {
                    if branch != self.branch
                        && branch != format!("refs/merge-requests/{id}/head")
                        && branch != format!("refs/merge-requests/{id}/merge")
                    {
                        return Err(FOREIGN);
                    }
                    found += 1;
                }
            } else if r["source"] == "push"
                && m["state"] == "merged"
                && m["target_branch"] == default
                && ["merge_commit_sha", "squash_commit_sha", "sha"]
                    .iter()
                    .find_map(|k| m[*k].as_str().filter(|s| !s.is_empty()))
                    == r["sha"].as_str()
            {
                found += 1
            }
        }
        if found != 1 {
            return Err(FOREIGN);
        }
        Ok(())
    }
    pub(super) fn gitlab(&self) -> Result<Run> {
        let path = format!("projects/{}", encode(&self.project));
        let p = self.api(&path, "GET")?;
        let root = format!("projects/{}", number(&p["id"])?);
        if !text(&p["path_with_namespace"])?.eq_ignore_ascii_case(&self.project) {
            return Err(FOREIGN);
        }
        let prefix = format!("{root}/pipelines/{}", self.id);
        let r = self.api(&prefix, "GET")?;
        if number(&r["id"])? != self.id || r["project_id"] != p["id"] {
            return Err(FOREIGN);
        }
        let current = self.pages(&format!("{prefix}/jobs?include_retried=false"), None)?;
        let history = self.pages(&format!("{prefix}/jobs?include_retried=true"), None)?;
        let mut counts = HashMap::new();
        for j in &history {
            *counts
                .entry((text(&j["name"])?, text(&j["stage"])?))
                .or_insert(0u64) += 1;
        }
        self.gitlab_owner(&root, &p, &r)?;
        let mut jobs = vec![];
        for j in current {
            if j["tag"] != false || j["pipeline"]["id"] != self.id {
                return Err(FOREIGN);
            }
            let name = text(&j["name"])?;
            let attempt = *counts.get(&(name, text(&j["stage"])?)).ok_or(INVALID)?;
            jobs.push(Job {
                id: number(&j["id"])?.to_string(),
                name: name.into(),
                attempt,
                result: text(&j["status"])?.into(),
                native: j,
            })
        }
        let result = text(&r["status"])?;
        Ok(Run {
            generation: jobs.iter().map(|j| j.attempt).max().unwrap_or(1),
            jobs,
            url: format!(
                "https://{}/{}/-/pipelines/{}",
                self.host, self.project, self.id
            ),
            result: result.into(),
            complete: matches!(
                result,
                "success" | "failed" | "canceled" | "skipped" | "manual"
            ),
            prefix: root,
            stages: vec![],
            status: format!(
                "glab api --hostname {} --method GET {path}/pipelines/{}",
                self.host, self.id
            ),
        })
    }
}
