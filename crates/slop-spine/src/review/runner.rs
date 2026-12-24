use crate::profile::Choice;
use regex::Regex;
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    os::unix::process::CommandExt,
    path::Path,
    sync::{
        LazyLock,
        atomic::{AtomicI32, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Debug, Deserialize, serde::Serialize)]
pub struct Observation {
    pub model: String,
    pub effort: String,
    pub passed: bool,
    pub score: Option<u8>,
    #[serde(flatten)]
    pub(super) evidence: super::evidence::Evidence,
}

pub struct RunOutcome {
    pub observation: Observation,
    pub duration: Duration,
    pub tokens: serde_json::Value,
}

#[derive(Debug)]
pub struct RunFailure {
    pub message: String,
    pub cause: &'static str,
    pub spawned: bool,
    pub duration: Duration,
    pub tokens: serde_json::Value,
    pub exit_code: Option<i32>,
    pub response: Option<String>,
    pub stdout_tail: Option<String>,
    pub stderr_tail: Option<String>,
}

impl RunFailure {
    fn pre_spawn(message: impl Into<String>) -> Box<Self> {
        Box::new(Self {
            message: message.into(),
            cause: "pre_spawn",
            spawned: false,
            duration: Duration::ZERO,
            tokens: serde_json::Value::Null,
            exit_code: None,
            response: None,
            stdout_tail: None,
            stderr_tail: None,
        })
    }
}

const LOG_TAIL_BYTES: usize = 4096;
const LOG_READ_BYTES: u64 = 64 * 1024;

// The rules of the first failure log. Keep them unchanged, so later rules can only mask more.
static INSTALLED: LazyLock<[Regex; 8]> = LazyLock::new(|| {
    [
        r"(?s)-----BEGIN [^-]*PRIVATE KEY-----(?:.*?-----END [^-]*PRIVATE KEY-----|.*)",
        r#"[A-Za-z][A-Za-z0-9+.-]*://[^/\s:@]+:[^/\s@]+@[^\s"'<>]*|op://[^\s"'<>]+"#,
        concat!(
            r"\b(?:sk-[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9_]+|github_pat_[A-Za-z0-9_]+|",
            r"glpat-[A-Za-z0-9_-]+|xox[abprs]-[A-Za-z0-9-]+|AKIA[0-9A-Z]{16}|",
            r"AIza[0-9A-Za-z_-]{20,}|notion_[A-Za-z0-9_-]+|secret_[A-Za-z0-9_-]+|",
            r"eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)?)"
        ),
        r"(?i)(\bbearer\s+)\S+",
        r#"--(?:user|auth)(?:=|\s)(?:"(?:\\.|[^"\n])*"|'(?:\\.|[^'\n])*'|\S+)"#,
        r#"(?i)("(?:authorization|cookie|set-cookie|x-api-key|x-auth-token)"\s*:\s*")(?:\\.|[^"\n])*(")"#,
        r"(?im)(^[ \t]*(?:authorization|cookie|set-cookie|x-api-key|x-auth-token)\s*:\s*)[^\n\r]*",
        concat!(
            r"(?i)(\b(?:password|passwd|passphrase|secret|credential|api[\s_-]?key|",
            r#"(?:access|auth|signing|private)[\s_-]*key|token|authorization|cookie|set-cookie)\b["']?\s*[:=]\s*)"#,
            r#"(?:"(?:\\.|[^"\n])*"|'(?:\\.|[^'\n])*'|\S+)"#
        ),
    ]
    .map(|rule| Regex::new(rule).unwrap())
});

// The one masking rule for review output and the failure log. Group 1 is the label that stays
// readable. Mask before any cut, a partial credential is still private.
pub fn redact(text: &str) -> String {
    const LABEL: &str = r"(?:password|passwd|passphrase|secret|credentials?|api[\s_-]?key|(?:access|auth|signing|private|secret)[\s_-]*key|token)";
    const QUOTED: &str = r#"\\*(?:"{3}(?s:.*?)"{3}|(?:"(?:\\.|[^"\n])*"?|'(?:\\.|[^'\n])*'?|`+[^`\n]*`*)[^\s,;)}\]]*)"#;
    // A value can hold further labels, as in credentials: {"password": "x"}.
    const NESTED: &str = r#"(?:[^\s"'`]*(?:LABEL|\w|"[\w -]+"|'[\w -]+'|`[\w -]+`|\\["'][\w -]+\\+["'])\s*[:=]\s*)*"#;
    // A digit, a sign or mixed letters make a word a value. "token budget" is normal text.
    const WORD: &str = r"(?-i:\S*(?:\d|[a-z][A-Z]|[A-Z]{2}[a-z]|\w[!?@#$%^&*+=~]\w|\w[@#$%^&*+=~]|[@#$%^*+~]\w)\S*)";
    static RULES: LazyLock<[Regex; 18]> = LazyLock::new(|| {
        [
            r"\x1b\[[0-?]*[ -/]*[@-~]|[\p{Cc}\p{Cf}&&[^\n\t]]",
            // The value of any other name or option starts here. Group 1 is its opening quote.
            concat!(
                r#"(?:[\w)\]-]\\*["'`*]*\s*(?:!?=+>?|:=?)[\s*(\[{]*|(?:^|[^\w-])-(?:-\w|[A-Za-z])[\w.-]*[=\s]\s*)"#,
                r#"(?:[$\w]{0,2}(\\*(?:"(?:\\*"(?:\\*"|\b))?|'(?:''|'\b)?|``?))|)"#
            ),
            // Plain: no digit or no letter, a hash, version, time, number, link, path or code.
            // The first letter stands before the word, a colon there means a port or a code path.
            concat!(
                r"^(?s:.)(?:\D*|\P{L}*|(?:(?i:sha)-?\d{3}[:-]?)?[0-9a-f]*|(?:v\d+\.|\d{4}-\d\d-\d\dT)?",
                r"[\d:.,_+-]+(?:Z|[num]?s|[kKMG]i?B|[iuf]\d+|[iu]size|(?:alpha|beta|rc)[.\d]*)?|",
                r"(?:[a-z+]+:)?//[\w-]+[.:][\w.:-]*(?:/.*)?|(?:\.\.?|~|/[a-z]{3,})/.*|\w+(?:::\w+)+|",
                r"[\w./~-]+\.(?:rs|md|toml|json|ya?ml|sh|py|js|ts|lock|log|txt)[:\d-]*|[\w:.]+!?\(.*\))[.:\\]*$|",
                r"^:(?:\d{2,5}/.*|(?::+\w+)+)$"
            ),
            r"[A-Za-z0-9+/=_-]{32,}",
            r"\x00+",
            // The password after the short option of a command. Other options and lines stay. Each
            // command has a rule of its own, because one rule for all of them is slow on a long line.
            r"(START(?:mysql|mariadb)[\w-]*GAP-p)(?:QUOTED|[^\s=]\S*)",
            r"(STARTredis-cliGAP-aSPACE+)(?:QUOTED|[^\s=]\S*)",
            concat!(
                r#"(STARTdockerSPACE+(?:-[^\s"']*(?:CLOSED|\S*)(?:SPACE+(?:CLOSED|[^\s-]\S*))?SPACE+)*"#,
                r"loginGAP-p(?:=|SPACE)*)(?:QUOTED|[^\s=]\S*)"
            ),
            r"(STARTsshpassSPACE+(?:-(?:v+|v*PSPACE*(?:CLOSED|\S+))SPACE+)*-v*pSPACE*)(?:QUOTED|[^\s=]\S*)",
            // Real forms that the installed rules miss.
            concat!(
                r"(?s)-----BEGIN [^-]*PRIVATE KEY BLOCK-----(?:.*?-----END [^-]*PRIVATE KEY BLOCK-----|.*)|",
                r"[A-Za-z0-9+/=\\\s]*-----END [^-]*PRIVATE KEY[^-]*-----"
            ),
            // A letter after user: is a password even when the text ends before the @. A port is not.
            concat!(
                r"[A-Za-z][A-Za-z0-9+.-]*://(?:[^/\s:@]*:\d*[A-Za-z]|[^/\s@]+@|hooks\.slack\.com/|",
                r#"[^\s"'<>]*(?:/api/webhooks/|webhook\.office\.com/|/bot\d+:))[^\s"'<>]*"#
            ),
            r#"(?i)([?&](?:[\w.-]*[_.-])?(?:sig|signature|code|auth|(?:api|access|auth|secret)?key)=)[^\s&"'<>]+"#,
            r"(?i)((?:\bcookie|passphrase|authorization)[`*]*\s*[:=][\s*]*)[^\n]*",
            // The login after curl -u, in JSON config files such as Docker's, of npm and of a session.
            r#"(?i)(\s-[a-z]*u\s+)(?:"[^\s":]*:(?:\\.|[^"\n])*"?|'[^\s':]*:[^'\n]*'?|[^\s:"']*:\S+)"#,
            r#"(?i)(\bbearer\s+|\\*["'](?:auth|pass|pwd|pin)\\*["']\s*:\s*|\b(?:_auth|[a-z]*sessionid)\s*=\s*)(?:QUOTED|[^\s;]+)"#,
            // The values are a quoted text, a login scheme, a YAML block, a typed literal or one word.
            concat!(
                r"(?i)([\w-]*(?:LABEL|authorization|passcode|pwd|[_-]pass|(?-i:_(?:KEY|PAT|AUTH)))\b",
                r#"[\\"'`*]*\s*(?:=>|!?[:=]+)[\s*]*|--[\w-]*(?:LABEL|user|auth|key|passcode|pwd|[_-]pass)(?:=|\s+))"#,
                r"NESTED(?:QUOTED|(?:basic|digest|negotiate|oauth|token|aws4\S*)\s[^\n]*|",
                r#"[|>][+-]?[ \t]*(?:\n[ \t]+[^\n]*)+|[&\w][^\n"=]{0,40}=\s*QUOTED|\S+)"#
            ),
            r"(?i)\b(LABEL\s+(?:(?:is|was):?\s+)?)WORD",
            concat!(
                r"(?:\bsk-|gh[pousr]_|github_pat_|glpat-|xox[abprs]-|AKIA|AIza)[A-Za-z0-9_-]+|",
                r"eyJ[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]*)+|",
                r"(?:\b|\\[nrt])(?:[rs]k_(?:live|test)_|whsec_|SG\.|pypi-AgE|hv[sbr]\.)[\w+/=.-]{8,}|\{S?SHA\d*\}[\w+/=]+"
            ),
        ]
        .map(|rule| {
            let rule = rule.replace("NESTED", NESTED).replace("LABEL", LABEL);
            let rule = rule.replace("QUOTED", QUOTED).replace("WORD", WORD);
            // A longer gap ends with the sentence or the code span, but not inside of quotes.
            let far = r"(?:[^\n|;&`.,]|[.,][^\s']|[ \t=](?:-[A-Za-z])?CLOSED|\\\n|[.,]SPACE+-)*?";
            let gap = format!(r"SPACE(?:(?:(?:[^\n|;&]|\\\n){{0,100}}?|{far}[.,]?)SPACE)??");
            let rule = rule.replace("GAP", &gap).replace("START", r"(?:\b|\\[nrt])");
            let closed =
                r#"(?:\\*(?:"[^"\n]*"|'[^'\n]*')|"(?:\\.|[^"\\\n])*")"#;
            let rule = rule.replace("CLOSED", closed);
            let rule = rule.replace("SPACE", r"(?:[ \t]|\\\n)");
            Regex::new(&rule).unwrap()
        })
    });
    let [controls, named, plain, run, marks, added @ ..] = &*RULES;
    let text = controls.replace_all(text, "");
    // The installed rules run one after the other, as in the old log, so all that it hides stays
    // hidden. A hit keeps its length, so every later rule can mark its hits from the original text.
    let mut clean = text.to_string();
    for rule in &*INSTALLED {
        let blank = |hit: &regex::Captures| {
            let part = |n| hit.get(n).map_or("", |part| part.as_str());
            let hidden = hit.get_match().len() - part(1).len() - part(2).len();
            // The old log wrote one space after Bearer and kept the line breaks of other labels.
            let bearer = !part(1).contains([':', '=']);
            let space = if bearer { " " } else { "\n" };
            part(1).replace('\n', space) + &"\0".repeat(hidden) + part(2)
        };
        clean = rule.replace_all(&clean, blank).into_owned();
    }
    let mut clean = clean.into_bytes();
    // A shell keeps its folder in a variable that is named like a password. Only a path below a
    // usual folder stays readable, because a password can start with a slash, too.
    static FOLDER: LazyLock<Regex> = LazyLock::new(|| {
        let roots = "home|Users|Volumes|private|root|tmp|var|opt|usr|srv|mnt";
        let rule = format!(r#"^(?:OLD)?PWD=["']?/(?:{roots})(?:/[\w.@+-]+)*/?["',]*$"#);
        Regex::new(&rule).unwrap()
    });
    // It stands first on its line or in quotes, as a shell or a list writes it. In a row of fields,
    // as in the login of a database, the same name is a password.
    let listed = |before: &str| {
        let near = &before[before.floor_char_boundary(before.len().saturating_sub(40))..];
        let line = near.rsplit('\n').next().unwrap_or_default();
        !before.trim_end().ends_with([';', ','])
            && (line.ends_with(['"', '\'']) || ["", "export", "declare -x"].contains(&line.trim()))
    };
    for (n, rule) in added.iter().enumerate() {
        let mut next = 0;
        while let Some(hit) = rule.captures_at(&text, next) {
            let all = hit.get_match();
            let from = hit.get(1).map_or(all.start(), |label| label.end());
            next = all.end();
            // The value of the first four can hold the next command, as in `mysql -p` or `mysql -px`.
            // The step over a long value keeps the time linear.
            if n < 4 {
                next = text.ceil_char_boundary(next.saturating_sub(200).max(from + 1));
            }
            if FOLDER.is_match(all.as_str()) && listed(&text[..all.start()]) {
                continue;
            }
            clean[from..all.end()].fill(0);
        }
    }
    // Commit hashes and long names use one letter case or no digit, so they stay.
    let kinds = ['0'..='9', 'A'..='Z', 'a'..='z'];
    let mixed = |s: &str| s.len() >= 32 && kinds.iter().all(|k| s.contains(|c| k.contains(&c)));
    for hit in run.find_iter(&text) {
        if hit.as_str().split(['/', '_', '-']).any(mixed) {
            clean[hit.range()].fill(0);
        }
    }
    let mut from = 0;
    while let Some(hit) = named.captures_at(&text, from) {
        let (start, quote) = (hit.get_match().end(), hit.get(1).map_or("", |q| q.as_str()));
        let rest = &text[start..];
        // One word up to its own closing quote, without a quote up to a separator.
        let ends = |&(i, c): &(usize, char)| {
            let closes = rest[i..].starts_with(quote) && !rest[..i].ends_with('\\');
            let glued = || rest[i + quote.len()..].starts_with(char::is_alphanumeric);
            c.is_whitespace()
                || closes && !glued() && (!quote.is_empty() || "\"'`,;&(){}<>[]\\".contains(c))
        };
        let end = start + rest.char_indices().find(ends).map_or(rest.len(), |at| at.0);
        let before = text.floor_char_boundary(start - 1);
        if end - start >= 200 || end - start >= 6 && !plain.is_match(&text[before..end]) {
            clean[start..end].fill(0);
        }
        // The word can be or hold a further name. The step over a long word keeps the time linear.
        from = text.floor_char_boundary(before.max(end.saturating_sub(200)));
    }
    let clean = String::from_utf8_lossy(&clean);
    marks.replace_all(&clean, "[REDACTED]").into_owned()
}

fn redact_tail(text: &str) -> String {
    let clean = redact(text);
    let start = clean.ceil_char_boundary(clean.len().saturating_sub(LOG_TAIL_BYTES));
    let tail = if start > 0 {
        clean[start..]
            .find('\n')
            .map_or(&clean[start..], |nl| &clean[start + nl + 1..])
    } else {
        &clean
    };
    tail.to_owned()
}

pub(super) const SAFETY_STOP: &str = "safety_stop";

// Codex reports the error that ends a run on its last line, only the used tokens can follow.
// The same words anywhere else come from the reviewer or from the reviewed change.
fn safety_stop(stderr: &str) -> bool {
    static STOP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?:^|\n)ERROR: This (?:content|request) (?:was|has been) flagged for possible ",
            r"(?:cybersecurity|biological) risk[^\n]*(?:\ntokens used\n[\d,]+)?\s*$"
        ))
        .unwrap()
    });
    STOP.is_match(stderr)
}

fn read_tail(file: &mut File, jsonl: bool) -> Option<String> {
    let len = file.metadata().ok()?.len();
    if len == 0 {
        return None;
    }
    let start = len.saturating_sub(LOG_READ_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(LOG_READ_BYTES).read_to_end(&mut bytes).ok()?;
    let raw = String::from_utf8_lossy(&bytes);
    // Drop a partial first line when seeking mid-file so a clipped header cannot lose its label.
    let aligned = if start > 0 {
        raw.find('\n').map_or("", |nl| &raw[nl + 1..])
    } else {
        raw.as_ref()
    };
    if aligned.trim().is_empty() {
        return None;
    }
    if jsonl {
        // Keep only non-tool diagnostic summaries from NDJSON streams, never raw tool output.
        let mut lines = Vec::new();
        // Plain lines can hold one private value, also around an event, so mask them together.
        let mut plain = String::new();
        for line in aligned.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
                let kind = val["type"].as_str().or_else(|| val["event"].as_str());
                if matches!(kind, Some("result" | "error" | "init" | "system")) {
                    if let Some(resp) = val["result"]["response"]
                        .as_str()
                        .or_else(|| val["result"]["error"].as_str())
                        .or_else(|| val["result"].as_str())
                        .or_else(|| val["error"].as_str())
                    {
                        lines.push(redact_tail(resp));
                    } else if let Some(k) = kind {
                        lines.push(format!("event:{k}"));
                    }
                }
            } else {
                plain.push_str(line);
                plain.push('\n');
            }
        }
        if !plain.is_empty() {
            lines.insert(0, redact_tail(plain.trim_end()));
        }
        let joined = lines.join("\n");
        let redacted = redact_tail(&joined);
        return (!redacted.trim().is_empty()).then_some(redacted);
    }
    let redacted = redact_tail(aligned);
    (!redacted.trim().is_empty()).then_some(redacted)
}

mod telemetry;
use telemetry::LIMIT;

fn schema() -> serde_json::Value {
    let rows = |fields: &[&str]| {
        let mut properties = serde_json::Map::new();
        for &name in fields {
            let kind = if name == "line" { "integer" } else { "string" };
            properties.insert(name.into(), json!({"type":kind}));
        }
        json!({"type":"array","items":{"type":"object","properties":properties,
            "required":fields,"additionalProperties":false}})
    };
    json!({"type":"object","additionalProperties":false,
    "required":["passed","score","reason","findings","scenarios","guide_findings"],
    "properties":{
        "passed":{"type":"boolean"},"score":{"type":"integer"},"reason":{"type":"string"},
        "findings":rows(&["severity","file","line","title","failure","suggested_action"]),
        "scenarios":rows(&["id","status","reason"]),
        "guide_findings":rows(&["scenario","problem"])
    }})
}

static STOP: AtomicI32 = AtomicI32::new(0);
extern "C" fn interrupt(signal: i32) {
    STOP.store(signal, Ordering::Relaxed)
}
unsafe extern "C" {
    fn signal(signal: i32, handler: usize) -> usize;
}

// The reviewer has its own process group, so a signal to the review does not reach it.
pub(super) fn catch_signals() -> std::io::Result<()> {
    const IGNORED: usize = 1;
    for sig in [Signal::INT, Signal::TERM, Signal::HUP] {
        // SAFETY: the command owns these dispositions until exit. The handler only stores an atomic.
        let old = unsafe { signal(sig.as_raw(), interrupt as extern "C" fn(i32) as usize) };
        if old == usize::MAX {
            return Err(std::io::Error::last_os_error());
        }
        // A review started with nohup outlives its terminal.
        if sig == Signal::HUP && old == IGNORED {
            // SAFETY: as above, this puts the earlier disposition back.
            unsafe { signal(sig.as_raw(), IGNORED) };
        }
    }
    Ok(())
}

// End a reviewer. It gets the time to end the commands it started in groups of their own.
pub(crate) fn stop(group: Pid, mut reap: impl FnMut()) {
    for signal in [Signal::TERM, Signal::KILL] {
        let _ = kill_process_group(group, signal);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            reap();
            if test_kill_process_group(group).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// A client that does not know an option ends with this line before it reads its input. Codex can
/// print a warning about its folder first.
const NO_EFFORT: &str = "error: unexpected argument '--effort' found";

/// How long a reviewer may run. It is told the time, because a run that is ended has no verdict.
const MINUTES: i64 = 30;

fn time_left(now: i64) -> String {
    let clock = |at: i64| format!("{:02}:{:02} UTC", at / 3600 % 24, at / 60 % 60);
    format!(
        "You have {MINUTES} minutes. At {} this run is ended, and without your report there is no verdict. Look at the clock between steps and report by {} with what you have.",
        clock(now + MINUTES * 60),
        clock(now + (MINUTES - 5) * 60)
    )
}

pub fn execute(
    cwd: &Path,
    selection: &Choice,
    prompt: &str,
    scratch: Option<&super::Scratch>,
    directories: &[std::path::PathBuf],
) -> std::result::Result<RunOutcome, Box<RunFailure>> {
    let run = |old| attempt(cwd, selection, prompt, scratch, directories, old);
    match run(false) {
        // Codex before 0.180.0 takes the effort only as a setting.
        Err(e)
            if selection.tool == "codex"
                && e.exit_code == Some(2)
                && e.stderr_tail
                    .as_deref()
                    .is_some_and(|s| s.lines().any(|line| line == NO_EFFORT)) =>
        {
            run(true)
        }
        done => done,
    }
}

fn attempt(
    cwd: &Path,
    selection: &Choice,
    prompt: &str,
    scratch: Option<&super::Scratch>,
    directories: &[std::path::PathBuf],
    old_effort: bool,
) -> std::result::Result<RunOutcome, Box<RunFailure>> {
    let session = scratch.map(|scratch| scratch.s);
    let council = session.is_none();
    let full = session
        .map(|s| crate::resolve::full_permission(&selection.tool, &s.settings.plot))
        .transpose()
        .map_err(RunFailure::pre_spawn)?
        .unwrap_or(false);
    let mut cmd = crate::ship::child(cwd, &selection.tool).map_err(RunFailure::pre_spawn)?;
    if let Some(scratch) = scratch {
        // Generated files name the checkout, so a build must not reach the target of the worktree.
        cmd.env("CARGO_TARGET_DIR", scratch.dir.join("target"));
    }
    // Only a request. A reviewer that writes elsewhere leaves its files there.
    let place = match scratch {
        Some(scratch) if full => format!(
            " Keep every file and copy you make inside {}.",
            scratch.dir.display()
        ),
        _ => String::new(),
    };
    let model = &selection.model;
    let effort = &selection.effort;
    let mut input = tempfile::tempfile().map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
    let role = if full {
        "You may run commands, single tests and the scenarios of the guide, if there is one, but not the full test suite or the full gate. Use the finished programs that the request names and build nothing yourself. Report a scenario as could_not_run when its program is missing. End each test that you start after 5 minutes at the latest. Do not edit the reviewed files, publish or contact anyone."
    } else {
        "Review read-only."
    };
    let prompt = format!(
        "{role}{place} {} Report only JSON with passed (boolean), score (1 to 10), a short reason, findings (severity, file, line, title, failure, suggested_action), scenarios (unique id, status, reason) and guide_findings (scenario, problem). Put scratch guide wording and path notes in guide_findings, separate from product findings. Use pass only for tests you ran successfully, fail for failures including setup errors, and could_not_run for unrun tests. Do not reproduce secrets, logs or private inputs.\n{prompt}",
        time_left(crate::now())
    );
    let message = json!({"role":"user","content":prompt});
    match selection.tool.as_str() {
        "claude" => {
            let settings = json!({"type":"control_request","request_id":"settings","request":{"subtype":"get_settings"}});
            let user = json!({"type":"user","message":message});
            writeln!(input, "{settings}\n{user}")
        }
        "agy" => writeln!(input, "{}", json!({"event":"user","message":message})),
        _ => writeln!(input, "{prompt}"),
    }
    .map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
    input
        .rewind()
        .map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
    if let Some(s) = session {
        crate::ship::workspace(s).map_err(RunFailure::pre_spawn)?;
    }
    let schema_file;
    match selection.tool.as_str() {
        "claude" => {
            if let Some(s) = session {
                // A frozen review checkout has no launcher files. Use the verified
                // session denies without accepting settings from the reviewed tree.
                let text = crate::read(&s.repo().join(".claude/access-settings.json"), false)
                    .map_err(RunFailure::pre_spawn)?;
                let access: serde_json::Value = serde_json::from_str(&text)
                    .map_err(|_| RunFailure::pre_spawn("invalid Claude reviewer permissions"))?;
                let deny = access["permissions"]["deny"]
                    .as_array()
                    .filter(|a| {
                        !a.is_empty() && a.iter().all(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                    })
                    .ok_or_else(|| RunFailure::pre_spawn("missing Claude reviewer denies"))?;
                cmd.args([
                    "--setting-sources",
                    "",
                    "--disable-slash-commands",
                    "--settings",
                ])
                .arg(json!({"permissions":{"deny":deny}}).to_string());
            }
            if full {
                cmd.args([
                    "--permission-mode",
                    "bypassPermissions",
                    "--tools",
                    "Bash,Read,Grep,Glob",
                ]);
            } else {
                cmd.args([
                    "--permission-mode",
                    if council { "auto" } else { "dontAsk" },
                    "--tools",
                    "Read,Grep,Glob",
                    "--restricted",
                ]);
            }
            cmd.args([
                "-p",
                "--model",
                model,
                "--effort",
                effort,
                "--strict-mcp-config",
                "--no-session-persistence",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
            ])
        }
        "agy" => {
            let path = Path::new(
                &std::env::var_os("HOME").ok_or_else(|| RunFailure::pre_spawn("missing HOME"))?,
            )
            .join(".gemini/antigravity-cli/settings.json");
            let absent = |e: std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
            if !path.symlink_metadata().is_err_and(absent) {
                let text = crate::read_mode(&path, slop_core::api::paths::OWN_GROUP)
                    .map_err(RunFailure::pre_spawn)?;
                let settings: serde_json::Map<String, serde_json::Value> =
                    serde_json::from_str(&text)
                        .map_err(|_| RunFailure::pre_spawn("invalid agy settings"))?;
                if settings.get("useG1Credits").is_some_and(|v| v != false) {
                    return Err(RunFailure::pre_spawn("agy paid credits enabled"));
                }
            }
            if full {
                cmd.args(["--settings",r#"{"useG1Credits":false,"toolPermission":"always-proceed","enableTerminalSandbox":false}"#]);
            } else {
                cmd.args([
                    "--mode",
                    "plan",
                    "--sandbox",
                    "--settings",
                    r#"{"useG1Credits":false}"#,
                ]);
            }
            cmd.args([
                "--model",
                model,
                "--effort",
                effort,
                "--disable-slash-commands",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--print",
                "",
            ])
        }
        "codex" => {
            if cwd.as_os_str().as_encoded_bytes().contains(&b'\n') {
                return Err(RunFailure::pre_spawn("invalid review directory"));
            }
            schema_file = match scratch {
                Some(scratch) => tempfile::NamedTempFile::new_in(&scratch.dir),
                None => tempfile::NamedTempFile::new(),
            }
            .map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
            serde_json::to_writer(&schema_file, &schema())
                .map_err(|_| RunFailure::pre_spawn("cannot write verdict schema"))?;
            cmd.arg("exec");
            if full {
                cmd.arg("--dangerously-bypass-approvals-and-sandbox");
            } else {
                cmd.args(["--sandbox", "read-only"]);
                if session.is_some_and(|s| s.launch.directory) {
                    cmd.arg("--skip-git-repo-check");
                }
            }
            cmd.args(["--ephemeral", "--color", "never", "--model", model]);
            if old_effort {
                cmd.args(["--config", &format!("model_reasoning_effort='{effort}'")]);
            } else {
                cmd.args(["--effort", effort]);
            }
            cmd.arg("--output-schema").arg(schema_file.path()).arg("-")
        }
        _ => return Err(RunFailure::pre_spawn("unsupported reviewer")),
    };
    for dir in directories {
        cmd.arg("--add-dir").arg(dir);
    }
    let mut output = tempfile::tempfile().map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
    let mut diagnostics = tempfile::tempfile().map_err(|e| RunFailure::pre_spawn(e.to_string()))?;
    let codex = selection.tool == "codex";
    // Stream transcripts and stderr include tool results. Bound the raw data
    // separately from the verdict, never print raw streams, and persist only a
    // bounded, redacted failure record per mode in the private session folder on error.
    const STREAM_LIMIT: u64 = 32 * LIMIT;
    let within_limits = || {
        output
            .metadata()
            .is_ok_and(|m| m.len() <= if codex { LIMIT } else { STREAM_LIMIT })
            && diagnostics
                .metadata()
                .is_ok_and(|m| m.len() <= STREAM_LIMIT)
    };
    let mut child = cmd
        .process_group(0)
        .stdin(input)
        .stdout(
            output
                .try_clone()
                .map_err(|e| RunFailure::pre_spawn(e.to_string()))?,
        )
        .stderr(
            diagnostics
                .try_clone()
                .map_err(|e| RunFailure::pre_spawn(e.to_string()))?,
        )
        .spawn()
        .map_err(|_| RunFailure::pre_spawn("reviewer unavailable"))?;
    let group = Pid::from_child(&child);
    let start = Instant::now();
    let fail = |message: &str,
                cause: &'static str,
                exit_code: Option<i32>,
                response: Option<String>,
                output: &mut File,
                diagnostics: &mut File| {
        let redacted_response = response
            .map(|r| redact_tail(&r))
            .filter(|r| !r.trim().is_empty());
        let stdout_tail = if redacted_response.is_some() {
            None
        } else {
            read_tail(output, !codex)
        };
        Box::new(RunFailure {
            message: message.into(),
            cause,
            spawned: true,
            duration: start.elapsed(),
            tokens: telemetry::tokens(&selection.tool, output, diagnostics),
            exit_code,
            response: redacted_response,
            stdout_tail,
            stderr_tail: read_tail(diagnostics, false),
        })
    };
    let recorded = scratch.map_or(Ok(true), |scratch| scratch.reviewer(group));
    if recorded != Ok(true) && (recorded.is_err() || matches!(child.try_wait(), Ok(None))) {
        stop(group, || drop(child.try_wait()));
        return Err(fail(
            "cannot record the reviewer",
            "record_failed",
            None,
            None,
            &mut output,
            &mut diagnostics,
        ));
    }
    let exit_code;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if test_kill_process_group(group).is_ok() {
                    let _ = kill_process_group(group, Signal::KILL);
                    return Err(fail(
                        "reviewer left running processes",
                        "leftover_processes",
                        status.code(),
                        None,
                        &mut output,
                        &mut diagnostics,
                    ));
                }
                if !status.success() {
                    let mut failure = fail(
                        "reviewer command failed",
                        "command_failed",
                        status.code(),
                        None,
                        &mut output,
                        &mut diagnostics,
                    );
                    if codex
                        && status.code() == Some(1)
                        && failure.stderr_tail.as_deref().is_some_and(safety_stop)
                    {
                        failure.message = "the provider stopped the reviewer for safety".into();
                        failure.cause = SAFETY_STOP;
                    }
                    return Err(failure);
                }
                exit_code = status.code();
                break;
            }
            Ok(None) if STOP.load(Ordering::Relaxed) != 0 => {
                stop(group, || drop(child.try_wait()));
                return Err(fail(
                    "review interrupted",
                    "interrupted",
                    None,
                    None,
                    &mut output,
                    &mut diagnostics,
                ));
            }
            Ok(None)
                if start.elapsed() < Duration::from_secs(60 * MINUTES as u64)
                    && within_limits() =>
            {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = kill_process_group(group, Signal::KILL);
                let _ = child.wait();
                return Err(fail(
                    "reviewer exceeded time or output limit",
                    "limit_exceeded",
                    None,
                    None,
                    &mut output,
                    &mut diagnostics,
                ));
            }
        }
    }
    if !within_limits() {
        return Err(fail(
            "reviewer output too large",
            "limit_exceeded",
            exit_code,
            None,
            &mut output,
            &mut diagnostics,
        ));
    }
    output.rewind().map_err(|e| {
        fail(
            &e.to_string(),
            "read_error",
            exit_code,
            None,
            &mut output,
            &mut diagnostics,
        )
    })?;
    diagnostics.rewind().map_err(|e| {
        fail(
            &e.to_string(),
            "read_error",
            exit_code,
            None,
            &mut output,
            &mut diagnostics,
        )
    })?;
    let parsed = {
        let stdout_reader = output.try_clone().map_err(|e| {
            fail(
                &e.to_string(),
                "read_error",
                exit_code,
                None,
                &mut output,
                &mut diagnostics,
            )
        })?;
        let stderr_reader = diagnostics.try_clone().map_err(|e| {
            fail(
                &e.to_string(),
                "read_error",
                exit_code,
                None,
                &mut output,
                &mut diagnostics,
            )
        })?;
        telemetry::parse(
            stdout_reader.take(STREAM_LIMIT),
            stderr_reader,
            selection,
            council,
        )
    };
    match parsed {
        Ok(observation) => Ok(RunOutcome {
            observation,
            duration: start.elapsed(),
            tokens: telemetry::tokens(&selection.tool, &mut output, &mut diagnostics),
        }),
        Err(err) => Err(fail(
            err.message,
            err.cause,
            exit_code,
            err.response,
            &mut output,
            &mut diagnostics,
        )),
    }
}

#[test]
fn a_reviewer_is_told_an_end_time_past_midnight() {
    let told = time_left(((23 * 60) + 50) * 60);
    assert!(told.contains("At 00:20 UTC this run is ended"), "{told}");
    assert!(told.contains("report by 00:15 UTC"), "{told}");
}

#[test]
fn redact_tail_masks_multi_value_headers_and_keeps_ordinary_text() {
    let input = concat!(
        "\x1b[31moutputTokens=42\x1b[0m https://example.invalid/run\n",
        "Cookie: a=1; session=secret-cookie-2\n",
        "Authorization: Basic dXNlcjpwYXNz extra\n",
        "{\"authorization\":\"Basic json-secret\",\"outputTokens\":99,\"url\":\"https://example.invalid/ok\"}\n",
        "Bearer tok-123 and api_key: \"secret\\\"part2\" and private_key=pk-888 and ghp_secret999\n",
        "--user \"alice:space pass\" https://alice:pw99@example.invalid/path op://vault/item/pw\n",
        "-----BEGIN PRIVATE KEY-----\nabc123\n-----END PRIVATE KEY-----\n"
    );
    let clean = redact_tail(input);
    assert!(clean.contains("outputTokens=42"), "{clean}");
    assert!(clean.contains("https://example.invalid/run"), "{clean}");
    assert!(clean.contains("\"outputTokens\":99"), "{clean}");
    assert!(clean.contains("https://example.invalid/ok"), "{clean}");
    for leaked in [
        "\x1b",
        "secret-cookie-2",
        "dXNlcjpwYXNz",
        "extra",
        "json-secret",
        "tok-123",
        "part2",
        "pk-888",
        "space pass",
        "ghp_secret999",
        "pw99",
        "vault/item",
        "abc123",
    ] {
        assert!(!clean.contains(leaked), "leaked {leaked} in {clean}");
    }

    // Seeking mid-file drops the partial first line so a clipped header cannot leak its tail.
    let mut big = tempfile::tempfile().unwrap();
    let pad = "a".repeat((LOG_READ_BYTES as usize) + 128);
    writeln!(big, "{pad}Authorization: Basic clipped-secret-xyz").unwrap();
    writeln!(big, "safe trailing line").unwrap();
    let tail = read_tail(&mut big, false).unwrap();
    assert!(!tail.contains("clipped-secret-xyz"), "{tail}");
    assert!(tail.contains("safe trailing line"), "{tail}");
}

// Q stands only in the fake private values, so any Q in the output is a leak.
#[cfg(test)]
const FAKE: &[&str] = &[
    "api key: QQ",
    "https://user:QQ@example.invalid",
    "https://QQ7@example.invalid/1",
    "redis://:QQ@example.invalid/0",
    "db://user:QQ/QQ@example.invalid/db",
    "cut at https://user:QQ",
    "cut at https://user:7QQ",
    "op://QQ/QQ",
    "-----BEGIN PRIVATE KEY-----\nQQ",
    "-----BEGIN PGP PRIVATE KEY BLOCK-----\nQQ\n-----END PGP PRIVATE KEY BLOCK-----",
    "QQ7\nQQ/Q+==\n-----END PRIVATE KEY-----",
    "ghp_QQ",
    "log\\nghp_QQ",
    "gh\u{200b}p_QQ",
    "sk-QQ",
    "AKIAQQ7",
    "eyJabc.QQ",
    "eyJabc.QQ.QQ.QQ.QQ",
    "Cookie: a=QQ; session=QQ",
    "curl -H 'Cookie: a=QQ; session=QQ'",
    "set-cookie: a=QQ; Path=/",
    "Authorization: Basic QQ QQ",
    "curl -H 'Authorization: Basic QQ' x",
    "Authorization: Digest username=\"a\", response=\"QQ\"",
    "{\"authorization\":\"Basic QQ\",\"outputTokens\":99}",
    "{\"authorization\":\"Basic QQ QQ",
    "{\\\"password\\\":\\\"QQ one QQ\\\"}",
    "\"accessToken\": \"QQ\"",
    "Bearer QQ",
    "api_key: \"QQ\\\"QQ\" and private_key=QQ",
    "--user \"alice:QQ QQ\"",
    "--password QQ",
    "--api-key QQ",
    "db --token='QQ a QQ'",
    "password: \"QQ cut QQ",
    "password:\nQQ",
    "password QQ7",
    "the token is QQ7",
    "passphrase: QQ horse QQ",
    "credentials = QQ",
    "clientSecret: QQ",
    "secret_key: QQ",
    "SECRET_KEY = QQ",
    "GITHUB_TOKEN=QQ",
    "DB_PASSWORD=QQ",
    "AWS_SECRET_ACCESS_KEY=QQ/QQ",
    "STRIPE_KEY=sk_live_QQ",
    "MYAPP_PASS=QQ",
    "QaQ7QaQ7QaQ7QaQ7QaQ7QaQ7QaQ7QaQ7QaQ7/QQ+",
    "password: |\n  QQ\n  QQ",
    "'password' => 'QQ QQ'",
    "let token: &'static str = \"QQ QQ\";",
    "password: str = \"QQ\"",
    "if password != \"QQ\"",
    "**password:** QQ",
    "**password**: QQ",
    "`password`: `QQ QQ`",
    "curl -H 'Authorization: ApiKey QQ7' x",
    "signing key is QQ7",
    "the password was: QQ7",
    "https://example.invalid/f?X-Amz-Signature=QQ&a=1",
    "https://example.invalid/f?a=1&code=QQ",
    "https://hooks.slack.com/services/T0/B0/QQ",
    "https://example.invalid/api/webhooks/1/QQ",
    "https://example.invalid/bot12:QQ/send",
    "0e7df8981234567890abcdef1234567890abcdef/QaQ7QaQ7QaQ7QaQ7QaQ7QaQ7QaQ7QaQ7QaQ7",
    "curl -H 'Authorization: Bearer QQ' x",
    "credentials: {\"password\": \"QQ QQ\"}",
    "db_password:\n  password: 'QQ QQ'",
    "--token password: \"QQ QQ\"",
    "secret: a token='QQ QQ'",
    "password: ``QQ QQ``",
    "Authorization: Bearer\nCookie: a=QQ; session=QQ",
    "Bearer \"x\"QQ",
    "password=a=\"x\"QQ",
    "password='x'\"QQ\"",
    "password = \"\"\"QQ QQ\"\"\"",
    "curl -H 'Authorization: OAuth a=\"x1\", oauth_signature=\"QQ\"' x",
    "secret:\n  client_password: QQ",
    "password: \"https://example.invalid/cb?sig=a\\\" QQ QQ\"",
    "https://example.invalid/f?api_key=QQ&apikey=QQ&subscription-key=QQ",
    "curl -u alice:QQ https://example.invalid/x",
    "curl \\\n  -su 'alice:QQ QQ' x",
    "{\"auths\":{\"example.invalid\":{\"auth\":\"QQ==\"}}}",
    "//example.invalid/:_auth=QQ==",
    "{\"user\": \"a\", \"pass\": \"QQ QQ\"}",
    "{\\\"pwd\\\":\\\"QQ\\\"}",
    "{\"pin\": \"QQ\"}",
    "JSESSIONID=QQ; Path=/",
    "The value sk_live_QQQQQQQQ is in the log",
    "found `rk_test_QQQQQQQQ`",
    "whsec_QQQQ/QQQQ+QQ==",
    "Client::new(\"SG.QQQQ-QQQQ.QQQQ_QQQQ\")",
    "pypi-AgEQQQQQQQQ",
    "hvs.QQQQQQQQ and hvb.QQQQQQQQ",
    "db.example.invalid:5432:shop:alice:QaQ7QaQ7",
    "alice:$apr1$QaQ7QaQ7$QaQ7QaQ7QaQ7QaQ7",
    "alice:$6$QaQ7QaQ7$QaQ7QaQ7/QaQ7.QaQ7:19000:0:99999:7:::",
    "AccountName=shop;AccountKey=QaQ7+QaQ7/QaQ7==;EndpointSuffix=example.invalid",
    "client-key-data: QaQ7QaQ7QaQ7QaQ7==",
    "alice:{SHA}QQ/QQ=",
    "alice:{SSHA512}QQ==",
    "mysql -u root -pQQ shop",
    "mysqldump -p'QQ QQ' shop",
    "sshpass -pQQ ssh host",
    "sshpass -p QQ ssh host",
    "redis-cli -h cache -a QQ ping",
    "docker login -u alice -p \"QQ QQ\" example.invalid",
    "mysql -u root -pQQ -phase",
    "redis-cli -h cache -a QQ -p 6379 ping",
    "docker login \\\n  -u alice \\\n  -p QQ example.invalid",
    "docker login -u alice -pQQ example.invalid",
    "log\\nsk_live_QQQQQQQQ",
    "cmd --passcode QQ --db-pass QQ x",
    "passcode: QQ",
    "Server=db;Uid=alice;Pwd=QQ;",
    "db_pass=QQ",
    "smtp-pass: 'QQ QQ'",
];

#[test]
fn redact_keeps_normal_words_next_to_the_forms_of_a_secret() {
    for text in [
        "tests pass: 22, bypass = true, compass: north",
        "mysql -p shop, mysql --port 3306 and ssh -p 2222 host",
        "docker login -u alice && docker run -p 8080:80 image",
        "docker login\ndocker run -p 8080:80 image",
        "redis-cli -h cache -p 6379 ping",
        "sshpass -e ssh -p 2222 host, sshpass -f file ssh -p 2222 host",
        "The task_test_runner and disk_test_results stay",
        "mkdir -p build/out and cp -a one two",
        "The pypi-publish job and the names sk_live_, whsec_ and hvs. stay",
    ] {
        assert_eq!(redact(text), text);
    }
}

#[test]
fn redact_masks_values_in_long_commands() {
    for gap in [" --opt-aaa=bbb", " \\\n  --opt-aaa=bbb"] {
        let gap = gap.repeat(10);
        for text in [
            format!("mysql -u root{gap} -pQQ shop"),
            format!("mariadb -u root{gap} -p'QQ QQ' shop"),
            format!("redis-cli -h cache{gap} -a QQ ping"),
            format!("docker login -u alice{gap} -p \"QQ QQ\" example.invalid"),
            "sshpass \\\n  -v -P 'code for the host:' \\\n  -p QQ ssh host".into(),
        ] {
            assert!(!redact(&text).contains('Q'), "{text}");
        }
        let text = format!("redis-cli -h cache{gap} && cp -a one two");
        assert_eq!(redact(&text), text);
        for text in [
            format!("Run `mysql -u root{gap} -p` or `mysql -u root -pQQ shop`"),
            format!("mysql -u root{gap} -e 'select 1; select 2' -pQQ shop"),
            format!("{{\"cmd\":\"set -e\\nmysql -u root{gap} -pQQ shop\"}}"),
            format!("mysql -u root{gap} -e'select 1; select 2' -pQQ shop"),
            "docker --context prod -D login -u alice -pQQ example.invalid".into(),
            format!(
                "docker -Hunix:///run/d.sock{} login -pQQ example.invalid",
                " --tls".repeat(9)
            ),
            format!("mysql -h db.example.invalid.{gap} -pQQ shop"),
            format!("mysql -u root{gap} -h db.example.invalid. -pQQ shop"),
            format!("mysql -u root{gap} --prompt=shop, -pQQ shop"),
            format!("mysql -u root{gap} --prompt=shop, -h db -pQQ shop"),
            "sshpass -vpQQ ssh host".into(),
            r#"sshpass -P "Say \"code\" now:" -pQQ ssh host"#.into(),
        ] {
            assert!(!redact(&text).contains('Q'), "{text}");
        }
    }
    let text = r#"{"cmd":"sshpass -P \"code:\" -p QQ ssh -p 2222 host"}"#;
    assert!(!redact(text).contains('Q') && redact(text).contains("2222"));
    let words = "redis-cli fails here because the host has no name for it at all and that is what \
        the check reports each time. Use cp -a source target then.";
    assert_eq!(redact(words), words);
    // The search stays linear when many commands stand on one line.
    let start = Instant::now();
    redact(&"redis-cli -a= -ax docker login -p= mysql -p ".repeat(6_000));
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn redact_keeps_the_folder_of_a_shell() {
    for text in [
        "PWD=/home/alice/work-2/app",
        "HOME=/home/alice\nOLDPWD=/tmp\nPWD=/var/tmp/x1/\nTERM=dumb",
        "declare -x PWD=\"/srv/app\"",
        "[\"PWD=/opt/app\", \"LANG=C\"]",
    ] {
        assert_eq!(redact(text), text);
    }
    for text in [
        "PWD=/QQ",
        "PWD=/QQ/QQ",
        "PWD=/homeQQ",
        "PWD=/home/a!QQ",
        "PWD=QQ",
        "DB_PWD=/QQ",
        "DB_PWD=/home/QQ",
        "db.PWD=/home/QQ",
        "pwd=/home/QQ",
        "Server=db;UID=alice;PWD=/home/QQ;",
        "Server=db;UID=alice; PWD=/home/QQ",
        "Server=db;\nUID=alice;\nPWD=/home/QQ",
        "Server=db UID=alice PWD=/home/QQ",
    ] {
        assert!(!redact(text).contains('Q'), "{text}");
    }
}

#[test]
fn redact_masks_a_mixed_value_after_a_name_that_no_rule_knows() {
    // Do not add these names to a rule. They show that the value alone is enough.
    let names = "PHPSESSID SESSION_ID sessionId connect.sid dbpass mailpass basic_auth proxy_auth \
        SSHPASS REDISCLI_AUTH doorcode pincode otp totp_seed mfa_code license licence_nr csrf xsrf jwt \
        creds pw pswd kennwort passwort salt hmac sas AccountKey SharedAccessKey refresh nonce \
        webhook dsn login unlock cert_pw join invite recovery";
    let forms = [
        "N=V",
        "N: V",
        "{\"N\": \"V\"}",
        "N = 'V'",
        "cmd --N V x",
        "{\\\"N\\\":\\\"V\\\"}",
        "`N`: `V`",
        "a=1; N=V; b=2",
        "cmd -v --N V",
        "args: --N V",
        "args=\"--N V\"",
        "cmd --2N V",
        "cmd --N :V",
        "N=-V",
        "N=v-V",
        "N=\"\"\"V\"\"\"",
        "N='''V'''",
        "N: ``V``",
        "N=\"a\\\"V\"",
        // The value ends at its own closing quote, not at a quote inside.
        r"N='a\'V'",
        r#"{\"N\":\"V\\\"V\"}"#,
        r#"N="""a"V""""#,
        "N='''a',V'''",
        "N: ``a`V``",
        "N=\"a\"1V",
        "N=$'V'",
        "N: [\"V\"]",
        "args:--N V",
        "[a,--N V]",
    ];
    let mut leaks = Vec::new();
    for name in names.split_whitespace() {
        for form in forms {
            for value in [
                "Zx7Zbcd9Zm2Z",
                "Zx7Z/ab9Zcd+Zw==",
                "Zunter2",
                "Zorse-Zattery-42",
                "$Zx!7Z(b",
            ] {
                let text = form.replace('N', name).replace('V', value);
                if redact(&text).contains('Z') {
                    leaks.push(text);
                }
            }
        }
    }
    assert_eq!((names.split_whitespace().count(), leaks), (40, vec![]));
    let long = "Z".repeat(300);
    assert!(!redact(&format!("password={long}")).contains('Z'));
    // The step over a long word must not miss the name at its end.
    let long = "b1".repeat(150);
    assert!(!redact(&format!("a={long}: Zunter2")).contains('Z'));
    assert!(!redact("pin=äöü1234").contains('ä'));
    // The search stays linear when a long text is one name after the other.
    let start = Instant::now();
    redact(&"a:".repeat(100_000));
    redact(&"a://b.c/1:".repeat(20_000));
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn redact_masks_every_fake_value_in_both_outputs_and_at_the_cut() {
    let mut leaks = Vec::new();
    for fake in FAKE {
        let report = json!({"reason": fake, "findings": [{"title": fake}]});
        let shown = serde_json::from_value::<super::evidence::Evidence>(report).unwrap();
        if json!(shown).to_string().contains('Q') {
            leaks.push(format!("review output: {fake}"));
        }
        // Move the cut over every byte of the value.
        let cut = (0..fake.len() + 16).any(|n| {
            let tail = ".".repeat(LOG_TAIL_BYTES.saturating_sub(n));
            redact_tail(&format!("{fake} {tail}")).contains('Q')
        });
        if cut || redact_tail(fake).contains('Q') {
            leaks.push(format!("failure log: {fake}"));
        }
    }
    assert!(
        leaks.is_empty(),
        "{} leaks\n{}",
        leaks.len(),
        leaks.join("\n")
    );
}

// A quote, a label or a sign inside a quoted value must not end the masking early.
#[test]
fn redact_masks_a_quoted_value_with_any_quote_inside() {
    let opens = ["password: \"", "{\"token\":\"", "--user \"", "Bearer \""];
    let starts = ["", "a", "a b", "Q", "token"];
    let quotes = ["", "\\\"", "'", "`", "\\\\", "\\\"a\\\""];
    let signs = ["", "=", ":", " = ", "=="];
    let ends = [" Q", "Q Q", "a Q", "'a' Q", "\\\"a\\\" Q"];
    for open in opens {
        for start in starts {
            for quote in quotes {
                for sign in signs {
                    for end in ends {
                        let text = format!("{open}{start}{quote}{sign}{end}\" end");
                        let clean = redact(&text);
                        assert!(!clean.contains('Q'), "{text} -> {clean}");
                        assert!(clean.ends_with(" end"), "{text} -> {clean}");
                    }
                }
            }
        }
    }
}

// The masking of the installed failure log, rule after rule. What it hides must stay hidden.
#[test]
fn redact_hides_all_that_the_installed_log_hides() {
    let label = "${1}[REDACTED]";
    let marks = [
        "[REDACTED]",
        "[REDACTED]",
        "[REDACTED]",
        "Bearer [REDACTED]",
        "[REDACTED]",
        "${1}[REDACTED]$2",
        label,
        label,
    ];
    let installed = |text: &str| {
        let rules = INSTALLED.iter().zip(marks);
        rules.fold(text.to_owned(), |text, (rule, mark)| {
            rule.replace_all(&text, mark).into_owned()
        })
    };
    assert_eq!(redact("password: ***"), "password: [REDACTED]");
    // The accepted exception, a private code in the path of a link. The old review output hid every link.
    let link = "https://example.invalid/reset/QQ";
    assert_eq!(redact(link), link);
    // Here one hit of an old rule changes what the next old rule sees.
    let key = "-----BEGIN PRIVATE KEY-----\nab\n-----END PRIVATE KEY-----";
    let mut texts = vec![
        "AKIA0123456789ABCDEFbearer QQ".to_owned(),
        format!("password=\"{key} QQ\""),
        format!("{{\"authorization\": \"{key} QQ\"}}"),
        format!("--user \"{key} QQ\""),
        "\"authorization\": \"\"password\": QQ".to_owned(),
        "password: \n--user\n''QQ".to_owned(),
        "Cookie: \"authorization\":\n\"\"authorization\":\nQQ".to_owned(),
    ];
    for (n, first) in FAKE.iter().enumerate() {
        texts.push(first.to_string());
        texts.push(format!("The build failed: {first}"));
        texts.push(format!("{first} was in the log, see line 3."));
        texts.push(format!("Found `{first}` in the file."));
        texts.push(format!("run ok\n{first}\nexit 1"));
        for (m, second) in FAKE.iter().enumerate().skip(n % 2).step_by(2) {
            let between = ["", " ", "\n", ", ", ": "][(n + m) % 5];
            texts.push(format!("{first}{between}{second}"));
        }
    }
    let hidden = texts.iter().filter(|text| !installed(text).contains('Q'));
    let mut compared = 0;
    for text in hidden {
        compared += 1;
        assert!(!redact(text).contains('Q'), "{text} -> {}", redact(text));
    }
    assert!(compared > 500, "{compared}");
}
