use crate::{
    clients,
    meter::identity::{self, Identity},
    repository, workspace,
};
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, state};
use std::path::{Path, PathBuf};

fn route(ws: &Path, child: &Value, terminal: &str) -> Result<(Value, Vec<PathBuf>), String> {
    let owner = &child["proof_owner"];
    let name = owner["name"]
        .as_str()
        .ok_or("expected --proof-for session")?;
    let handle = owner["handle"]
        .as_str()
        .ok_or("missing proof owner terminal")?;
    let list = clients::orca(&["terminal", "list", "--limit", "1000"])?;
    let parent = list["terminals"]
        .as_array()
        .ok_or("missing terminals")?
        .iter()
        .find(|t| t["handle"] == handle)
        .and_then(|t| t["worktreePath"].as_str())
        .map(Path::new)
        .ok_or("proof owner is not live")?;
    let worker = Identity::read(parent)?;
    let tester = Identity::read(ws)?;
    let home = identity::home()?;
    let saved = workspace::verify(parent)?;
    // `verify` leaves the program out. A missing or changed one must not vouch for a proof.
    for state in [child, &saved] {
        workspace::pinned(
            &state["release"]
                .as_str()
                .unwrap_or("")
                .to_owned()
                .try_into()?,
        )?;
    }
    if child["run"] != "proof"
        || child["shipping"] != "deny"
        || saved["run"] != "worker"
        || saved["task"] != name
        || worker.task != name
        || child["task"] != tester.task
        || !saved["proof_owner"].is_null()
        || !saved["session"].is_null()
        || handle == terminal
        || tester.session_id == worker.session_id
        || clients::known(parent, &home, name)?.as_deref() != Some(handle)
        || clients::known(ws, &home, &tester.task)?.as_deref() != Some(terminal)
    {
        return Err("use the confirmed proof terminal for this owner".into());
    }
    let owner_run = worker.bound_run()?;
    let run = tester.bound_run()?;
    if run == owner_run {
        return Err("proof requires a distinct Run".into());
    }
    let binding = json!({"owner":parent,"owner_run":owner_run,"owner_session":worker.session_id,
                         "run":run,"session":tester.session_id,"terminal":terminal});
    let paths = if saved["directory"] == true {
        vec![parent.to_owned()]
    } else {
        repository::paths(parent, &saved)?
    };
    Ok((binding, paths))
}

pub(crate) fn register(ws: &Path, result: &mut Value) -> Result<(), String> {
    let dir = workspace::location(ws)?;
    let mut child = workspace::verify(ws)?;
    let name = child["proof_owner"]["name"]
        .as_str()
        .filter(|n| crate::plots::name(n))
        .ok_or("invalid proof owner")?;
    let _guard = Lock::acquire(&workspace::home()?.state().join("launch-locks").join(name))
        .map_err(|_| "owner launch busy")?;
    let terminal = result["terminal"]
        .as_str()
        .ok_or("missing proof terminal")?;
    let (binding, paths) = route(ws, &child, terminal)?;
    if result["confirmed"] != true || result["session"] != binding["session"] {
        return Err("unconfirmed proof launch".into());
    }
    for path in paths {
        let mut member = workspace::verify(&path)?;
        let runs = member
            .as_object_mut()
            .ok_or("invalid workspace")?
            .entry("proof_runs")
            .or_insert(json!([]))
            .as_array_mut()
            .ok_or("invalid proof Runs")?;
        if !runs.contains(&binding["run"]) {
            runs.push(binding["run"].clone());
            state::save(&workspace::location(&path)?.join("state.json"), &member)
                .map_err(|_| "cannot register proof Run")?;
        }
    }
    result["proof_run"] = binding["run"].clone();
    result["next"] = json!(
        "In the proof terminal run ikarus spine receipt tester --candidate <digest> --verdict pass|fail --evidence-file <file>"
    );
    child["proof_route"] = binding;
    state::save(&dir.join("state.json"), &child).map_err(|_| "cannot bind proof owner".into())
}

pub fn submit(args: &clap::ArgMatches) -> Result<Value, String> {
    let ws = std::env::current_dir().map_err(|_| "missing proof workspace")?;
    let mut child = workspace::verify(&ws)?;
    let dir = workspace::location(&ws)?;
    let _guard = slop_spine::lock::guard(&dir.join("spine.guard"))?;
    let handle = std::env::var("ORCA_TERMINAL_HANDLE").map_err(|_| "use the proof terminal")?;
    // The registration of the launch failed. A saved identity is a confirmed launch.
    if child["proof_route"].is_null() {
        let session = Identity::read(&ws)?.session_id;
        let mut launch = json!({"confirmed":true,"session":session,"terminal":handle});
        register(&ws, &mut launch)?;
        child = workspace::verify(&ws)?;
    }
    let (binding, paths) = route(&ws, &child, &handle)?;
    if child["proof_route"] != binding {
        return Err("proof route changed, check the confirmed launch and both Runs".into());
    }
    slop_spine::receipt::submit(
        args,
        binding["run"].as_str().ok_or("missing proof Run")?,
        &paths,
    )
}
