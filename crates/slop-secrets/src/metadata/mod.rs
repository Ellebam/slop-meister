use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["op", "metadata"],
    flags: &[],
}];
use crate::{
    approval::Request,
    op,
    tier::{self, Result},
};
use serde_json::{Value, json};
use std::time::Duration;
const INVALID: &str = "invalid metadata request";
const FAILED: &str = "1Password metadata listing failed or exceeded its response limit";
const SCOPE: &str = "1Password returned metadata outside the requested vault";
const LIMIT: usize = 8 * 1024 * 1024;

fn project(data: &[u8], vault: &str, search: &str) -> Result<Vec<Value>> {
    let rows: Vec<Value> = serde_json::from_slice(data).map_err(|_| FAILED)?;
    let mut result = vec![];
    let mut skipped = 0;
    for row in rows {
        let fields = [
            &row["id"],
            &row["title"],
            &row["category"],
            &row["vault"]["id"],
            &row["vault"]["name"],
        ];
        let names = fields[3..]
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        if !names.is_empty()
            && !names
                .iter()
                .any(|s| s.to_lowercase() == vault.to_lowercase())
        {
            return Err(SCOPE);
        }
        if fields.iter().any(|v| v.as_str().is_none_or(str::is_empty)) {
            skipped += 1;
            continue;
        }
        if fields[1]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains(&search.to_lowercase())
        {
            result.push(json!({"id":fields[0],"title":fields[1],"category":fields[2],"vault":{"id":fields[3],"name":fields[4]}}));
        }
    }
    if skipped > 0 {
        eprintln!("op metadata: skipped {skipped} item(s) with missing fields")
    }
    Ok(result)
}
pub(crate) fn run(args: &[String]) -> Result<u8> {
    let (vault, search) = match args {
        [a, b] if a == "--vault" => (b, ""),
        [a, b, c, d] if a == "--vault" && c == "--search" => (b, d.as_str()),
        _ => return Err(INVALID),
    };
    if vault.is_empty()
        || vault.trim() != vault
        || vault.starts_with('-')
        || vault.contains(['/', '?', '#'])
        || [vault.as_str(), search]
            .iter()
            .any(|s| s.contains(char::is_control) || s.chars().count() > 256)
    {
        return Err(INVALID);
    }
    let mut cmd = op::metadata_provider()?;
    let tier = tier::select(std::iter::once(vault.as_str()))?;
    let mut command = vec!["op".into(), "metadata".into()];
    command.extend_from_slice(args);
    op::approval_for(Request {
        reason: &std::env::var("SECRET_ASK_REASON").unwrap_or_default(),
        args: &command,
        references: &[("VAULT_METADATA".into(), format!("op://{vault}"))],
        files: &[],
        literals: &[],
    })?;
    let token = tier::token(tier)?;
    cmd.env("OP_SERVICE_ACCOUNT_TOKEN", &token)
        .env("OP_BIOMETRIC_UNLOCK_ENABLED", "false")
        .args(["item", "list", &format!("--vault={vault}"), "--format=json"]);
    let output = slop_core::api::process::run(&mut cmd, Duration::from_secs(60), LIMIT)
        .map_err(|_| FAILED)?;
    if output.code != 0 {
        return Err(FAILED);
    }
    let rows = project(&output.stdout, vault, search)?;
    if rows
        .iter()
        .any(|row| crate::action::transport::contains(row, &token))
    {
        return Err(FAILED);
    }
    println!("{}", json!(rows));
    Ok(0)
}

#[test]
fn scope_is_checked_before_search_and_projection() {
    let rows=br#"[{"vault":{"id":"a","name":"Demo","extra":"hidden"},"id":"1","title":"Result","category":"Login","notes":"hidden"}]"#;
    assert_eq!(project(rows, "other", "no match"), Err(SCOPE));
    let out = project(rows, "demo", "RES").unwrap();
    assert_eq!(out.len(), 1);
    assert!(!json!(out).to_string().contains("hidden"));
}
