use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};

static PARTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)"(?:\\.|[^"\\])*"|//[^\n]*|/\*.*?(?:\*/|\z)"#).unwrap());
static REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{env:([A-Za-z_][A-Za-z0-9_]*)\}").unwrap());
const STASH: &str = "SLOPMEISTER_OPENCODE_REFERENCES";
type References = BTreeMap<String, String>;

fn names(home: &Path) -> Result<BTreeSet<String>, String> {
    let files = if let Some(path) = env::var_os("OPENCODE_CONFIG").filter(|p| !p.is_empty()) {
        vec![PathBuf::from(path)]
    } else {
        let dir = env::var_os("XDG_CONFIG_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("opencode");
        vec![dir.join("opencode.json"), dir.join("opencode.jsonc")]
    };
    let parts = &*PARTS;
    let reference = &*REFERENCE;
    let mut names = BTreeSet::new();
    for file in files {
        if !file
            .try_exists()
            .map_err(|_| "unreadable OpenCode configuration")?
        {
            continue;
        }
        let text = String::from_utf8(crate::workspace::read(&file)?)
            .map_err(|_| "invalid OpenCode configuration")?;
        for part in parts
            .find_iter(&text)
            .filter(|m| m.as_str().starts_with('"'))
        {
            for item in reference.captures_iter(part.as_str()) {
                let key = &item[1];
                if env::var_os(key).is_none_or(|v| v.is_empty()) {
                    names.insert(key.into());
                }
            }
        }
    }
    Ok(names)
}
fn reference(value: &str) -> bool {
    let Some(path) = value.strip_prefix("op://") else {
        return false;
    };
    let fields = path
        .split('?')
        .next()
        .unwrap()
        .split('/')
        .collect::<Vec<_>>();
    (3..=4).contains(&fields.len())
        && fields.iter().all(|s| !s.is_empty())
        && !value.chars().any(char::is_control)
}

/// A shell from before the key was set up does not have it. Only the name is shown, never a value.
fn unset(names: &BTreeSet<String>, reference: &str) -> String {
    let names = names.iter().map(String::as_str).collect::<Vec<_>>();
    format!(
        "{} is not set in this shell, but the OpenCode configuration needs it. Start from a new shell, see docs/opencode.md ({reference})",
        names.join(", ")
    )
}

pub(crate) fn required(home: &Path) -> Result<References, String> {
    let mut wanted = names(home)?;
    let mut selected = References::new();
    if wanted.is_empty() {
        return Ok(selected);
    }
    let file = home.join(".config/slopmeister/opencode.env");
    if !file.symlink_metadata().is_ok_and(|m| {
        m.is_file()
            && m.uid() == rustix::process::getuid().as_raw()
            && m.mode() & 0o022 == 0
            && m.len() <= 65536
    }) {
        return Err(unset(&wanted, "missing or unsafe OpenCode reference file"));
    }
    let text = String::from_utf8(crate::workspace::read(&file)?)
        .map_err(|_| "invalid provider references")?;
    for row in text.lines() {
        let Some((key, value)) = row.split_once('=') else {
            continue;
        };
        if reference(value.trim()) && wanted.remove(key) {
            selected.insert(key.into(), value.trim().into());
        }
    }
    if !wanted.is_empty() {
        return Err(unset(&wanted, "missing OpenCode provider reference"));
    }
    Ok(selected)
}

/// The helper and the window name the session with the same option.
pub(super) const SESSION: &str = "--session";

/// The window has no option for the model, but a session keeps its own.
/// So the window opens an empty session that already has the named model.
fn import(window: &Command, ws: &str, model: &str, id: &str) -> Result<(), String> {
    let (provider, model) = model
        .split_once('/')
        .ok_or("OpenCode needs provider/model")?;
    let now = std::time::UNIX_EPOCH
        .elapsed()
        .map_err(|_| "invalid clock")?
        .as_millis() as u64;
    let data = serde_json::json!({"info":{
        "id":id,"projectID":"global","model":{"id":model,"providerID":provider},"location":{"directory":ws},
        "time":{"created":now,"updated":now},"cost":0,
        "tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}},"messages":[]});
    let file = tempfile::NamedTempFile::new().map_err(|_| "cannot write the OpenCode session")?;
    std::fs::write(&file, data.to_string()).map_err(|_| "cannot write the OpenCode session")?;
    let mut cmd = Command::new(window.get_program());
    cmd.args(["session", "import"])
        .arg(file.path())
        .arg(super::STANDALONE)
        .current_dir(ws);
    for (name, value) in window.get_envs() {
        match value {
            Some(value) => cmd.env(name, value),
            None => cmd.env_remove(name),
        };
    }
    let mut import =
        || slop_core::api::process::run(&mut cmd, std::time::Duration::from_secs(60), 1024 * 1024);
    let mut out = import();
    // On its first start OpenCode creates its database. When the launcher looks for the session at
    // the same moment, one of the two servers stops. The next one finds the database ready.
    if out.as_ref().is_ok_and(|out| {
        out.code != 0 && String::from_utf8_lossy(&out.stderr).contains("server exited before")
    }) {
        std::thread::sleep(std::time::Duration::from_secs(1));
        out = import();
    }
    if out.is_ok_and(|out| out.code == 0) {
        return Ok(());
    }
    Err("OpenCode could not open the session for this worker, so its window stays closed. Check the installed OpenCode, see docs/opencode.md".into())
}

pub(crate) fn start(
    args: &[&str],
    model: Option<&String>,
    session: Option<&String>,
    restore: bool,
) -> Result<serde_json::Value, String> {
    let (binary, tail) = args.split_first().ok_or("expected -- <command>")?;
    let home = PathBuf::from(env::var_os("HOME").ok_or("missing HOME")?);
    let mut cmd = Command::new(binary);
    if restore {
        let saved = env::var(STASH).map_err(|_| "missing provider context")?;
        let rows: References = serde_json::from_slice(
            &base64::Engine::decode(&base64::engine::general_purpose::STANDARD, saved)
                .map_err(|_| "invalid reference data")?,
        )
        .map_err(|_| "invalid provider context")?;
        if rows
            .iter()
            .any(|(key, value)| key.contains(['=', '\0']) || !reference(value.trim()))
        {
            return Err("invalid restored reference".into());
        }
        cmd.env_remove("SLOPMEISTER_OP_RUN")
            .env_remove(STASH)
            .envs(rows);
    } else {
        let wanted = required(&home)?;
        if !wanted.is_empty() {
            let slop = env::current_exe().map_err(|_| "cannot locate ikarus")?;
            cmd = Command::new(&slop);
            cmd.args(["op", "run", "--"])
                .arg(slop)
                .args(["opencode", "start", "--restore"]);
            for (option, value) in [("--model", model), (SESSION, session)] {
                if let Some(value) = value {
                    cmd.args([option, value]);
                }
            }
            cmd.arg("--").args(args);
            let mut other = References::new();
            for (name, value) in env::vars_os() {
                if let Some(value) = value
                    .to_str()
                    .filter(|v| v.trim_start().starts_with("op://"))
                {
                    cmd.env_remove(&name);
                    other.insert(
                        name.into_string().map_err(|_| "invalid environment name")?,
                        value.into(),
                    );
                }
            }
            // Keep unrelated references opaque to op run and out of the command line.
            let stash = base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                serde_json::to_vec(&other).map_err(|_| "invalid provider context")?,
            );
            cmd.envs(wanted)
                .env(STASH, stash)
                .env("SLOPMEISTER_SECRET_BROKER", "1");
            return Err(format!("OpenCode start failed: {}", cmd.exec().kind()));
        }
    }
    if let Some(model) = model {
        let ws = tail.first().ok_or("missing workspace")?;
        let id = session
            .filter(|id| crate::meter::identity::session("opencode", id))
            .ok_or("missing or invalid OpenCode session")?;
        import(&cmd, ws, model, id)?;
        cmd.args([SESSION, id]);
    }
    cmd.args(tail);
    Err(format!("OpenCode start failed: {}", cmd.exec().kind()))
}
