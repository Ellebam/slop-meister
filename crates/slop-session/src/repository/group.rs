use super::{git, registered, roots};
use crate::{
    api::Renderer,
    launch::{
        Options,
        pin::{self, Pin},
    },
    plots, workspace,
};
use clap::ArgMatches;
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, state};
use slop_spine::profile::Resolved;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub(crate) const STORAGE: &str = ".slopmeister-repos";

fn checkout(path: &str) -> Result<PathBuf, String> {
    let repo = if let Some(part) = path.strip_prefix("~/") {
        Path::new(&std::env::var_os("HOME").ok_or("missing home")?).join(part)
    } else {
        PathBuf::from(path)
    };
    let repo = repo.canonicalize().map_err(|_| "missing checkout")?;
    if repo.join(".git").is_symlink() || common(&repo)? != repo.join(".git") {
        return Err("name the main checkout".into());
    }
    Ok(repo)
}
fn common(ws: &Path) -> Result<PathBuf, String> {
    git(
        ws,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .map(PathBuf::from)
}

fn push(repo: &Path, branch: &str) -> Result<String, String> {
    if branch.starts_with('-')
        || branch.chars().any(char::is_control)
        || matches!(branch, "main" | "HEAD")
    {
        return Err("unsafe push branch".into());
    }
    git(repo, &["check-ref-format", &format!("refs/heads/{branch}")])?;
    Ok(branch.into())
}
pub(crate) struct Plan {
    pub push: String,
    pub companions: Vec<Member>,
}
pub(crate) struct Member {
    pub(crate) repo: PathBuf,
    path: PathBuf,
    roots: Vec<String>,
    pub(crate) push: String,
}
impl Plan {
    pub(crate) fn branches(&self) -> BTreeSet<String> {
        std::iter::once(self.push.clone())
            .chain(self.companions.iter().map(|m| m.push.clone()))
            .collect()
    }
}
impl Member {
    fn new(ws: &Path, repo: PathBuf, name: &str, branch: &str) -> Result<Self, String> {
        let base = repo
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|v| !v.starts_with('.') && !v.chars().any(char::is_control))
            .ok_or("invalid checkout name")?;
        let path = ws.join(STORAGE).join(base);
        if path.parent().unwrap().is_symlink() {
            return Err("unsafe repository destination".into());
        }
        workspace::unused(&repo, &path, name)?;
        Ok(Self {
            roots: roots(&repo)?,
            push: push(&repo, branch)?,
            repo,
            path,
        })
    }
}
pub(crate) fn plan(
    o: &Options,
    repo: Option<&Path>,
    ws: &Path,
    reuse: bool,
) -> Result<Plan, String> {
    let mut result = Plan {
        push: o.name.clone(),
        companions: Vec::new(),
    };
    if !o.has("repository") && !o.has("push-branch") {
        return Ok(result);
    }
    let primary = repo.ok_or("companions require a repository")?;
    if reuse && (o.has("repository") || o.has("abandon")) {
        return Err("companions require a new launch".into());
    }
    let mut branches = BTreeMap::new();
    for pair in o.all("push-branch").as_chunks::<2>().0 {
        let repo = checkout(&pair[0])?;
        if branches
            .insert(repo.clone(), push(&repo, &pair[1])?)
            .is_some()
        {
            return Err("duplicate push target".into());
        }
    }
    if let Some(branch) = branches.remove(primary) {
        result.push = branch;
    }
    let mut names = BTreeSet::new();
    for value in o.all("repository") {
        let repo = checkout(value)?;
        if repo == primary || !names.insert(repo.file_name().unwrap().to_owned()) {
            return Err("duplicate repository or companion name".into());
        }
        let branch = branches.remove(&repo).unwrap_or_else(|| o.name.clone());
        result
            .companions
            .push(Member::new(ws, repo, &o.name, &branch)?);
    }
    if !branches.is_empty() {
        return Err("push branch outside this session".into());
    }
    Ok(result)
}

fn record(ws: &Path, s: &Value) -> Result<Value, String> {
    let common = common(ws)?;
    let repo = common.parent().ok_or("missing repository")?;
    let name = s["task"]
        .as_str()
        .or_else(|| ws.file_name()?.to_str())
        .ok_or("missing task")?;
    registered(repo, ws, name)?;
    Ok(
        json!({"worktree":ws,"repository":repo,"common":common,"branch":name,"commit":s["commit"],"shipping":s["shipping"],"plot":s["plot"],"status":"ready"}),
    )
}

pub(crate) fn members(ws: &Path, s: &Value) -> Result<Vec<Value>, String> {
    verified_members(ws, s, &mut BTreeSet::new(), false, false)
}

pub(crate) fn paths(ws: &Path, s: &Value) -> Result<Vec<PathBuf>, String> {
    members(ws, s)?;
    worktrees(ws, s)
}

/// The folders that a checked state lists, the primary first.
pub(crate) fn worktrees(ws: &Path, s: &Value) -> Result<Vec<PathBuf>, String> {
    let Some(rows) = s["repositories"].as_array() else {
        return Ok(vec![ws.to_owned()]);
    };
    rows.iter()
        .map(|row| {
            row["worktree"]
                .as_str()
                .map(PathBuf::from)
                .ok_or_else(|| "invalid member path".into())
        })
        .collect()
}

/// Mail from a companion checkout goes to the manager in its own state.
pub(crate) fn share_manager(ws: &Path, s: &Value) -> Result<(), String> {
    if s["repositories"].is_null() {
        return Ok(());
    }
    for path in paths(ws, s)?.iter().skip(1) {
        let file = workspace::location(path)?.join("state.json");
        let mut child: Value = state::load(&file).map_err(|_| "invalid companion state")?;
        if child["manager_run"] != s["manager_run"] {
            child["manager_run"] = s["manager_run"].clone();
            state::save(&file, &child).map_err(|_| "cannot save companion manager")?;
        }
    }
    Ok(())
}

pub(crate) fn verified_members(
    ws: &Path,
    s: &Value,
    branches: &mut BTreeSet<String>,
    ordering: bool,
    restart: bool,
) -> Result<Vec<Value>, String> {
    if s["directory"] == true || !s["session"].is_null() {
        return Err("expected primary worktree".into());
    }
    let first = record(ws, s)?;
    if s["repositories"].is_null() {
        return Ok(vec![first]);
    }
    let rows = s["repositories"]
        .as_array()
        .ok_or("invalid repository inventory")?;
    if rows.first() != Some(&first) {
        return Err("primary repository changed".into());
    }
    let mut seen = BTreeSet::from([first["common"].to_string()]);
    for row in &rows[1..] {
        let path = Path::new(row["worktree"].as_str().ok_or("invalid member")?);
        if path.parent() != Some(&ws.join(STORAGE))
            || path.canonicalize().ok().as_deref() != Some(path)
            || !seen.insert(row["common"].to_string())
        {
            return Err("duplicate or foreign repository".into());
        }
        let state = if restart {
            workspace::restartable(path)?
        } else {
            workspace::verify(path)?
        };
        let mut found = record(path, &state)?;
        if ordering {
            // A stopped order can leave the old value in a companion. The repeat replaces it.
            found["shipping"] = row["shipping"].clone();
        }
        if state["session"] != json!(ws)
            || found != *row
            || ["plot", "commit", "shipping", "branch"]
                .iter()
                .any(|k| row[k] != first[k])
        {
            return Err("companion changed".into());
        }
        if let Some(push) = state["ship_target"]["push"]
            .as_str()
            .or_else(|| row["branch"].as_str())
        {
            branches.insert(push.into());
        }
    }
    Ok(rows.clone())
}

/// Like `members`, but also classifies recorded companions that are already absent on disk and
/// unregistered in their repository's `git worktree list` so a retried `workspace remove` can
/// retire their orphaned launch references without stranding the primary workspace.
pub(crate) fn removable_members(
    ws: &Path,
    s: &Value,
    finish: bool,
) -> Result<(Vec<Value>, Vec<PathBuf>), String> {
    if s["directory"] == true || !s["session"].is_null() {
        return Err("expected primary worktree".into());
    }
    let first = record(ws, s)?;
    if s["repositories"].is_null() {
        return Ok((vec![first], vec![]));
    }
    let rows = s["repositories"]
        .as_array()
        .ok_or("invalid repository inventory")?;
    if rows.first() != Some(&first) {
        return Err("primary repository changed".into());
    }
    let storage = ws.join(STORAGE);
    let mut seen = BTreeSet::from([first["common"].to_string()]);
    let mut live = vec![first.clone()];
    let mut absent = Vec::new();
    for row in &rows[1..] {
        let path = Path::new(row["worktree"].as_str().ok_or("invalid member")?);
        if path.parent() != Some(storage.as_path())
            || !seen.insert(row["common"].to_string())
            || ["plot", "commit", "shipping", "branch"]
                .iter()
                .any(|k| row[k] != first[k])
        {
            return Err("duplicate or foreign repository".into());
        }
        if path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            let repo = Path::new(row["repository"].as_str().ok_or("invalid member")?);
            let name_ok = path
                .file_name()
                .and_then(|v| v.to_str())
                .is_some_and(|v| !v.starts_with('.') && !v.chars().any(char::is_control));
            if !name_ok
                || storage.is_symlink()
                || repo.join(".git").is_symlink()
                || common(repo)? != repo.join(".git")
                || row["common"] != json!(repo.join(".git"))
                || git(repo, &["worktree", "list", "--porcelain", "-z"])?
                    .split('\0')
                    .any(|v| v == format!("worktree {}", path.display()))
            {
                return Err("companion changed".into());
            }
            absent.push(path.to_owned());
            continue;
        }
        if path.canonicalize().ok().as_deref() != Some(path) {
            return Err("duplicate or foreign repository".into());
        }
        let state = workspace::inspect(path, finish)?;
        if state["session"] != json!(ws) || record(path, &state)? != *row {
            return Err("companion changed".into());
        }
        live.push(row.clone());
    }
    Ok((live, absent))
}

pub(crate) fn bind(
    ws: &Path,
    dir: &Path,
    s: &mut Value,
    roots: &[String],
    push: &str,
) -> Result<(), String> {
    s["baseline"] = git(ws, &["rev-parse", "HEAD"])?.into();
    let remote = if git(ws, &["remote"])?.lines().any(|r| r == "origin") {
        git(ws, &["remote", "get-url", "--push", "--all", "origin"])?
    } else {
        String::new()
    };
    if remote.chars().any(char::is_control)
        || remote.split_once("://").is_some_and(|(scheme, rest)| {
            scheme != "ssh" && rest.split('/').next().is_some_and(|h| h.contains('@'))
        })
    {
        return Err("ambiguous or credential-bearing origin".into());
    }
    s["ship_target"] = json!({"branch":s["task"],"push":push,"remote":remote});
    s["exclude_sha256"] = super::isolate(ws, dir, roots)?.into();
    Ok(())
}

pub(crate) struct Delivery<'a> {
    pub pin: &'a Pin,
    pub settings: &'a Resolved,
    pub dist: &'a Path,
    pub plot: &'a toml::Table,
    pub home: &'a Path,
}
impl Delivery<'_> {
    pub fn attach(&self, ws: &Path, s: &mut Value, member: Member) -> Result<(), String> {
        if s["repository_add"] != true || !s["session"].is_null() {
            return Err("repository add disabled".into());
        }
        let _guard = Lock::acquire(&workspace::location(ws)?.join("spine.guard"))
            .map_err(|_| "workspace busy, retry repository add after review or delivery")?;
        let mut rows = members(ws, s)?;
        if rows
            .iter()
            .any(|row| row["repository"] == json!(member.repo))
        {
            return Err("duplicate checkout".into());
        }
        let task = s["task"].as_str().ok_or("missing task")?.to_owned();
        let mut child = s.clone();
        let map = child.as_object_mut().ok_or("invalid launch")?;
        for key in [
            "repositories",
            "snapshot_sha256",
            "helper_sha256",
            "previous",
        ] {
            map.remove(key);
        }
        let path = &member.path;
        child["session"] = json!(ws);
        child["worktree"] = json!(path);
        child["repository_add"] = false.into();
        child["allocation"] = Value::Null;
        let payload = workspace::payload::build(
            self.dist,
            &self.pin.binary,
            path,
            &child,
            self.plot,
            self.home,
        )?;
        pin::ensure(&ws.join(STORAGE))?;
        workspace::take_back(&member.repo, path, &task)?;
        let mut add = || -> Result<Value, String> {
            super::checkout_worktree(&member.repo, path, &task, &member.roots)?;
            self.pin.record(path, &[])?;
            let dir = workspace::location(path)?;
            pin::ensure(&dir)?;
            bind(path, &dir, &mut child, &member.roots, &member.push)?;
            child["roots"] = json!(member.roots);
            child["files"] = workspace::payload::rows(&payload);
            child["spine_digest"] = slop_spine::lock::pin(&dir, self.settings)?.into();
            state::save(&dir.join("state.json"), &child).map_err(|_| "cannot persist companion")?;
            workspace::payload::write(path, &payload)?;
            workspace::verify(path)?;
            record(path, &child)
        };
        rows.push(
            add().map_err(|e| match workspace::take_back(&member.repo, path, &task) {
                Ok(()) => e,
                Err(left) => format!("{e}. The companion stays: {left}"),
            })?,
        );
        s["repositories"] = json!(rows);
        state::save(&workspace::location(ws)?.join("state.json"), s)
            .map_err(|_| "cannot persist membership")?;
        Ok(())
    }
}

/// Changes only the branch that a registered companion pushes to.
fn retarget(ws: &Path, s: &Value, repo: &Path, branch: Option<&str>) -> Result<(), String> {
    let branch = branch.ok_or(
        "repository already belongs to this session, name --push-branch to change where it pushes",
    )?;
    let branch = push(repo, branch)?;
    if s["repository_add"] != true {
        return Err("repository add disabled".into());
    }
    let _guard = Lock::acquire(&workspace::location(ws)?.join("spine.guard"))
        .map_err(|_| "workspace busy, retry repository add after review or delivery")?;
    let rows = members(ws, s)?;
    let row = rows
        .iter()
        .skip(1)
        .find(|row| row["repository"] == json!(repo))
        .ok_or("companion changed")?;
    let path = Path::new(row["worktree"].as_str().ok_or("invalid member")?);
    let mut child = workspace::verify(path)?;
    let target = child["ship_target"]
        .as_object_mut()
        .ok_or("missing shipping destination")?;
    if target.get("push") == Some(&json!(branch)) {
        return Ok(());
    }
    target.insert("push".into(), json!(branch));
    state::save(&workspace::location(path)?.join("state.json"), &child)
        .map_err(|_| "cannot persist companion".into())
}

pub(crate) fn run(action: &str, m: &ArgMatches, render: Renderer) -> Result<Value, String> {
    let arg = |k: &str| m.get_one::<String>(k).map(String::as_str);
    let ws = Path::new(arg("workspace").ok_or("missing workspace")?)
        .canonicalize()
        .map_err(|_| "missing workspace")?;
    let mut s = workspace::verify(&ws)?;
    if action == "status" {
        return Ok(json!({"repositories":members(&ws,&s)?}));
    }
    let task = s["task"]
        .as_str()
        .filter(|n| Some(*n) == ws.file_name().and_then(|v| v.to_str()))
        .ok_or("expected pinned primary")?;
    let paths = workspace::home()?;
    let pin = Pin::select(Some(&s["release"]))?;
    let _guard = Lock::acquire(&paths.state().join("launch-locks").join(task))
        .map_err(|_| "busy workspace")?;
    if workspace::verify(&ws)? != s {
        return Err("session changed".into());
    }
    let repo = checkout(arg("repo").ok_or("missing repo")?)?;
    let branch = arg("push-branch");
    let registered = members(&ws, &s)?
        .iter()
        .skip(1)
        .any(|row| row["repository"] == json!(repo));
    let member = if registered {
        None
    } else {
        Some(Member::new(
            &ws,
            repo.clone(),
            task,
            branch.unwrap_or(task),
        )?)
    };
    let settings = toml::from_str(
        &std::fs::read_to_string(workspace::location(&ws)?.join("spine.lock.toml"))
            .map_err(|_| "missing settings")?,
    )
    .map_err(|_| "invalid settings")?;
    let dist = render(&paths, &pin.release).map_err(|_| "workspace render failed")?;
    let plot = plots::load(&dist.join("plots"))?
        .remove(s["plot"].as_str().ok_or("missing planet")?)
        .ok_or("unknown planet")?;
    let target = &plot["target"];
    if target["repository"]["commit"].as_str() != s["commit"].as_str()
        || (s["proof_owner"].is_null()
            && target["repository"]
                .get("shipping")
                .and_then(|v| v.as_str())
                .unwrap_or("deny")
                != *workspace::plot_shipping(&s))
        || target
            .get("service_actions")
            .map(|v| json!(v))
            .unwrap_or(json!([]))
            != s["service_actions"]
    {
        return Err("planet permissions changed".into());
    }
    let Some(member) = member else {
        retarget(&ws, &s, &repo, branch)?;
        return Ok(json!({"repositories":s["repositories"]}));
    };
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("missing HOME")?);
    Delivery {
        pin: &pin,
        settings: &settings,
        dist: &dist,
        plot: &plot,
        home: &home,
    }
    .attach(&ws, &mut s, member)?;
    Ok(json!({"repositories":s["repositories"]}))
}
