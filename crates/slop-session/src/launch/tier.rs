use super::Options;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slop_core::api::state;
use slop_spine::profile::Choice;
use std::{collections::BTreeSet, io::Write, path::Path};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    tier: String,
    kind: String,
    reason: String,
    model: String,
    branches: BTreeSet<String>,
}

fn redact(text: &str) -> String {
    use regex::Regex;
    use std::sync::LazyLock;
    const VALUE: &str = r#"(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|[^\s]+)"#;
    static CLOUD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r#"(?i)\b(?:AWS|CLOUDSDK|GCLOUD|GCP|GOOGLE)_\w+["']?\s*[:=]\s*{VALUE}"#,
        ))
        .unwrap()
    });
    static CREDENTIALS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)\b(?:gh[pousr]_[a-z0-9]{36,}|github_pat_\w{22,}|sk-[\w-]{16,}|",
            r"(?:secret|notion)_[\w-]{12,}|AKIA[A-Z0-9]{16}|xox[abprs]-[\w-]{10,}|",
            r"AIza[\w-]{35}|glpat-[\w-]{20,}|op://\S+|Bearer\s+[\w.-]{16,}|eyJ[\w-]+\.[\w-]+\.[\w-]+)",
        ))
        .unwrap()
    });
    static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            concat!(
                r#"(?i)((?:token|secret|password|passwd|passphrase|api[_-]?key|credentials?|auth|--user|"#,
                r#"(?:openai|anthropic)_base_url|claude_code_use_(?:bedrock|vertex)|(?:all|https?|no)_proxy)["']?\s*[:=]\s*|"#,
                r"--[\w-]*(?:token|secret|password|auth|user|key)\s+){}"
            ),
            VALUE
        ))
        .unwrap()
    });
    static USERINFO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"://[^\s/@]+@").unwrap());
    let text = CLOUD.replace_all(text, "[REDACTED_ENV]=[REDACTED]");
    let text = USERINFO.replace_all(&text, "://[REDACTED]@");
    ASSIGNMENT
        .replace_all(
            &CREDENTIALS.replace_all(&text, "[REDACTED]"),
            "${1}[REDACTED]",
        )
        .into_owned()
}

pub(crate) fn exists(home: &Path, name: &str) -> bool {
    let dir = std::env::var_os("PLOT_SESSION_STATE_DIR")
        .filter(|dir| !dir.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| home.join(".slopmeister/checkout/tmp/plot-session"));
    dir.join(format!("{name}.tier")).is_file()
}

pub(crate) fn entry(
    o: &Options,
    worker: &Choice,
    branches: BTreeSet<String>,
    path: &Path,
) -> Value {
    let earlier = if o.has("redispatch") && !o.has("repin") {
        state::load::<Record>(path).ok()
    } else {
        None
    };
    let mut record = earlier.unwrap_or_else(|| Record {
        tier: String::new(),
        kind: o.get("kind").unwrap_or_default().into(),
        reason: String::new(),
        model: String::new(),
        branches,
    });
    record.tier.clone_from(&worker.tier);
    record.model.clone_from(&worker.model);
    if let [_, reason] = o.all("tier") {
        record.reason = redact(reason.trim());
    }
    json!(record)
}

pub(crate) fn save(path: &Path, entry: &Value, worker: &Choice) -> Result<(), String> {
    let record: Record =
        serde_json::from_value(entry.clone()).map_err(|_| "invalid pending tier")?;
    if record.model != worker.model || record.tier != worker.tier {
        return Err("pending tier disagrees with worker".into());
    }
    // Replace even a planted link without ever opening the old path for writing.
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
    writeln!(
        file,
        "{}",
        serde_json::to_string(&record).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn credential_in_override_reason_is_not_persisted() {
    assert_eq!(
        redact("retry AWS_SECRET_ACCESS_KEY=fixture now"),
        "retry [REDACTED_ENV]=[REDACTED] now"
    );
    let token = format!("ghp_{}", "a1B2".repeat(9));
    assert_eq!(
        redact(&format!("token {token} failed")),
        "token [REDACTED] failed"
    );
    assert_eq!(redact("password='two words'"), "password=[REDACTED]");
}
