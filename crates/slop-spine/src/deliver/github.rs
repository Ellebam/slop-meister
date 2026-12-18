use crate::{Result, candidate::oid, lock::Session, ship};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

static GITHUB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:git@github\.com:|https://github\.com/)([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+?)(?:\.git)?$",
    )
    .unwrap()
});
static REVIEW_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Independent review: (?:PASS|PENDING|N/A) - .+$").unwrap());
static REVIEW_TRACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^[^A-Za-z\n]*independent\W+review\b").unwrap());
static FOLLOWS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^Follows #[0-9]+$").unwrap());

pub struct Request {
    repo: String,
    branch: String,
    base: String,
    title: String,
    body: String,
}
impl Request {
    pub fn new(
        s: &Session,
        branch: &str,
        base: &str,
        title: &str,
        body: &str,
        notes: bool,
    ) -> Result<Self> {
        let saved = &s.launch.ship_target;
        let repo = GITHUB
            .captures(&saved.remote)
            .ok_or("PR needs a saved GitHub origin")?[1]
            .to_owned();
        if branch != saved.branch || title.trim().is_empty() {
            return Err("invalid PR title or push branch".into());
        }
        if notes && REVIEW_TRACE.is_match(body)
            || !notes && REVIEW_LINE.find_iter(body).count() != 1
        {
            return Err("invalid independent review line".into());
        }
        let identity = ship::output(ship::child(s.repo(), "gh")?.args([
            "repo",
            "view",
            &format!("github.com/{repo}"),
            "--json",
            "nameWithOwner,defaultBranchRef",
        ]))?;
        let info: Value =
            serde_json::from_str(&identity).map_err(|_| "invalid repository response")?;
        if !info["nameWithOwner"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(&repo))
            || info["defaultBranchRef"]["name"] != base
        {
            return Err("repository or default differs".into());
        }
        let mut body = if s.settings.end_review == "independent" {
            body.into()
        } else {
            format!("{body}\n\nEnd review is {}.", s.settings.end_review)
        };
        if super::support_review(s) == "same_tool" {
            body.push_str("\n\nThe support reviewer uses the worker’s tool.");
        }
        Ok(Self {
            repo,
            branch: branch.into(),
            base: base.into(),
            title: title.into(),
            body,
        })
    }
    fn gh(&self, s: &Session, args: &[&str]) -> Result<String> {
        ship::output(
            ship::child(s.repo(), "gh")?
                .arg("pr")
                .args(args)
                .args(["--repo", &format!("github.com/{}", self.repo)]),
        )
    }
    fn follow_up(&self, s: &Session, sha: &str, row: &Value) -> Result<()> {
        let n = row["number"].to_string();
        let previous = row["headRefOid"]
            .as_str()
            .filter(|v| oid(v))
            .ok_or("invalid prior PR head")?;
        let landed = row["mergeCommit"]["oid"]
            .as_str()
            .filter(|v| oid(v))
            .ok_or("invalid landed commit")?;
        let missing = "missing follow-up changes, base new work on the landed commit";
        if previous == sha || landed == sha {
            return Err(missing.into());
        }
        let fields =
            "number,state,baseRefName,headRefName,headRefOid,headRepository,mergedAt,mergeCommit";
        let confirmed: Value = serde_json::from_str(&self.gh(s, &["view", &n, "--json", fields])?)
            .map_err(|_| "invalid merged PR")?;
        if fields.split(',').any(|k| confirmed[k] != row[k]) {
            return Err("merged PR changed, refresh its history".into());
        }
        let tip = ship::remote(s, &format!("refs/heads/{}", self.base))?
            .ok_or("missing default branch")?;
        s.git(&["merge-base", "--is-ancestor", landed, &tip])
            .map_err(|_| "cannot verify landing on default branch, fetch origin")?;
        let base = s.git(&["merge-base", "--all", &tip, sha])?;
        let tree = |id: &str| -> Result<String> {
            let hash = s.git(&["rev-parse", &format!("{id}^{{tree}}")])?;
            if !oid(&hash) {
                return Err("invalid Git tree".into());
            }
            Ok(hash)
        };
        let current = tree(sha)?;
        let prior_base = s.git(&["merge-base", "--all", previous, sha])?;
        if !oid(&base)
            || !oid(&prior_base)
            || tree(&base)? == current
            || (prior_base == previous && tree(previous)? == current)
        {
            return Err(missing.into());
        }
        // An existing branch may still extend the exact prior head.
        if prior_base == previous {
            return Ok(());
        }
        s.git(&["merge-base", "--is-ancestor", landed, sha])
            .map_err(|_| missing)?;
        let parents = s.git(&["rev-list", "--parents", "-1", landed])?;
        let fields: Vec<_> = parents.split_whitespace().collect();
        let [commit, parent] = fields.as_slice() else {
            return Err("unverified rewrite, expected a squash".into());
        };
        // Recreate the merge on its actual base, including unrelated changes on shared paths.
        if *commit != landed
            || !oid(parent)
            || !s
                .git(&["rev-list", "--first-parent", &tip, &format!("^{parent}")])?
                .lines()
                .any(|id| id == landed)
            || !oid(&s.git(&["merge-base", "--all", parent, previous])?)
            || s.git(&["merge-tree", "--write-tree", parent, previous])? != tree(landed)?
        {
            return Err("unverified squash, check the exact prior head and landing".into());
        }
        Ok(())
    }
    pub fn current(&self, s: &Session, sha: &str) -> Result<Option<Value>> {
        let data = self.gh(s, &[
            "list", "--head", &self.branch, "--state", "all", "--limit", "1000", "--json",
            "number,url,state,body,title,baseRefName,headRefName,headRefOid,headRepository,mergedAt,mergeCommit",
        ])?;
        let rows: Vec<Value> = serde_json::from_str(&data).map_err(|_| "invalid PR response")?;
        if rows.len() >= 1000 {
            return Err("ambiguous PR history, list truncated".into());
        }
        let mut merged = std::collections::BTreeMap::new();
        let mut numbers = std::collections::BTreeSet::new();
        let mut open = None;

        for row in rows {
            if row["baseRefName"] != self.base
                || row["headRefName"] != self.branch
                || !row["headRepository"]["nameWithOwner"]
                    .as_str()
                    .is_some_and(|v| v.eq_ignore_ascii_case(&self.repo))
            {
                return Err("foreign pull request".into());
            }
            let number = row["number"].as_u64().ok_or("invalid PR number")?;
            if number == 0 || !numbers.insert(number) {
                return Err("ambiguous PR number".into());
            }
            match row["state"].as_str() {
                Some("OPEN") if open.is_none() => open = Some(row),
                Some("MERGED") => {
                    let when = row["mergedAt"]
                        .as_str()
                        .and_then(|v| v.parse::<toml::value::Datetime>().ok())
                        .ok_or("invalid merge time")?;
                    if merged.insert(crate::timestamp(when)?, row).is_some() {
                        return Err("ambiguous merge order".into());
                    }
                }
                _ => return Err("closed or ambiguous PR".into()),
            }
        }
        if let Some((_, row)) = merged.last_key_value() {
            let n = &row["number"];
            if !FOLLOWS
                .find_iter(&self.body)
                .map(|m| m.as_str())
                .eq([format!("Follows #{n}")])
            {
                return Err(format!(
                    "incorrect predecessor line, include exactly Follows #{n}"
                ));
            }
            self.follow_up(s, sha, row)?;
        } else if FOLLOWS.is_match(&self.body) {
            return Err("no merged predecessor for this branch".into());
        }
        Ok(open)
    }
    pub fn write(&self, s: &Session, sha: &str, result: &mut Value) -> Result<()> {
        let mut pr = self.current(s, sha)?;
        let same = |p: &Value| p["title"] == self.title && p["body"] == self.body;
        let mut action = "unchanged";
        if !pr.as_ref().is_some_and(same) {
            let mut args = if let Some(row) = &pr {
                action = "updated";
                vec!["edit".into(), row["number"].to_string()]
            } else {
                action = "created";
                vec![
                    "create".into(),
                    "--head".into(),
                    self.branch.clone(),
                    "--base".into(),
                    self.base.clone(),
                ]
            };
            args.extend([
                format!("--title={}", self.title),
                format!("--body={}", self.body),
            ]);
            ship::workspace(s)?;
            self.gh(s, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
            pr = self.current(s, sha)?;
        }
        let row = pr
            .filter(|p| same(p) && p["headRefOid"] == sha)
            .ok_or("PR write unconfirmed")?;
        result["pr"] = row["url"].clone();
        result["pr_action"] = json!(action);
        result["mergeable"] = self
            .gh(
                s,
                &["view", &row["number"].to_string(), "--json", "mergeable"],
            )
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .map_or(json!("UNAVAILABLE"), |v| v["mergeable"].clone());
        Ok(())
    }
}
