use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["opencode", "start"],
    flags: &[("model", 1), ("session", 1), ("restore", 0)],
}];

use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::Path,
};

const NOTICE: &str = "\n\nLauncher notice: this session's task inbox could not be set up. Set it up through the launch-agent skill's communicate.md, then report the failure with task status.";

fn evidence(path: &Path) -> Result<fs::File, String> {
    use std::os::unix::fs::MetadataExt;
    let meta = path.symlink_metadata().map_err(|_| "missing evidence")?;
    if meta.is_symlink() {
        return Err("unsafe delivery evidence: link chain".into());
    }
    if !meta.is_file() {
        return Err("unsafe delivery evidence: not a regular file".into());
    }
    if meta.uid() != rustix::process::getuid().as_raw() {
        return Err("unsafe delivery evidence: foreign owner".into());
    }
    if path.canonicalize().map_err(|_| "missing evidence")? != path {
        return Err("unsafe delivery evidence: non-canonical path".into());
    }
    fs::File::open(path).map_err(|_| "unreadable evidence".into())
}

pub(crate) fn verify(saved: &Value) -> Result<(), String> {
    let p = &saved["delivery"];
    let file = Path::new(saved["kickoff"].as_str().ok_or("missing kickoff")?);
    let mut text = String::new();
    evidence(file)?
        .take(1024 * 1024 + 1)
        .read_to_string(&mut text)
        .map_err(|_| "invalid kickoff")?;
    let expected = text.trim_end_matches('\n');
    if text.len() > 1024 * 1024
        || expected.is_empty()
        || crate::workspace::hash(expected.as_bytes()) != saved["kickoff_sha256"]
    {
        return Err("saved kickoff changed".into());
    }
    let tool = p["tool"].as_str().ok_or("missing client")?;
    let path = Path::new(p["evidence"].as_str().ok_or("missing delivery evidence")?);
    if matches!(tool, "agy" | "opencode") && path.parent() != file.parent() {
        return Err("unsafe delivery evidence: outside the records folder".into());
    }
    scan(
        path,
        tool,
        p["session"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing session")?,
        saved["workspace"].as_str().ok_or("missing workspace")?,
        expected,
    )
}

pub(crate) fn scan(
    path: &Path,
    tool: &str,
    session: &str,
    ws: &str,
    expected: &str,
) -> Result<(), String> {
    let codex = match tool {
        "codex" => true,
        "claude" | "agy" | "opencode" => false,
        _ => return Err("invalid tool".into()),
    };
    let mut native = false;
    let mut reader = BufReader::new(evidence(path)?.take(64 * 1024 * 1024));
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader
            .by_ref()
            .take(4 * 1024 * 1024)
            .read_until(b'\n', &mut line)
            .map_err(|_| "transcript read error")?
            == 0
            || line.last() != Some(&b'\n')
        {
            break;
        }
        let Ok(row) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let body = if codex {
            &row["payload"]
        } else {
            &row["message"]
        };
        if codex && row["type"] == "session_meta" {
            native = body["id"] == session && body["cwd"] == ws;
        }
        let user = if codex {
            row["type"] == "response_item" && body["role"] == "user"
        } else {
            row["type"] == "user" && row["sessionId"] == session && row["cwd"] == ws
        };
        if !user || (codex && !native) {
            continue;
        }
        let content = &body["content"];
        let text = if let Some(s) = content.as_str() {
            s.to_owned()
        } else {
            content
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| matches!(b["type"].as_str(), Some("text" | "input_text")))
                .filter_map(|b| b["text"].as_str())
                .collect::<String>()
        };
        if text == expected || text.strip_suffix(NOTICE) == Some(expected) {
            return Ok(());
        }
    }
    Err("native delivery does not match the saved worker".into())
}

pub(crate) fn sanitize_text(text: &str, limit: usize) -> String {
    text.chars()
        .take(limit)
        .map(|c| match c {
            '\u{61c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}' => c.escape_debug().to_string(),
            _ if c.is_control() => c.escape_debug().to_string(),
            _ => c.to_string(),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OrcaError {
    Unavailable,
    Timeout,
    UnreadableReply,
    Truncated,
    Failed { code: String },
}

impl OrcaError {
    pub(crate) fn code(&self) -> &str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Timeout => "timeout",
            Self::UnreadableReply => "unreadable_reply",
            Self::Truncated => "truncated",
            Self::Failed { code } => code,
        }
    }

    pub(crate) fn legacy_message(&self) -> &'static str {
        match self {
            Self::Unavailable => "Orca unavailable",
            Self::Timeout => "Orca timed out",
            Self::UnreadableReply => "invalid Orca response",
            Self::Truncated | Self::Failed { .. } => "Orca request failed or truncated",
        }
    }
}

pub(crate) fn orca_program() -> std::ffi::OsString {
    std::env::var_os("PLOT_SESSION_ORCA").unwrap_or_else(|| {
        if cfg!(target_os = "macos") {
            "/Applications/Orca.app/Contents/Resources/bin/orca".into()
        } else {
            "/usr/bin/orca-ide".into()
        }
    })
}

pub(crate) fn orca_raw(args: &[&str], timeout: std::time::Duration) -> Result<Value, OrcaError> {
    let mut cmd = std::process::Command::new(orca_program());
    cmd.env_remove("ORCA_ENVIRONMENT")
        .env_remove("ORCA_PAIRING_CODE")
        .args(args)
        .arg("--json");
    let output = slop_core::api::process::run(&mut cmd, timeout, 4 * 1024 * 1024)
        .map_err(|_| OrcaError::Unavailable)?;
    if output.code == 124 {
        return Err(OrcaError::Timeout);
    }
    let mut body: Value =
        serde_json::from_slice(&output.stdout).map_err(|_| OrcaError::UnreadableReply)?;
    if output.code != 0 || body["ok"] != true {
        let code = body["error"]["code"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| sanitize_text(s, 64))
            .unwrap_or_else(|| "execution_failed".into());
        return Err(OrcaError::Failed { code });
    }
    if !body["result"].is_object() {
        return Err(OrcaError::UnreadableReply);
    }
    if body["result"]["truncated"] == true {
        return Err(OrcaError::Truncated);
    }
    Ok(body["result"].take())
}

pub(crate) fn orca(args: &[&str]) -> Result<Value, String> {
    orca_raw(args, std::time::Duration::from_secs(30)).map_err(|e| e.legacy_message().into())
}

pub(crate) fn quote(text: &str) -> String {
    if !text.is_empty()
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c))
    {
        text.into()
    } else {
        format!("'{}'", text.replace('\'', "'\"'\"'"))
    }
}

pub(crate) fn binary(tool: &str, home: &Path) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::MetadataExt;
    std::iter::once(home.join(".local/bin"))
        .chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ))
        .filter(|d| d.is_absolute())
        .map(|d| d.join(tool))
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
        })
}

mod command;
mod inbox;
mod native;
pub(crate) mod policy;
pub use inbox::bootstrap;
mod trust;
mod unsent;
pub(crate) use command::{enter, script};
pub(crate) use confirm::uuid;
pub(crate) use trust::apply as trust;
mod confirm;
mod reply;
mod shells;
pub use reply::verify_opening;
pub(crate) use reply::{WRONG, first_reply};
pub(crate) use shells::other_op;
mod terminal;
pub(crate) use terminal::{
    RetryPhase, StartMode, close, describe_existing, format_post_write, known, new_worker,
    preflight_start, proof_owner, register, retry_command, sender, settle, start, stop,
    strip_retry_marker, taken, write,
};
pub(crate) mod provider;

pub(crate) enum Policy {
    Native,
    Claude(std::path::PathBuf),
    Codex(Vec<String>),
    OpenCode(String),
    Agy(String, String),
}

pub(crate) fn validate(
    dist: &Path,
    home: &Path,
    s: &Value,
    repo: Option<&Path>,
    ws: &Path,
    repin: bool,
) -> Result<Policy, String> {
    let tool = s["tool"].as_str().ok_or("missing worker tool")?;
    if !matches!(tool, "opencode" | "agy") {
        return Ok(Policy::Native);
    }
    if s["proof_owner"].is_object() {
        return Err(format!("{tool} worker cannot use proof sessions"));
    }
    let actions = s["service_actions"]
        .as_array()
        .filter(|a| a.iter().all(Value::is_string))
        .ok_or_else(|| format!("{tool} worker has invalid service_actions"))?;
    if tool == "opencode" && !actions.is_empty() {
        return Err(
            "opencode worker cannot use service actions yet (issue #286, docs/opencode.md)".into(),
        );
    }
    if tool == "agy" && s["unattended"] != true {
        return Err("agy worker cannot honor ask-first".into());
    }
    for path in repo.into_iter().chain(ws.exists().then_some(ws)) {
        foreign(tool, path)?;
    }
    if repin {
        if let Some(members) = s["repositories"].as_array() {
            for row in members.iter().skip(1) {
                let member = Path::new(row["worktree"].as_str().ok_or("invalid member")?);
                foreign(tool, member)?;
                if tool == "agy"
                    && member.join("AGENTS.md").is_file()
                    && crate::workspace::read(&member.join("AGENTS.md"))?.len() > 36_000
                {
                    return Err("agreement exceeds agy instruction limit".into());
                }
            }
        }
        if tool == "agy"
            && ws.join("AGENTS.md").is_file()
            && crate::workspace::read(&ws.join("AGENTS.md"))?.len() > 36_000
        {
            return Err("agreement exceeds agy instruction limit".into());
        }
    }
    let source = crate::workspace::payload::rules(dist)?;
    if tool == "agy" {
        policy::check_agy(&source, home)?;
        let (config, denies) = policy::agy(&source, home, ws, s)?;
        Ok(Policy::Agy(config, denies))
    } else {
        Ok(Policy::OpenCode(policy::opencode(&source, home, s)?))
    }
}

/// With this option the window has its own server, which reads the rules of this launch.
const STANDALONE: &str = "--standalone";

fn knows(program: &Path, args: &[&str], option: &str) -> bool {
    let mut cmd = std::process::Command::new(program);
    let help = slop_core::api::process::run(
        cmd.args(args).arg("--help"),
        std::time::Duration::from_secs(10),
        1024 * 1024,
    );
    help.is_ok_and(|out| {
        out.code == 0
            && String::from_utf8_lossy(&out.stdout)
                .split_whitespace()
                .any(|word| word == option)
    })
}

/// The program that starts the worker can be older than this one, the workspace's own or the installed one.
/// An older one cannot run the start command of today.
pub(crate) fn startable(program: &Path, upgrade: bool, take_over: bool) -> Result<(), String> {
    if knows(program, &["opencode", "start"], provider::SESSION) {
        return Ok(());
    }
    Err(if upgrade {
        "the installed Ikarus is too old to start OpenCode. Update it with `ikarus update`, then repeat the command"
    } else if take_over {
        "the program of this workspace is too old to start OpenCode. First restart the worker with --redispatch --upgrade and without --managed-by, then repeat the take-over"
    } else {
        "the program of this workspace is too old to start OpenCode. Repeat the command with --redispatch --upgrade"
    }
    .into())
}

pub(crate) fn standalone(home: &Path) -> Result<(), String> {
    if knows(
        &binary("opencode", home).ok_or("missing client")?,
        &[],
        STANDALONE,
    ) {
        return Ok(());
    }
    Err("the installed OpenCode does not know --standalone, which Ikarus needs for its rules. Update OpenCode and launch again, see docs/opencode.md".into())
}

pub(crate) fn foreign(tool: &str, root: &Path) -> Result<(), String> {
    let names: &[&str] = match tool {
        "opencode" => &[".opencode", "opencode.json", "opencode.jsonc"],
        "agy" => &["GEMINI.md", ".agent", "_agents", "_agent"],
        _ => return Ok(()),
    };
    let conflict = |name: &str| names.iter().any(|n| name.eq_ignore_ascii_case(n));
    for entry in fs::read_dir(root).map_err(|_| "unreadable checkout")? {
        if conflict(
            &entry
                .map_err(|_| "unreadable entry")?
                .file_name()
                .to_string_lossy(),
        ) {
            return Err(format!("foreign {tool} project configuration"));
        }
    }
    if root.join(".git").exists() {
        for args in [
            &["ls-tree", "-z", "--name-only", "HEAD"][..],
            &["ls-files", "-z"],
        ] {
            if slop_spine::ship::git(root, args)?
                .split('\0')
                .any(|p| conflict(p.split('/').next().unwrap()))
            {
                return Err(format!("tracked {tool} project configuration"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate;
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn validate_enforces_agy_and_opencode_service_action_and_proof_rules() {
        let missing = Path::new("/nonexistent");
        let check = |state: &serde_json::Value, expected: &str| {
            let err = match validate(missing, missing, state, None, missing, false) {
                Ok(_) => panic!("expected refusal for {state}"),
                Err(e) => e,
            };
            assert!(
                err.contains(expected),
                "expected {expected:?} in {err:?} for {state}"
            );
        };
        check(
            &json!({"tool":"agy","proof_owner":{"name":"owner"},"service_actions":[],"unattended":true}),
            "agy worker cannot use proof sessions",
        );
        check(
            &json!({"tool":"opencode","proof_owner":{"name":"owner"},"service_actions":[],"unattended":true}),
            "opencode worker cannot use proof sessions",
        );
        check(
            &json!({"tool":"agy","proof_owner":null,"service_actions":null,"unattended":true}),
            "invalid service_actions",
        );
        check(
            &json!({"tool":"agy","proof_owner":null,"service_actions":"asc-read","unattended":true}),
            "invalid service_actions",
        );
        check(
            &json!({"tool":"agy","proof_owner":null,"service_actions":[1],"unattended":true}),
            "invalid service_actions",
        );
        check(
            &json!({"tool":"agy","proof_owner":null,"service_actions":["jira-read"],"unattended":false}),
            "agy worker cannot honor ask-first",
        );
        check(
            &json!({"tool":"opencode","proof_owner":null,"service_actions":["jira-read"],"unattended":true}),
            "issue #286",
        );
        check(
            &json!({"tool":"opencode","proof_owner":null,"service_actions":["jira-write"],"unattended":true}),
            "docs/opencode.md",
        );
        // agy with read and write service actions passes the action gate and proceeds to check_agy.
        let agy_err = match validate(
            missing,
            missing,
            &json!({"tool":"agy","proof_owner":null,"service_actions":["jira-read","jira-write"],"unattended":true}),
            None,
            missing,
            false,
        ) {
            Ok(_) => panic!("expected missing home settings error"),
            Err(e) => e,
        };
        assert!(
            !agy_err.contains("service_actions") && !agy_err.contains("proof"),
            "unexpected action refusal for agy: {agy_err}"
        );
    }

    #[test]
    fn resolved_records_allows_single_owned_checkout_link_and_refuses_unsafe_links() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let home = root.join("home");
        let real = root.join("real-checkout");
        let records = real.join("tmp/plot-session");
        std::fs::create_dir_all(&records).unwrap();
        std::fs::create_dir_all(home.join(".slopmeister")).unwrap();
        symlink(&real, home.join(".slopmeister/checkout")).unwrap();

        let default_dir = home.join(".slopmeister/checkout/tmp/plot-session");
        assert_eq!(
            super::terminal::resolved_records_in(&home, default_dir.clone()).unwrap(),
            records
        );

        // Chained links (including trailing slash, dot, and parent-dir variants) must be refused.
        let mid = root.join("mid");
        symlink(&real, &mid).unwrap();
        for chained in [
            mid.clone(),
            std::path::PathBuf::from(format!("{}/", mid.display())),
            mid.join("."),
            mid.join("../real-checkout"),
        ] {
            std::fs::remove_file(home.join(".slopmeister/checkout")).unwrap();
            symlink(&chained, home.join(".slopmeister/checkout")).unwrap();
            assert_eq!(
                super::terminal::resolved_records_in(&home, default_dir.clone()).unwrap_err(),
                "unsafe launcher storage: link chain",
                "chained target accepted: {}",
                chained.display()
            );
        }
        std::fs::remove_file(home.join(".slopmeister/checkout")).unwrap();
        symlink(&real, home.join(".slopmeister/checkout")).unwrap();

        // Symlinked plot-session inside checkout must be refused.
        let escaped = root.join("escaped");
        std::fs::create_dir_all(&escaped).unwrap();
        std::fs::remove_dir(&records).unwrap();
        symlink(&escaped, &records).unwrap();
        assert_eq!(
            super::terminal::resolved_records_in(&home, default_dir.clone()).unwrap_err(),
            "unsafe launcher storage: link chain"
        );
        std::fs::remove_file(&records).unwrap();
        std::fs::create_dir_all(&records).unwrap();

        // World-writable target must be refused.
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(
            super::terminal::resolved_records_in(&home, default_dir.clone()).unwrap_err(),
            "unsafe launcher storage: world-writable"
        );
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();

        // Arbitrary symlinked state dir outside checkout must be refused.
        let foreign_link = root.join("state-link");
        symlink(&records, &foreign_link).unwrap();
        assert_eq!(
            super::terminal::resolved_records_in(&home, foreign_link).unwrap_err(),
            "unsafe launcher storage: link chain"
        );
    }

    #[test]
    fn verify_refuses_linked_or_outside_records_evidence_for_agy() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let records = root.join("records");
        let outside = root.join("outside");
        std::fs::create_dir_all(&records).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let ws = root.join("ws");
        let kickoff = records.join("demo.md");
        std::fs::write(&kickoff, "Mode: spine\n").unwrap();
        let line =
            json!({"type":"user","cwd":ws,"sessionId":"s1","message":{"content":"Mode: spine"}});
        let good = records.join("demo.agy.jsonl");
        std::fs::write(&good, format!("{line}\n")).unwrap();
        let outside_file = outside.join("demo.agy.jsonl");
        std::fs::write(&outside_file, format!("{line}\n")).unwrap();
        let linked = records.join("linked.agy.jsonl");
        symlink(&good, &linked).unwrap();

        let receipt = |evidence: &Path| {
            json!({
                "workspace": ws,
                "kickoff": kickoff,
                "kickoff_sha256": crate::workspace::hash(b"Mode: spine"),
                "delivery": {"tool": "agy", "session": "s1", "evidence": evidence},
            })
        };
        super::verify(&receipt(&good)).unwrap();
        assert_eq!(
            super::verify(&receipt(&linked)).unwrap_err(),
            "unsafe delivery evidence: link chain"
        );
        assert_eq!(
            super::verify(&receipt(&outside_file)).unwrap_err(),
            "unsafe delivery evidence: outside the records folder"
        );
    }
}
