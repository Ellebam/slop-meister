use super::*;
use std::io::Write;
impl Context {
    fn az(
        &self,
        area: &str,
        resource: &str,
        route: &[String],
        query: &[String],
        retry: bool,
    ) -> Result<Value> {
        let mut parts = self.project.split('/');
        let org = parts.next().unwrap();
        let project = parts.next().unwrap();
        let mut cmd = Cmd::new("az");
        cmd.args([
            "devops",
            "invoke",
            "--organization",
            &format!("https://dev.azure.com/{org}"),
            "--area",
            area,
            "--resource",
            resource,
            "--route-parameters",
            &format!("project={project}"),
        ])
        .args(route)
        .args([
            "--api-version",
            "7.1",
            "--output",
            "json",
            "--only-show-errors",
        ]);
        if !query.is_empty() {
            cmd.arg("--query-parameters").args(query);
        }
        if retry {
            let mut file = tempfile::NamedTempFile::new_in(self.repo.join(".slopmeister-tmp"))
                .map_err(|_| INVALID)?;
            file.write_all(br#"{"state":"retry","forceRetryAllJobs":false}"#)
                .map_err(|_| INVALID)?;
            let out = self.call(
                cmd.args(["--http-method", "PATCH", "--in-file"])
                    .arg(file.path()),
            )?;
            if out.is_empty() {
                return Ok(Value::Null);
            }
            return parse(&out);
        }
        parse(&self.call(cmd.args(["--http-method", "GET"]))?)
    }
    pub(super) fn retry_stages(&self, stages: &[Value]) -> Result<()> {
        let names = stages
            .iter()
            .filter(|s| s["result"] == "failed")
            .map(|s| text(&s["identifier"]))
            .collect::<Result<Vec<_>>>()?;
        static VALID: std::sync::LazyLock<Regex> =
            std::sync::LazyLock::new(|| Regex::new("^[A-Za-z_][A-Za-z_0-9]*$").unwrap());
        if names.is_empty() || names.iter().any(|n| !VALID.is_match(n)) {
            return Err("invalid or missing retryable stage");
        }
        for name in names {
            self.az(
                "build",
                "stages",
                &[
                    format!("buildId={}", self.id),
                    format!("stageRefName={name}"),
                ],
                &[],
                true,
            )?;
        }
        Ok(())
    }
    fn azure_owner(&self, r: &Value, repo: &Value) -> Result<()> {
        let branch = text(&r["sourceBranch"])?;
        let task = format!("refs/heads/{}", self.branch);
        let matches = |p: &Value| {
            p["sourceRefName"] == task
                && p["forkSource"].is_null()
                && p["repository"]["id"] == repo["id"]
                && p["lastMergeSourceCommit"]["commitId"] == self.sha
                && p["lastMergeCommit"]["commitId"] == r["sourceVersion"]
        };
        let key = format!("repositoryId={}", text(&repo["id"])?);
        static PULL: std::sync::LazyLock<Regex> =
            std::sync::LazyLock::new(|| Regex::new("^refs/pull/([0-9]+)/merge$").unwrap());
        if let Some(id) = PULL.captures(branch) {
            let pr = self.az(
                "git",
                "pullRequests",
                &[key, format!("pullRequestId={}", &id[1])],
                &[],
                false,
            )?;
            return if r["reason"] == "pullRequest" && matches(&pr) {
                Ok(())
            } else {
                Err(FOREIGN)
            };
        }
        let default = text(&repo["defaultBranch"])?;
        if self.task(
            branch.strip_prefix("refs/heads/").ok_or(FOREIGN)?,
            text(&r["sourceVersion"])?,
            default.strip_prefix("refs/heads/").ok_or(INVALID)?,
        )? {
            return Ok(());
        }
        let mut found = 0;
        for offset in (0..10000).step_by(100) {
            let query = [
                format!("searchCriteria.sourceRefName={task}"),
                format!("searchCriteria.targetRefName={default}"),
                "searchCriteria.status=completed".to_string(),
                "$top=100".to_string(),
                format!("$skip={offset}"),
            ];
            let reply = self.az(
                "git",
                "pullRequests",
                std::slice::from_ref(&key),
                &query,
                false,
            )?;
            let prs = rows(&reply["value"])?;
            found += prs
                .iter()
                .filter(|p| {
                    matches(p) && p["status"] == "completed" && p["targetRefName"] == default
                })
                .count();
            if prs.len() < 100 {
                return if found == 1
                    && matches!(r["reason"].as_str(), Some("individualCI" | "batchedCI"))
                {
                    Ok(())
                } else {
                    Err(FOREIGN)
                };
            }
        }
        Err("provider pagination exceeds the limit")
    }
    pub(super) fn azure(&self) -> Result<Run> {
        let parts: Vec<_> = self.project.split('/').collect();
        let (org, project, name) = (parts[0], parts[1], parts[2]);
        let repo = self.az(
            "git",
            "repositories",
            &[format!("repositoryId={name}")],
            &[],
            false,
        )?;
        if !text(&repo["name"])?.eq_ignore_ascii_case(name)
            || !text(&repo["project"]["name"])?.eq_ignore_ascii_case(project)
        {
            return Err(FOREIGN);
        }
        let route = [format!("buildId={}", self.id)];
        let r = self.az("build", "builds", &route, &[], false)?;
        if number(&r["id"])? != self.id
            || r["repository"]["id"] != repo["id"]
            || r["repository"]["type"] != "TfsGit"
        {
            return Err(FOREIGN);
        }
        self.azure_owner(&r, &repo)?;
        let timeline = self.az("build", "timeline", &route, &[], false)?;
        let (mut jobs, mut stages, mut generation) = (vec![], vec![], 1);
        for j in rows(&timeline["records"])? {
            if !matches!(text(&j["type"])?, "Job" | "Stage") {
                continue;
            }
            let attempt = number(&j["attempt"])?;
            generation = generation.max(attempt);
            if j["type"] == "Stage" {
                stages.push(j.clone())
            } else {
                jobs.push(Job {
                    id: text(&j["id"])?.into(),
                    name: text(&j["name"])?.into(),
                    attempt,
                    result: text(if j["result"].is_null() {
                        &j["state"]
                    } else {
                        &j["result"]
                    })?
                    .into(),
                    native: j.clone(),
                });
            }
        }
        let id = self.id;
        let quote = |s: &str| {
            if s.contains(' ') {
                format!("'{s}'")
            } else {
                s.into()
            }
        };
        Ok(Run {
            jobs,
            generation,
            stages,
            url: format!("https://dev.azure.com/{org}/{project}/_build/results?buildId={id}"),
            complete: r["status"] == "completed",
            result: text(if r["result"].is_null() {
                &r["status"]
            } else {
                &r["result"]
            })?
            .into(),
            prefix: String::new(),
            status: format!(
                "az pipelines runs show --id {id} --organization {} --project {} --output json",
                quote(&format!("https://dev.azure.com/{org}")),
                quote(project)
            ),
        })
    }
}
