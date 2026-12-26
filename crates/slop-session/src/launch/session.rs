use super::input::{sessions, settings, source};
use super::{
    Options,
    pin::{self, Pin},
    watch,
};
use crate::{api::Renderer, claims::Claim, clients, plots, repository, slots, workspace};
use serde_json::{Value, json};
use slop_core::api::{lock::Lock, state};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
pub(crate) fn execute(
    o: &Options,
    render: Renderer,
    input: Option<&str>,
    remote_manager: Option<&str>,
    written: &mut Option<PathBuf>,
) -> Result<Value, String> {
    o.validate()?;
    prepare(o, render, input, remote_manager, None, written)
}
pub(crate) fn prepare(
    o: &Options,
    render: Renderer,
    input: Option<&str>,
    remote_manager: Option<&str>,
    dispatcher: Option<(&str, bool)>,
    written: &mut Option<PathBuf>,
) -> Result<Value, String> {
    run(o, render, input, remote_manager, dispatcher, written, None)
}

pub(super) fn run(
    o: &Options,
    render: Renderer,
    input: Option<&str>,
    remote_manager: Option<&str>,
    dispatcher: Option<(&str, bool)>,
    written: &mut Option<PathBuf>,
    probe: Option<&slop_core::api::release::Digest>,
) -> Result<Value, String> {
    let mut stopped = None;
    let route = (remote_manager, dispatcher, probe);
    let result = steps(o, render, input, route, written, &mut stopped);
    result.map_err(|e| match (stopped, written) {
        (Some(o), Some(ws)) => clients::format_post_write(
            &o,
            ws,
            &e,
            "no terminal started",
            clients::RetryPhase::Redispatch,
            input.is_some(),
        ),
        _ => e,
    })
}

type Route<'a> = (
    Option<&'a str>,
    Option<(&'a str, bool)>,
    Option<&'a slop_core::api::release::Digest>,
);

/// Who took the worker from whom, for the old manager and for the worker itself.
fn taken_note(taken: &Value) -> String {
    let [by, from, at] = ["by", "from", "at"].map(|key| taken[key].as_str().unwrap_or_default());
    format!("{by} took this worker over from {from} at {at}.")
}

/// `stopped` holds the options while the previous worker is stopped and no step after it names that.
fn steps(
    o: &Options,
    render: Renderer,
    input: Option<&str>,
    (remote_manager, dispatcher, probe): Route<'_>,
    written: &mut Option<PathBuf>,
    stopped: &mut Option<Options>,
) -> Result<Value, String> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("missing HOME")?);
    let paths = workspace::home()?;
    let launching =
        dispatcher.is_none() && !o.has("reload") && !o.has("confirm") && !o.has("abandon");
    let mut overrides = if launching && !o.has("redispatch") {
        Some(super::models::load(&home, o.tool())?)
    } else {
        None
    };
    let _owner = crate::node::lock_shared()?;
    let mut pin = Pin::select(None)?;
    let current_release = pin.release.clone();
    if probe.is_some_and(|digest| digest != &pin.release) {
        return Err("installed candidate changed".into());
    }
    let dist = render(&paths, &pin.release).map_err(|e| format!("workspace render failed: {e}"))?;
    let plot_root = dist.join("plots");
    let plot = if plot_root.is_dir() {
        plots::load(&plot_root)?
            .remove(&o.plot)
            .filter(|v| v.contains_key("target"))
            .ok_or("unknown launch planet")?
    } else {
        plots::get(&o.plot)?
    };
    let target = &plot["target"];
    let policy = target.get("repository");
    let field = |k: &str| policy.and_then(|r| r.get(k)).and_then(|v| v.as_str());
    let root = if o.has("directory") {
        None
    } else {
        o.repo.as_deref().or(field("default"))
    };
    let repo = root
        .map(|r| {
            let p = r
                .strip_prefix("~/")
                .map_or_else(|| PathBuf::from(r), |p| home.join(p));
            p.canonicalize().map_err(|_| "missing repository")
        })
        .transpose()?;
    let directory = repo.is_none();
    if !directory && policy.is_none() {
        return Err("planet does not allow repositories".into());
    }
    if o.slot && directory {
        return Err("slots require a repository".into());
    }
    if (o.has("issue-id") || o.has("issue"))
        && (directory || target["tasks"].as_str() != Some("github"))
    {
        return Err("issue requires a GitHub planet and repository".into());
    }
    if o.has("note") && target["tasks"].as_str() != Some("vault") {
        return Err("note requires vault tasks".into());
    }
    let reuse = o.reuse();
    let ws = match &repo {
        Some(r) => r.join(".worktrees").join(&o.name),
        None => sessions(&home)?.join(&o.name),
    };
    let locks = paths.state().join("launch-locks");
    pin::ensure(&locks)?;
    let _guard = Lock::acquire(&locks.join(&o.name))
        .map_err(|_| "launch busy or unsafe. If another command works on this workspace, repeat this command after it")?;
    let mut roots = match &repo {
        Some(r) => repository::roots(r)?,
        None => workspace::ROOTS.into_iter().map(String::from).collect(),
    };
    let mut readiness = slots::Readiness::default();
    let prior = if reuse {
        let prior = readiness.check(|_| {
            if let Some(repo) = &repo {
                repository::registered(repo, &ws, &o.name)
                    .map_err(|e| format!("{e}. Check git worktree list."))?;
            }
            if ws.canonicalize().ok().as_deref() != Some(&ws) {
                return Err("missing or unsafe workspace. Check the saved workspace path.".into());
            }
            // A restart finishes the upgrade that a stop left halfway.
            let saved = if o.has("redispatch") {
                workspace::restartable(&ws)
            } else {
                workspace::verify(&ws)
            };
            saved.map_err(|e| format!("{e}. Check the saved workspace files."))
        })?;
        if !o.has("upgrade")
            && let Some(release) = prior.get("release")
        {
            pin.release = slop_core::api::release::Digest::try_from(
                release.as_str().ok_or("missing release")?.to_owned(),
            )?;
            pin.binary = pin::saved(&pin.release)?;
        }
        Some(prior)
    } else {
        match &repo {
            Some(repo) => workspace::unused(repo, &ws, &o.name)?,
            None => drop(workspace::remains(&ws, &o.name)?),
        }
        None
    };
    // The launcher files carry only the task name, so one name serves one workspace at a time.
    if (!reuse || o.has("redispatch") && clients::taken(&ws, &home, &o.name)?)
        && let Some(other) = pin::holder(&ws)?
    {
        return Err(format!(
            "the task name {} belongs to the workspace {}. Choose another name or remove that workspace first",
            o.name,
            repository::sanitize(&other.to_string_lossy())
        ));
    }
    let mut restored = super::recovery::restore(o, prior.as_ref())?;
    if o.has("repin") {
        let saved = prior.as_ref().ok_or("cannot re-pin without a workspace")?;
        if saved.get("release").is_none() {
            return Err("cannot re-pin a legacy workspace".into());
        }
        if !o.has("upgrade") && pin.release != current_release {
            return Err(
                "--repin requires --upgrade when workspace release differs from current".into(),
            );
        }
        if matches!(saved["run"].as_str(), Some("proof" | "dispatcher"))
            || saved["proof_owner"].is_object()
        {
            return Err("cannot re-pin proof or dispatcher session".into());
        }
        if (saved["weekly_update"] == true || saved["weekly_housekeeping"] == true)
            && restored.tool() != "claude"
        {
            return Err("weekly roles require Claude".into());
        }
    }
    if o.has("allow-shipping") {
        if directory || prior.as_ref().is_none_or(|p| p["run"] != "worker") {
            return Err("--allow-shipping needs a repository worker".into());
        }
        // The automatic restart runs the program of the workspace. An older one refuses the order.
        if !o.has("upgrade") && pin.release != current_release {
            return Err(
                "--allow-shipping requires --upgrade when workspace release differs from current"
                    .into(),
            );
        }
    }
    if launching && o.has("redispatch") {
        overrides = Some(super::models::load(&home, restored.tool())?);
    }
    let light_allowed = target.get("light_tier").and_then(|v| v.as_str()) == Some("on");
    let (settings, record, repin) =
        settings(&mut restored, &ws, prior.as_ref(), light_allowed, overrides)?;
    if launching
        && restored.tool() == "opencode"
        && settings
            .roles
            .get("worker")
            .is_none_or(|w| w.model.is_empty())
    {
        return Err("OpenCode needs a model. Name it with --model <provider/model>, on a saved workspace together with --redispatch --repin, see docs/opencode.md".into());
    }
    if launching && restored.tool() == "opencode" && reuse {
        clients::startable(&pin.binary, o.has("upgrade"), o.has("take-over"))?;
    }
    let record = record
        || (restored.has("repin")
            && restored.tool() != "opencode"
            && super::tier::exists(&home, &restored.name));
    let o = &restored;
    let mut plan = repository::plan(o, repo.as_deref(), &ws, reuse)?;
    if !o.has("push-branch")
        && let Some(push) = prior
            .as_ref()
            .and_then(|v| v["ship_target"]["push"].as_str())
    {
        plan.push = push.into();
    }
    let mut branches = plan.branches();
    if let Some(prior) = prior.as_ref().filter(|v| v["repositories"].is_array()) {
        repository::verified_members(
            &ws,
            prior,
            &mut branches,
            o.has("allow-shipping"),
            o.has("redispatch"),
        )?;
    }
    let mut grants = Vec::new();
    let vault = std::env::var_os("SLOPMEISTER_VAULT")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".slopmeister/vault"))
        .canonicalize()
        .ok()
        .filter(|p| p.is_dir());
    if let Some(v) = &vault {
        grants.push(v.clone());
    }
    if let Some(repo) = &repo
        && o.plot == "slopmeister"
    {
        grants.push(repo.clone());
    }
    grants.sort();
    grants.dedup();
    let proof = o
        .get("proof-for")
        .map(|name| clients::proof_owner(&home, name))
        .transpose()?
        .or_else(|| {
            prior
                .as_ref()?
                .get("proof_owner")
                .filter(|p| p.is_object())
                .cloned()
        });
    let saved_route = prior
        .as_ref()
        .and_then(|p| p["manager_run"].as_str())
        .filter(|v| !v.is_empty());
    let own =
        slop_core::api::hosts::own(&paths.config().join("host")).unwrap_or_else(|_| "local".into());
    // A remote sender that keeps its worker names itself in the option and in its route.
    let manager = remote_manager
        .filter(|r| r.split_once(':').map(|(_, bot)| bot) == o.get("managed-by"))
        .or_else(|| o.get("managed-by").map(|r| watch::local_form(r, &own)))
        .or(saved_route)
        .unwrap_or("");
    let remote_mode = input.is_some() && probe.is_none();
    // An older release keeps the entry when it gives the worker back.
    let mut taken = prior
        .as_ref()
        .filter(|_| saved_route.is_some_and(|saved| saved.starts_with("bot:")))
        .map_or(Value::Null, |p| p["taken"].clone());
    // The sending host checked who calls. That bot must be the saved manager, whatever it names.
    // The timer of an old manager names nobody, so a worker that was taken from it refuses that too.
    if let Some(saved) = saved_route
        && remote_mode
        && remote_manager.map_or(taken.is_object(), |caller| caller != saved)
    {
        let note = taken.is_object().then(|| taken_note(&taken));
        let note = note.unwrap_or_default();
        return Err(format!(
            "manager mismatch: only {saved} can do this. {note}"
        ));
    }
    // The saved manager hands its worker over by naming another bot in a redispatch.
    let transfer = saved_route.filter(|saved| *saved != manager && o.has("redispatch"));
    let prior_tool = prior
        .as_ref()
        .and_then(|p| p["tool"].as_str())
        .map(str::to_owned);
    let mut old_manager = None;
    if o.has("take-over") && saved_route == Some(manager) {
        return Err(format!(
            "{manager} already manages this worker. Use --confirm, or --redispatch without --take-over"
        ));
    }
    if let Some(saved) = transfer {
        if o.has("take-over") {
            old_manager = Some(watch::owner(manager)?);
            watch::gone(saved).inspect_err(|_| {
                if !o.has("preflight") {
                    crate::board::takeover::done(manager, &ws)
                }
            })?;
            taken = json!({"from":saved,"by":manager,"at":super::timestamp_utc(time::OffsetDateTime::now_utc())});
        } else if !manager.starts_with("bot:") {
            // It left this host again. The next manager's own timer must work.
            taken = Value::Null;
        }
        if remote_manager.is_none() && !o.has("take-over") {
            old_manager = Some(
                watch::owner(saved)
                    .map_err(|e| format!("manager mismatch: only {saved} can do this. {e}"))?,
            );
            watch::registered(manager)?;
        }
        // This host accepts launches only from the hosts in that list.
        if let Ok((Some(host), ..)) = crate::mail::route(manager)
            && !slop_core::api::hosts::read(
                &paths.config().join("hosts.json"),
                slop_core::api::hosts::Part::Bots,
            )
            .is_ok_and(|known| known.iter().any(|h| h == host))
        {
            return Err(format!(
                "{manager} cannot manage workers on this host. {host} is not in the bots group of its hosts.json. Nothing was changed."
            ));
        }
        super::recovery::ended(&ws, prior_tool.as_deref())?;
    } else if saved_route.is_some_and(|prior| prior != manager)
        || (reuse && o.has("managed-by") && saved_route.is_none())
    {
        return Err("manager mismatch".into());
    }
    if o.has("allow-shipping")
        && saved_route.is_some()
        && remote_manager.is_none()
        && !o.has("managed-by")
    {
        return Err("--allow-shipping requires --managed-by with the saved manager".into());
    }
    crate::node::check(&o.plot, Some(manager))?;
    let owner = if manager.is_empty()
        || remote_manager.is_some()
        || (saved_route.is_some() && !o.has("managed-by") && !o.has("confirm") && !o.has("abandon"))
    {
        None
    } else if old_manager.is_some() {
        // It watches the worker until the new manager confirms. After a take-over it is the new one.
        old_manager
    } else {
        Some(watch::owner(manager).map_err(|e| match saved_route {
            Some(saved) => format!("manager mismatch: only {saved} can do this. {e}"),
            None => e,
        })?)
    };
    if !manager.is_empty() {
        readiness.context = format!("manager={manager} host={own} worker={} ", o.name);
    }
    let unattended = super::input::mode(o, prior.as_ref())?;
    let transfer = transfer.is_some();
    let mut state = json!({"version":3,"worktree":ws,"task":o.name,"plot":o.plot,"directory":directory,
        "run":if dispatcher.is_some(){"dispatcher"}else if proof.is_some(){"proof"}else{"worker"},"environment":"local","release":pin.release,
        "grants":grants,"commit":if directory{"-"}else{field("commit").ok_or("missing commit permission")?},
        "shipping":if directory||proof.is_some(){"deny"}else{field("shipping").unwrap_or("deny")},
        "service_actions":target.get("service_actions").map(|v|json!(v)).unwrap_or(json!([])),
        "unattended":unattended,"native":o.native,
        "proof_owner":proof,"repository_add":!directory && proof.is_none(),"manager_run":manager,"tool":o.tool(),
        "weekly_update":o.has("weekly-update"),"weekly_housekeeping":o.has("weekly-housekeeping"),"allocation":null});
    let gate = readiness.check(|deadline| {
        if launching {
            slots::host(
                &plot,
                o.slot || prior.as_ref().is_some_and(|p| !p["allocation"].is_null()),
                deadline,
            )?;
        }
        let ships = o.has("allow-shipping")
            || std::iter::once(&state)
                .chain(&prior)
                .any(|s| s["shipping"] == "allow");
        if ships
            && dispatcher.is_none()
            && (launching || prior.as_ref().is_none_or(|p| p["spine_digest"].is_null()))
        {
            Ok(Some(slop_spine::gate::required(&settings)?.1))
        } else {
            Ok(None)
        }
    })?;
    if let Some(mut saved) = prior {
        if saved["grants"] != state["grants"] {
            let previous = saved["grants"].as_array().ok_or("invalid saved grants")?;
            let reason = if previous.len() < grants.len()
                && std::env::var_os("SLOPMEISTER_VAULT").is_some()
            {
                "SLOPMEISTER_VAULT adds a vault grant absent at launch. Retry with SLOPMEISTER_VAULT unset."
            } else {
                "Saved grants differ from this launch. Restore the original HOME and SLOPMEISTER_VAULT settings."
            };
            return Err(readiness.error(reason));
        }
        for field in [
            "worktree",
            "plot",
            "directory",
            "acceptance",
            "commit",
            "shipping",
            "service_actions",
            "proof_owner",
        ] {
            if field == "acceptance" {
                // A restart keeps the agreement. Only a reload writes the value of the plot into it.
                if o.has("reload") {
                    let next = clients::new_worker(o, repo.as_deref(), &saved);
                    workspace::same_acceptance(&ws, &saved, &plot, &next)?;
                }
                continue;
            }
            let found = match field {
                "shipping" => workspace::plot_shipping(&saved),
                _ => &saved[field],
            };
            if *found != state[field] {
                return Err(format!("saved {field} disagrees with launch"));
            }
        }
        for field in [
            "task",
            "run",
            "environment",
            "release",
            "manager_run",
            "tool",
        ] {
            if field == "release" && o.has("upgrade") {
                saved[field]
                    .as_str()
                    .ok_or("cannot upgrade a legacy workspace")?;
                continue;
            }
            if field == "tool" && o.has("repin") || field == "manager_run" && transfer {
                saved[field] = state[field].take();
                continue;
            }
            if !saved[field].is_null() && saved[field] != state[field] {
                return Err(format!("saved {field} mismatch"));
            }
            saved[field] = state[field].take();
        }
        if o.has("push-branch") {
            saved["ship_target"]["push"] = json!(plan.push);
        }
        saved["native"] = json!(o.native);
        saved
            .as_object_mut()
            .ok_or("invalid state")?
            .remove("taken");
        if taken.is_object() {
            saved["taken"] = taken.clone();
        }
        state = saved;
    }
    if let Some(session) = o.get("resume") {
        crate::account::check_resume(&ws, session)?;
    }
    let next = o.has("allow-shipping").then(|| workspace::allowed(&state));
    let policy = clients::validate(
        &dist,
        &home,
        next.as_ref().unwrap_or(&state),
        repo.as_deref(),
        &ws,
        o.has("repin"),
    )?;
    // The end of a worker and the reading of its receipt need no provider,
    // so both also work where the key is not set.
    if o.tool() == "opencode" && !o.has("abandon") && !o.has("confirm") {
        clients::provider::required(&home)?;
    }
    // Reload and abandon start nothing.
    if o.tool() == "opencode" && !o.has("reload") && !o.has("abandon") {
        clients::standalone(&home)?;
    }
    let payload = if reuse {
        None
    } else {
        Some(workspace::payload::build(
            &dist,
            &pin.binary,
            &ws,
            &state,
            &plot,
            &home,
        )?)
    };
    let redispatch_slot = o.has("redispatch") && state["allocation"] == ".slot.env";
    let check_outputs = |ready: &mut slots::Readiness, allocated: bool, prepared: bool| {
        ready.check(|deadline| {
            let slot = if allocated {
                let repo = repo.as_deref().ok_or("missing slot checkout")?;
                let slot = slots::owned(repo, &ws, &o.plot, o.get("slot"), false)
                    .map_err(|e| format!(".slot.env {e}. Inspect slot status before recovery."))?;
                // Only interrupted setup can still produce missing outputs on redispatch.
                if !prepared && redispatch_slot && slot.pending(repo, &ws, o, &plot)?.is_some() {
                    if o.has("preflight") {
                        return Err("slot preparation pending. Fix setup and retry redispatch without --preflight.".into());
                    }
                    return Ok(true);
                }
                Some(slot)
            } else {
                None
            };
            if launching {
                slots::outputs(&plot, &ws, slot.as_ref(), allocated && prepared, deadline)?;
            }
            Ok(false)
        })
    };
    let pending = reuse
        && check_outputs(
            &mut readiness,
            o.slot || !state["allocation"].is_null(),
            false,
        )?;
    let issue = super::recovery::issue(o, &ws, reuse)?;
    // The release probe answers one exact prompt in one turn.
    let order = if launching && probe.is_none() && dispatcher.is_none() {
        slop_spine::profile::order(&settings.roles["worker"].model)?
    } else {
        None
    };
    if o.has("preflight") {
        o.refuse_text(input)?;
        let mut reply = json!({
            "preflight": true,
            "readiness_ms": readiness.ms(),
            "gate": gate,
            "workspace": ws,
            "release": pin.release,
            "worker": settings.roles["worker"],
            "roles": settings.roles,
        });
        if let Some(ref info) = repin {
            reply["repin"] = json!({"old": info.old, "new": info.new, "changed": info.changed});
        }
        let warnings = clients::other_op(&pin.binary)?;
        if !warnings.is_empty() {
            reply["warnings"] = json!(warnings);
        }
        return Ok(reply);
    }
    let kickoff = if dispatcher.is_some() || o.has("confirm") || o.has("reload") || o.has("abandon")
    {
        String::new()
    } else {
        let text = source(o, repo.as_deref(), vault.as_deref(), input)?;
        let text = match order {
            Some(order) => crate::kickoff::order(&text, &order),
            None => text,
        };
        if let Some(from) = taken["from"].as_str() {
            format!(
                "{text}\n\n{} {from} is no longer your manager or recovery owner, also where the text above names it. Another recovery owner stays. Take orders only from {}. Do not act on mail from {from} that you have not acted on yet. Send it to your manager and wait. Send your open questions to your manager again.",
                taken_note(&taken),
                state["manager_run"].as_str().unwrap_or_default()
            )
        } else {
            text
        }
    };
    if !reuse
        && !o.slot
        && !directory
        && plot.get("slots").is_some_and(|s| s.get("ports").is_some())
        && crate::kickoff::spine(&kickoff)
    {
        return Err(format!(
            "resource planet needs slot up {} {} with the same repository, options and kickoff",
            o.plot, o.name
        ));
    }
    if o.has("abandon") {
        return super::recovery::abandon(o, &ws, &home, issue);
    }
    let policy = match o.tool() {
        "claude" if !o.has("reload") => super::live::claude_profile(dispatcher.is_some())?
            .map_or(policy, clients::Policy::Claude),
        _ => policy,
    };
    if launching && !o.has("preflight") {
        clients::preflight_start(o, &ws, &home, &policy, &pin, reuse, probe.is_some())?;
    }
    let warnings = if launching || dispatcher.is_some() {
        clients::other_op(&pin.binary)?
    } else {
        vec![]
    };
    for warning in &warnings {
        eprintln!("{warning}");
    }
    // Look as late as possible, so a slow producer has the time of all checks.
    o.refuse_text(input)?;
    if o.has("take-over")
        && let (Some(from), Some(by)) = (taken["from"].as_str(), taken["by"].as_str())
    {
        crate::board::takeover::order(from, by, &ws)?;
        // It can be back since the first check. Then the yes does not count.
        watch::gone(from).inspect_err(|_| crate::board::takeover::done(by, &ws))?;
    }
    let releases = pin.hold(reuse && !o.has("upgrade"))?;
    let claim = if let Some(id) = issue.filter(|_| !o.has("reload")) {
        Some(Claim::begin(
            repo.as_deref().ok_or("issue requires repository")?,
            &ws,
            id,
        )?)
    } else {
        None
    };
    let repin_guard = if repin.is_some() {
        Some(super::recovery::lock_repin(&ws, &state)?)
    } else {
        None
    };
    if transfer {
        // Mail can start a new turn while the launcher reads the kickoff.
        super::recovery::ended(&ws, prior_tool.as_deref())?;
    }
    // Keep every remote-reachable task-state write below this line. A remote launch reports earlier failures as refusals.
    // Local --abandon writes above it, and the remote server refuses that flag before it calls prepare.
    *written = Some(ws.clone());
    let delivery = repository::Delivery {
        pin: &pin,
        dist: &dist,
        settings: &settings,
        home: &home,
        plot: &plot,
    };
    let mut repin_record = None;
    if o.has("redispatch") {
        super::recovery::stop(o, &ws, &home, stopped)?;
        super::recovery::settle(&ws, &mut state)?;
        workspace::clean(&ws)?;
        workspace::upgrade(&ws, &mut state, &delivery)?;
        if next.is_some() {
            workspace::allow_shipping(&ws, &mut state, &delivery)?;
        }
        if redispatch_slot {
            slots::recover(repo.as_deref(), &ws, o, &plot, pending).map_err(|e| {
                readiness.error(format!(
                    "slot recovery failed. {e}. Inspect the allocated slot before retrying."
                ))
            })?;
        }
        if let (Some(guard), Some(info)) = (repin_guard, repin.as_ref()) {
            repin_record = Some(super::recovery::apply_repin(
                guard, &mut state, &settings, info, &delivery,
            )?);
        }
    }
    let mut hooks = Vec::new();
    if !reuse {
        // Codex can trust the hook of the stopped launch already. That trust moves only from a release
        // that the state names. The next step deletes that state, so the reference keeps the names.
        let dir = workspace::location(&ws);
        match dir.map(|dir| state::load::<Value>(&dir.join("state.json"))) {
            Ok(Ok(earlier)) if earlier["worktree"].as_str().map(Path::new) == Some(&*ws) => {
                let names = earlier["previous"]["hooks"]
                    .as_array()
                    .into_iter()
                    .flatten();
                hooks.extend(names.chain([&earlier["release"]]).cloned());
            }
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => hooks = pin::hooks(&ws),
            _ => (),
        }
        hooks.retain(Value::is_string);
        if !hooks.is_empty() && !workspace::absent(&ws) {
            pin.record(&ws, &hooks)?;
        }
        let moved: Vec<_> = hooks.iter().filter(|id| **id != state["release"]).collect();
        if !moved.is_empty() {
            state["previous"] = json!({"hooks":moved});
        }
        match &repo {
            Some(repo) => workspace::undo(repo, &ws, &o.name)?,
            None => workspace::clear(&ws, &o.name)?,
        }
    }
    let allocation = if o.slot && !reuse {
        let slot = slots::reserve(
            repo.as_ref().unwrap(),
            &o.plot,
            &o.name,
            o.get("slot"),
            &plot,
        )
        .map_err(|e| readiness.error(format!("slot reservation {e}. Inspect slot status.")))?;
        state["allocation"] = json!(".slot.env");
        Some(slot)
    } else {
        None
    };
    if !reuse {
        if let Some(repo) = &repo {
            repository::create(repo, &ws, &o.name, &roots)?;
            if allocation.is_some() {
                roots.push(".slot.env".into());
            }
        } else if workspace::absent(&ws) {
            let sessions = ws.parent().unwrap();
            pin::ensure(sessions)?;
            // A repeat knows the folder of a launch by its notes, so both appear in one step.
            let new = tempfile::Builder::new()
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir_in(sessions)
                .map_err(|e| e.to_string())?;
            fs::File::create_new(new.path().join(format!("{}-NOTES.md", o.name)))
                .map_err(|_| "cannot create session notes")?;
            fs::rename(new.path(), &ws).map_err(|e| e.to_string())?;
        }
    }
    // The reference comes before the state, so the clean-up never misses a workspace.
    pin.record(&ws, &hooks)?;
    let dir = workspace::location(&ws)?;
    pin::ensure(&dir)?;
    pin::ensure(&ws.join(".slopmeister-tmp"))?;
    if let Some(files) = &payload {
        if !directory {
            repository::bind(&ws, &dir, &mut state, &roots, &plan.push)?;
        }
        state["roots"] = json!(roots);
        state["files"] = workspace::payload::rows(files);
    }
    if state["spine_digest"].is_null() {
        state["spine_digest"] = slop_spine::lock::pin(&dir, &settings)?.into();
    }
    state::save(&dir.join("state.json"), &state).map_err(|_| "cannot persist session")?;
    if !hooks.is_empty() {
        // The state has the names now. A later workspace at this path must not find them.
        pin.record(&ws, &[])?;
    }
    drop(releases);
    if o.has("take-over")
        && let (Some(by), Some(owner)) = (taken["by"].as_str(), &owner)
    {
        // The old watch may be gone, so the new one knows the worker before anything else can fail.
        let _ = watch::enroll(owner, "local", &ws, "");
        crate::board::takeover::done(by, &ws);
    }
    // The state knows every file before it exists, so a repeat can tell work from remains.
    if let Some(files) = payload {
        workspace::payload::write(&ws, &files)?;
    }
    if o.has("redispatch") {
        // Every restart does this, so it also repairs a transfer that stopped halfway.
        repository::share_manager(&ws, &state)?;
    }
    if let Some(slot) = &allocation {
        slot.bind(&ws, &plot["slots"]).map_err(|e| {
            readiness.error(format!(
                "slot preparation {e}. Inspect the allocated slot before recovery."
            ))
        })?;
    }
    if o.has("reload") {
        return workspace::reload(&ws, &state, &delivery);
    }
    for companion in plan.companions {
        delivery.attach(&ws, &mut state, companion)?;
    }
    if let Some(slot) = allocation {
        slot.setup(&ws, &plot["slots"]).map_err(|e| {
            readiness.error(format!(
                "slot preparation {e}. Inspect the allocated slot before recovery."
            ))
        })?;
    }
    readiness.check(|_| {
        workspace::verify(&ws).map_err(|e| format!("{e}. Inspect the saved workspace files."))
    })?;
    if (!reuse || pending) && launching {
        check_outputs(&mut readiness, !state["allocation"].is_null(), true)?;
    }
    let trust_root = match repo.as_deref() {
        Some(repo) => repo,
        None if dispatcher.is_none() && o.tool() == "claude" => {
            ws.parent().ok_or("missing session root")?
        }
        None => &ws,
    };
    // Only the paid host probe may use a separate signed-in home. Keep
    // normal startup, release pins and launcher records in the original home.
    let login = if probe.is_some() && std::env::var_os("SLOP_PROOF_HOME").is_some() {
        super::live::login(&home, &ws)?
    } else {
        home.clone()
    };
    let store = match &policy {
        clients::Policy::Claude(dir) => dir,
        _ => &login,
    };
    let trust_err = |e: String| {
        if probe.is_some() {
            e
        } else {
            clients::format_post_write(
                o,
                &ws,
                &e,
                "no terminal started",
                clients::RetryPhase::Redispatch,
                remote_mode,
            )
        }
    };
    // Files and state of every member are checked by now. The trust moves only from the hook of a
    // release that the state names as an earlier one, so a repeat can still finish a stopped upgrade.
    let mut previous = Vec::new();
    for id in state["previous"]["hooks"].as_array().into_iter().flatten() {
        let id = id.as_str().ok_or("invalid previous release")?.to_owned();
        previous.push(paths.release(&slop_core::api::release::Digest::try_from(id)?));
    }
    // From here on each step names the stop itself.
    *stopped = None;
    let flags =
        clients::trust(store, o, trust_root, &ws, &pin.binary, &previous).map_err(&trust_err)?;
    // If an upgrade rotated `.codex/hooks.json` while another client is active, rotate any
    // existing Codex hook trust for this workspace too so a later `--repin --tool codex` works.
    if !previous.is_empty() && o.tool() != "codex" && ws.join(".codex/hooks.json").is_file() {
        let codex_cfg = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| login.join(".codex"))
            .join("config.toml");
        if codex_cfg.is_file()
            && fs::read_to_string(&codex_cfg).is_ok_and(|text| {
                text.contains(ws.join(".codex/hooks.json").to_string_lossy().as_ref())
            })
        {
            let mut codex_opts = o.clone();
            codex_opts.flags.insert("tool".into(), vec!["codex".into()]);
            clients::trust(&login, &codex_opts, trust_root, &ws, &pin.binary, &previous)
                .map_err(&trust_err)?;
        }
    }
    let policy = if flags.is_empty() {
        policy
    } else {
        clients::Policy::Codex(flags)
    };
    drop(pin);

    if let Some((name, open)) = dispatcher {
        return crate::dispatch::start(o, policy, &state, &settings, name, open);
    }
    let (mut result, evidence) = clients::start(
        o,
        &state,
        &settings,
        &kickoff,
        claim.as_ref(),
        (&login, policy),
        (
            record.then_some(branches),
            clients::StartMode {
                remote: remote_mode,
                probe: probe.is_some(),
            },
        ),
    )
    .inspect_err(|_| {
        if let Some(owner) = owner.as_ref().filter(|_| transfer) {
            watch::keep(owner, "local", &o.name, o.tool());
        }
    })?;
    if probe.is_some() {
        clients::first_reply(&login, &evidence)?;
    }
    let confirmed_terminal = result["terminal"]
        .as_str()
        .map(|h| format!("terminal {h} confirmed"))
        .unwrap_or_else(|| "terminal confirmed".into());
    if proof.is_some() {
        crate::api::proof::register(&ws, &mut result).map_err(|e| format!(
            "Proof session started, but its registration failed ({e}). Do not launch it again. Its ikarus spine receipt tester command registers it."
        ))?;
    }
    if let Some(session) = o.get("resume") {
        crate::account::delivered(&ws, session).map_err(|e| {
            if probe.is_some() {
                e
            } else {
                clients::format_post_write(
                    o,
                    &ws,
                    &e,
                    &confirmed_terminal,
                    clients::RetryPhase::Confirm,
                    remote_mode,
                )
            }
        })?;
    }
    if let Some(owner) = owner {
        watch::enroll(
            &owner,
            "local",
            &ws,
            result["orca_session"]
                .as_str()
                .ok_or("missing worker session")?,
        )
        .map_err(|e| {
            if probe.is_some() {
                e
            } else {
                clients::format_post_write(
                    o,
                    &ws,
                    &e,
                    &confirmed_terminal,
                    clients::RetryPhase::Confirm,
                    remote_mode,
                )
            }
        })?;
    }
    if let Some(rec) = repin_record {
        result["repin"] = rec;
    }
    result["readiness_ms"] = json!(readiness.ms());
    if !warnings.is_empty() {
        result["warnings"] = json!(warnings);
    }
    Ok(result)
}
