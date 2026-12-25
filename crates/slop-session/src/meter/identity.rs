use crate::{usage, workspace};
use serde::{Deserialize, Serialize};
use slop_core::api::state;
use slop_transcripts::reader;
use std::path::{Path, PathBuf};

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    version: u8,
    state: String,
    pub workspace: PathBuf,
    pub task: String,
    pub tool: String,
    pub session_id: String,
    pub manager_run: Option<String>,
    pub terminal: Option<String>,
}

/// When Claude last answered, and when its sign-in ended if nothing came after that.
pub(crate) type Login = (Option<String>, Option<String>);

#[derive(Default)]
pub(crate) struct AgyStore(Option<Result<Vec<reader::Binding>, &'static str>>);

impl AgyStore {
    fn bindings(
        &mut self,
        db: &Path,
        load: &mut impl FnMut(&Path) -> Result<Vec<reader::Binding>, &'static str>,
    ) -> Result<&[reader::Binding], &'static str> {
        self.0
            .get_or_insert_with(|| load(db))
            .as_deref()
            .map_err(|e| *e)
    }
}

pub(crate) fn load_agy(db: &Path) -> Result<Vec<reader::Binding>, &'static str> {
    reader::agy_bindings(db).map_err(|_| "unavailable-meter")
}

/// OpenCode numbers its sessions as `ses_` with letters and digits, the other clients use a UUID.
pub(crate) fn session(tool: &str, id: &str) -> bool {
    slop_core::api::validate::is_uuid_lower(id)
        || tool == "opencode"
            && id.len() <= 128
            && id
                .strip_prefix("ses_")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric()))
}

pub(crate) fn path(ws: &Path) -> Result<PathBuf, String> {
    Ok(workspace::home()?.state().join("launch").join(format!(
        "{}.json",
        workspace::hash(ws.as_os_str().as_encoded_bytes())
    )))
}
impl Identity {
    pub fn read(ws: &Path) -> Result<Self, String> {
        let file = path(ws)?;
        workspace::private(file.parent().unwrap())?;
        let i: Self = state::load(&file).map_err(|_| "unknown launch identity")?;
        if i.version != 1
            || i.state != "confirmed"
            || i.workspace != ws
            || ws.canonicalize().ok().as_deref() != Some(ws)
            || !crate::plots::name(&i.task)
            || ws.file_name().and_then(|v| v.to_str()) != Some(&i.task)
            || !matches!(i.tool.as_str(), "codex" | "claude" | "agy" | "opencode")
            || !session(&i.tool, &i.session_id)
            || i.manager_run.is_some() != i.terminal.is_some()
            || i.manager_run.is_some() && !matches!(i.tool.as_str(), "claude" | "codex")
        {
            return Err("unconfirmed task identity".into());
        }
        Ok(i)
    }
    pub fn count(&self) -> Result<u64, &'static str> {
        count(&self.workspace, &self.tool, &self.session_id)
    }
    /// What keeps an ended turn open, from the session log. It names a wait and allows nothing.
    pub(crate) fn background(&self) -> String {
        let known = self.open_work().filter(|k| !k.is_empty());
        known.unwrap_or_else(|| "unknown".into())
    }
    /// Empty when the log shows no open work, nothing when this client's log does not tell.
    pub(crate) fn open_work(&self) -> Option<String> {
        if self.tool != "claude" {
            return None;
        }
        let path = log(&home().ok()?, &self.tool, &self.session_id).ok()?;
        let (_, d) = reader::measure(&path).ok()?;
        Some(d.background(crate::worker::now()).join(", "))
    }
    pub(crate) fn count_with(
        &self,
        store: &mut AgyStore,
        load: &mut impl FnMut(&Path) -> Result<Vec<reader::Binding>, &'static str>,
        login: &mut Login,
    ) -> Result<u64, &'static str> {
        let (ws, tool) = (&self.workspace, &self.tool);
        count_with(ws, tool, &self.session_id, store, load, login)
    }

    pub(crate) fn checked_run(&self) -> Result<String, &'static str> {
        let id = self.bound_run()?;
        match crate::board::clear(&id) {
            Ok(true) => Ok(id),
            Ok(false) => Err("question-not-clear"),
            Err(_) => Err("board-unreadable"),
        }
    }

    pub(crate) fn bound_run(&self) -> Result<String, &'static str> {
        Ok(self.bound()?.0)
    }

    /// The Run and the terminal of this worker, both confirmed by Orca.
    pub(crate) fn bound(&self) -> Result<(String, String), &'static str> {
        use crate::{board, clients::orca, mail};
        let bad = "unconfirmed-run";
        let path = super::records()
            .map_err(|_| bad)?
            .join(format!("{}.run", self.task));
        let bytes = board::transport::read(&path, 200, true).map_err(|_| bad)?;
        for file in [&path, &path.with_extension("orca")] {
            use std::os::unix::fs::MetadataExt;
            if !file.symlink_metadata().is_ok_and(|m| {
                m.is_file()
                    && m.nlink() == 1
                    && m.mode() & 0o077 == 0
                    && m.uid() == rustix::process::getuid().as_raw()
            }) {
                return Err(bad);
            }
        }
        let id = std::str::from_utf8(&bytes).map_err(|_| bad)?.trim();
        let saved =
            board::transport::read(&path.with_extension("orca"), 256, true).map_err(|_| bad)?;
        let handle = crate::clients::known(&self.workspace, &home()?, &self.task)
            .map_err(|_| bad)?
            .ok_or(bad)?;
        if !mail::id(&handle, "term_")
            || !mail::id(id, "run_")
            || std::str::from_utf8(&saved).map_err(|_| bad)?.trim() != handle
            || self.terminal.as_deref().is_some_and(|t| t != handle)
        {
            return Err(bad);
        }
        // A bot's timer asks too, and Orca lets no chat ask in the name of another terminal.
        let binding =
            orca(&["orchestration", "run-show", "--id", id, "--full"]).map_err(|_| bad)?;
        let run = &binding["run"];
        if run["id"] != id
            || run["coordinator_handle"] != handle
            || run["legacy"] != 0
            || run["objective"] != self.task
        {
            return Err(bad);
        }
        Ok((id.to_owned(), handle))
    }
}

pub(crate) fn home() -> Result<PathBuf, &'static str> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("unavailable-meter")
}
pub(crate) fn count(ws: &Path, tool: &str, session: &str) -> Result<u64, &'static str> {
    let (store, login) = (&mut AgyStore::default(), &mut Login::default());
    count_with(ws, tool, session, store, &mut load_agy, login)
}

pub(crate) fn count_with(
    ws: &Path,
    tool: &str,
    session: &str,
    store: &mut AgyStore,
    load: &mut impl FnMut(&Path) -> Result<Vec<reader::Binding>, &'static str>,
    login: &mut Login,
) -> Result<u64, &'static str> {
    let home = home()?;
    if tool == "agy" {
        let root = home.join(".gemini/antigravity-cli");
        let records = store.bindings(&root.join("conversation_summaries.db"), load)?;
        if !records
            .iter()
            .any(|b| b.id == session && !b.child && b.workspaces.iter().any(|s| Path::new(s) == ws))
        {
            return Err("unknown-session");
        }
        let path = root
            .join("brain")
            .join(session)
            .join(".system_generated/logs/transcript.jsonl");
        return reader::measure(&path)
            .ok()
            .filter(|(r, _)| !r.batch.truncated)
            .map(|(r, _)| r.compactions)
            .ok_or("unknown-figures");
    }
    let (r, d) = reader::measure(&log(&home, tool, session)?).map_err(|_| "unavailable-meter")?;
    // A session that fails at its first answer has no figures, but its sign-in error counts.
    *login = (d.answered, d.signed_out);
    if d.session.as_deref() != Some(session) || d.role.is_some() {
        return Err("unknown-session");
    }
    if d.cwd.as_deref() != Some(ws) {
        return Err("other-folder");
    }
    if r.batch.truncated
        || d.model.is_none()
        || !r.current.zip(r.peak).is_some_and(|(n, max)| n <= max)
        || tool == "codex" && r.window.unwrap_or(0) == 0
    {
        return Err("unknown-figures");
    }
    Ok(r.compactions)
}

fn log(home: &Path, tool: &str, session: &str) -> Result<PathBuf, &'static str> {
    let suffix = format!("-{session}");
    let matches_session = |path: &Path| {
        let stem = path.file_stem().and_then(|s| s.to_str());
        stem.is_some_and(|s| s.ends_with(&suffix))
    };
    let mut matched = None;
    for (client, folder) in usage::ROOTS {
        let root = home.join(folder);
        if client != tool || !root.try_exists().map_err(|_| "unavailable-meter")? {
            continue;
        }
        let logs = if client == "claude" {
            usage::session_logs(&root, session)
        } else {
            usage::paths(&root, client, matches_session)
        };
        for path in logs.map_err(|_| "unavailable-meter")? {
            if matched.replace(path).is_some() {
                return Err("unknown-session");
            }
        }
    }
    matched.ok_or("unknown-session")
}

#[cfg(test)]
mod tests {
    use super::session;

    #[test]
    fn only_opencode_has_session_numbers_of_its_own_form() {
        let uuid = "00000000-0000-4000-8000-000000000001";
        for (tool, id, fits) in [
            ("claude", uuid, true),
            ("opencode", uuid, true),
            ("opencode", "ses_0aZ9", true),
            ("claude", "ses_0aZ9", false),
            ("opencode", "ses_", false),
            ("opencode", "0aZ9", false),
            ("opencode", "ses_../0", false),
        ] {
            assert_eq!(session(tool, id), fits, "{tool} {id}");
        }
        for (length, fits) in [(128, true), (129, false)] {
            assert_eq!(
                session("opencode", &format!("ses_{:0>1$}", "", length - 4)),
                fits
            );
        }
    }
}
