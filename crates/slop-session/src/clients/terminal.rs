use super::{orca, quote};
use crate::{
    claims::Claim,
    launch::{Options, pin::ensure},
    workspace,
};
use serde_json::{Value, json};
use slop_core::api::state;
use slop_spine::profile::Resolved;
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

pub(super) fn records(home: &Path) -> PathBuf {
    std::env::var_os("PLOT_SESSION_STATE_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".slopmeister/checkout/tmp/plot-session"))
}

pub(crate) fn known(ws: &Path, home: &Path, name: &str) -> Result<Option<String>, String> {
    let file = records(home).join(format!("{name}.orca"));
    let handle = if !file
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        if !file.symlink_metadata().is_ok_and(|m| {
            m.is_file()
                && m.nlink() == 1
                && m.uid() == rustix::process::getuid().as_raw()
                && m.len() <= 256
        }) {
            return Err("unsafe terminal record".into());
        }
        Some(
            fs::read_to_string(file)
                .map_err(|_| "invalid terminal record")?
                .trim()
                .to_owned(),
        )
    } else {
        None
    };
    let list = orca(&["terminal", "list", "--limit", "1000"])?;
    if list["truncated"] != false {
        return Err("incomplete terminal list".into());
    }
    let mut matched = None;
    for row in list["terminals"].as_array().ok_or("missing terminals")? {
        let id = row["handle"].as_str().ok_or("invalid terminal")?;
        let path = row["worktreePath"]
            .as_str()
            .ok_or("missing terminal workspace")?;
        if Some(id) == handle.as_deref() {
            if (!ws.as_os_str().is_empty() && Path::new(path) != ws)
                || matched.replace(id.to_owned()).is_some()
            {
                return Err("ambiguous or foreign terminal".into());
            }
        } else if !ws.as_os_str().is_empty() && Path::new(path) == ws {
            return Err("unowned terminal in workspace".into());
        }
    }
    Ok(matched)
}

pub(crate) fn proof_owner(home: &Path, name: &str) -> Result<Value, String> {
    if !crate::plots::name(name) {
        return Err("invalid proof owner".into());
    }
    let handle = known(Path::new(""), home, name)?.ok_or("proof owner is not live")?;
    Ok(json!({"name":name,"handle":handle}))
}

fn identity(ws: &Path) -> Result<PathBuf, String> {
    let file = crate::meter::identity::path(ws)?;
    ensure(file.parent().unwrap())?;
    Ok(file)
}

pub(crate) fn stop(ws: &Path, home: &Path, name: &str, caller: Option<&str>) -> Result<(), String> {
    let id = identity(ws)?;
    if id.exists() {
        let saved: Value = state::load(&id).map_err(|_| "invalid launch identity")?;
        if saved["workspace"] != json!(ws) || saved["task"] != name {
            return Err("foreign identity".into());
        }
    }
    let saved = known(ws, home, name)?;
    if caller.is_some() && caller != saved.as_deref() {
        return Err("calling terminal changed".into());
    }
    if let Some(handle) = saved {
        if caller.is_none() && std::env::var("ORCA_TERMINAL_HANDLE").ok().as_ref() == Some(&handle)
        {
            return Err("live or current terminal".into());
        }
        let closed = orca(&["terminal", "close", "--terminal", &handle])?;
        if closed["close"]["handle"] != handle || closed["close"]["ptyKilled"] != true {
            return Err("unconfirmed terminal stop".into());
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while known(ws, home, name)?.is_some() || !workspace::occupants(ws)?.is_empty() {
            if std::time::Instant::now() >= deadline {
                return Err("terminal closure not confirmed".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    if !workspace::occupants(ws)?.is_empty() {
        return Err("workspace still occupied".into());
    }
    if id.exists() {
        fs::remove_file(id).map_err(|_| "cannot invalidate session")?;
    }
    Ok(())
}

pub(crate) fn write(path: &Path, text: &str, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if path.symlink_metadata().is_ok_and(|m| {
        !m.is_file() || m.uid() != rustix::process::getuid().as_raw() || m.nlink() != 1
    }) {
        return Err("unsafe launch file".into());
    }
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
    tmp.write_all(text.as_bytes())
        .and_then(|_| {
            tmp.as_file()
                .set_permissions(fs::Permissions::from_mode(mode))
        })
        .map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn register(ws: &Path, directory: bool) -> Result<(), String> {
    let root = if directory {
        ws
    } else {
        ws.parent().unwrap().parent().unwrap()
    };
    let name = root.to_str().ok_or("invalid workspace path")?;
    let list = orca(&["repo", "list"])?;
    let found = list["repos"]
        .as_array()
        .ok_or("unreadable Orca repositories")?
        .iter()
        .find(|r| r["path"] == name);
    if found.is_none() {
        let mut args = vec!["repo", "add", "--path", name];
        if directory {
            args.extend(["--kind", "folder"]);
        }
        orca(&args)?;
    }
    if !directory && found.is_none_or(|r| r["externalWorktreeVisibility"] != "show") {
        orca(&[
            "repo",
            "set",
            "--repo",
            &format!("path:{name}"),
            "--external-worktree-visibility",
            "show",
        ])?;
    }
    Ok(())
}

pub(crate) fn start(
    o: &Options,
    s: &Value,
    settings: &Resolved,
    kickoff: &str,
    claim: Option<&Claim>,
    (login, policy): (&Path, super::Policy),
    branches: Option<std::collections::BTreeSet<String>>,
) -> Result<(Value, Value), String> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("missing HOME")?);
    let ws = Path::new(s["worktree"].as_str().ok_or("missing workspace")?);
    let dir = workspace::location(ws)?;
    let path = identity(ws)?;
    if !path
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        crate::meter::identity::Identity::read(ws)?;
    }
    let root = super::confirm::root(login, o.tool(), &policy)?;
    let records = records(&home);
    let file = |ext: &str| records.join(format!("{}.{ext}", o.name));
    let pending = dir.join("pending.json");
    let mut start: Value;
    if o.has("confirm") {
        start = state::load(&pending).map_err(|_| "no pending launch")?;
        if start["workspace"] != json!(ws)
            || start["tool"] != o.tool()
            || start["terminal"] != json!(known(ws, &home, &o.name)?)
        {
            return Err("pending launch mismatch".into());
        }
    } else {
        register(ws, s["directory"] == true)?;
        if known(ws, &home, &o.name)?.is_some() || !workspace::occupants(ws)?.is_empty() {
            return Err("workspace already active".into());
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&records)
            .map_err(|_| "cannot create launcher storage")?;
        let session = o
            .get("resume")
            .map(str::to_owned)
            .unwrap_or_else(super::confirm::uuid);
        let line = super::command::script(o, policy, &home, s, settings, &file("md"), &session)?;
        if !o.has("redispatch") && file("run").symlink_metadata().is_ok() {
            super::inbox::saved(&file("run"))?;
            fs::remove_file(file("run")).map_err(|_| "cannot retire previous inbox")?;
        }
        write(&file("md"), &format!("{kickoff}\n"), 0o600)?;
        write(&file("command"), &line, 0o700)?;
        if let Some(claim) = claim {
            claim.pending(ws, &o.plot, &file("md"))?;
        }
        start = json!({"workspace":ws,"task":o.name,"session":session,"tool":o.tool(),"kickoff_sha256":workspace::hash(kickoff.as_bytes()),"time":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()});
        if let Some(branches) = branches {
            if o.has("redispatch") {
                start["worker"] = json!(settings.roles["worker"]);
            }
            start["tier"] =
                crate::launch::tier::entry(o, &settings.roles["worker"], branches, &file("tier"));
        }
        state::save(&pending, &start).map_err(|_| "cannot save pending launch")?;
        let created = orca(&[
            "terminal",
            "create",
            "--worktree",
            &format!("path:{}", ws.display()),
            "--title",
            &o.name,
            "--command",
            &quote(&file("command").to_string_lossy()),
        ])
        .map_err(|_| "uncertain_mutation")?;
        let handle = created["terminal"]["handle"]
            .as_str()
            .filter(|s| s.starts_with("term_"))
            .ok_or("uncertain_mutation")?;
        write(&file("orca"), handle, 0o600)?;
        start["terminal"] = json!(handle);
        state::save(&pending, &start).map_err(|_| "cannot bind terminal")?;
    }
    let text = fs::read_to_string(file("md")).map_err(|_| "missing kickoff")?;
    let text = text.trim_end_matches('\n');
    if workspace::hash(text.as_bytes()) != start["kickoff_sha256"] {
        return Err("kickoff changed".into());
    }
    // A replacement may differ from the last delivered worker until confirmation succeeds.
    let replacement = start
        .get("worker")
        .map(|w| crate::launch::input::saved_worker(o, settings, w))
        .transpose()?;
    let worker = replacement.as_ref().unwrap_or(&settings.roles["worker"]);
    let proof = super::confirm::wait(&root, ws, &start, text, &worker.model, o.wait()?)?;
    let mut identity = json!({"version":1,"state":"confirmed","task":o.name,"workspace":ws,"tool":o.tool(),"session_id":proof["session"]});
    if o.user_wait()
        && s["unattended"] != true
        && s["manager_run"].as_str().is_some_and(|s| !s.is_empty())
    {
        identity["manager_run"] = s["manager_run"].clone();
        identity["terminal"] = start["terminal"].clone();
    }
    state::save(&path, &identity).map_err(|_| "cannot publish confirmed identity")?;
    if let Some(entry) = start.get("tier") {
        crate::launch::tier::save(&file("tier"), entry, worker)?;
        if replacement.is_some() {
            let mut delivered = s.clone();
            delivered["worker"] = json!(worker);
            state::save(&dir.join("state.json"), &delivered)
                .map_err(|_| "cannot persist delivered worker")?;
        }
    }
    if let Some(claim) = claim {
        claim.confirm(ws, &proof)?;
    }
    Ok((
        json!({"workspace":ws,"task":o.name,"tool":o.tool(),"session":proof["session"],"orca_session":proof["orca_session"],"terminal":start["terminal"],"release":s["release"],"pid":proof["pid"],"evidence":proof["evidence"],"confirmed":true}),
        proof,
    ))
}
