use super::{location, payload, reload, verify};
use crate::{clients::policy, launch::timestamp_utc, repository};
use serde_json::{Value, json};
use slop_core::api::state;
use std::path::{Path, PathBuf};

/// The files that name the shipping permission.
pub(super) const KEYS: [&str; 6] = ["AGENTS.md", "CLAUDE.md", CONTINUED, ACCESS, RULES, AGY];
const RULES: &str = ".codex/rules/git-permission.rules";
const ACCESS: &str = ".claude/access-settings.json";
const AGY: &str = ".agents/agy-settings.json";
pub(super) const CONTINUED: &str = ".agents/AGENTS.md";

/// What the plot said when the session started. An order for one session leaves it as it is.
pub(crate) fn plot_shipping(s: &Value) -> &Value {
    match &s["shipping_order"] {
        Value::Null => &s["shipping"],
        order => &order["old"],
    }
}

/// The state as the ordered session sees it.
pub(crate) fn allowed(s: &Value) -> Value {
    let mut next = s.clone();
    if next["shipping"] != "allow" {
        next["shipping_order"] =
            json!({"at": timestamp_utc(), "old": next["shipping"], "new": "allow"});
        next["shipping"] = json!("allow");
    }
    let rows = next.get_mut("repositories").and_then(Value::as_array_mut);
    for row in rows.into_iter().flatten() {
        row["shipping"] = json!("allow");
    }
    next
}

/// Carry the difference between two fresh lists over to the frozen one.
fn carry(frozen: &mut Value, old: &Value, new: &Value) -> Result<(), String> {
    for key in ["allow", "ask", "deny"] {
        let rows = |v: &Value| v[key].as_array().cloned().unwrap_or_default();
        let (old, new) = (rows(old), rows(new));
        if old == new {
            continue;
        }
        let lists = frozen.as_object_mut().ok_or("invalid permissions")?;
        let list = lists
            .entry(key)
            .or_insert(json!([]))
            .as_array_mut()
            .ok_or("invalid permission list")?;
        list.retain(|v| new.contains(v) || !old.contains(v));
        for row in new {
            if !old.contains(&row) && !list.contains(&row) {
                list.push(row);
            }
        }
    }
    Ok(())
}

/// The frozen files of one member, with only their shipping entries changed.
fn files(
    ws: &Path,
    before: &Value,
    delivery: &repository::Delivery<'_>,
) -> Result<payload::Files, String> {
    let mut closed = before.clone();
    closed["shipping"] = json!("deny");
    let open = allowed(before);
    // An upgrade follows and moves the paths of the older program.
    let release =
        serde_json::from_value(before["release"].clone()).map_err(|_| "missing release")?;
    let binary = super::home()?.release(&release);
    let build =
        |s: &Value| payload::build(delivery.dist, &binary, ws, s, delivery.plot, delivery.home);
    let (old, mut new) = (build(&closed)?, build(&open)?);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).map_err(|_| "invalid configuration");
    let frozen = |key: &str| text(super::read(&ws.join(key))?).map_err(String::from);
    let parse = |text: &str| -> Result<Value, String> {
        serde_json::from_str(text).map_err(|_| "invalid permissions".into())
    };
    let mut result = payload::Files::new();
    for key in ["AGENTS.md", "CLAUDE.md"] {
        let body = payload::replace_shipping(&frozen(key)?, &open)?;
        if key == "AGENTS.md"
            && let Some(rest) = payload::continuation(&body)
        {
            result.insert(CONTINUED.into(), (rest.into_bytes(), 0o644));
        }
        result.insert(key.into(), (body.into_bytes(), 0o644));
    }
    let mut access = parse(&frozen(ACCESS)?)?;
    let fresh = |files: &payload::Files| parse(&text(files[ACCESS].0.clone())?);
    carry(
        &mut access["permissions"],
        &fresh(&old)?["permissions"],
        &fresh(&new)?["permissions"],
    )?;
    result.insert(ACCESS.into(), (format!("{access}\n").into_bytes(), 0o644));
    if let Some(rules) = new.remove(RULES) {
        result.insert(RULES.into(), rules);
    }
    if before["files"].get(AGY).is_some() {
        let source = payload::rules(delivery.dist)?;
        let fresh = |s: &Value| parse(&policy::agy(&source, delivery.home, ws, s)?.0);
        let mut agy = parse(&frozen(AGY)?)?;
        carry(
            &mut agy["permissions"],
            &fresh(&closed)?["permissions"],
            &fresh(&open)?["permissions"],
        )?;
        result.insert(AGY.into(), (format!("{agy}\n").into_bytes(), 0o400));
    }
    Ok(result)
}

/// Allow shipping in this session and its companions. Every state changes before the first file,
/// so no rule opens under a state that denies, and a repeat finishes what a stop left.
pub(crate) fn allow_shipping(
    ws: &Path,
    s: &mut Value,
    delivery: &repository::Delivery<'_>,
) -> Result<(), String> {
    let next = allowed(s);
    let mut paths = vec![ws.to_path_buf()];
    for row in next["repositories"]
        .as_array()
        .into_iter()
        .flatten()
        .skip(1)
    {
        paths.push(PathBuf::from(
            row["worktree"].as_str().ok_or("missing member")?,
        ));
    }
    let mut members = Vec::new();
    for path in paths {
        let before = verify(&path)?;
        let files = files(&path, &before, delivery)?;
        members.push((path, before, files));
    }
    for (path, before, _) in &mut members {
        for key in ["shipping", "shipping_order"] {
            before[key] = next[key].clone();
        }
        if path == ws && next["repositories"].is_array() {
            before["repositories"] = next["repositories"].clone();
        }
        state::save(&location(path)?.join("state.json"), before)
            .map_err(|_| "cannot save the shipping order, repeat the command")?;
    }
    reload::swap(members, &json!(s["release"]))?;
    *s = next;
    s["files"] = verify(ws)?["files"].take();
    Ok(())
}

#[test]
fn an_order_changes_only_the_shipping_entries() {
    let old = json!({"allow":["base"],"ask":["push","shared"],"deny":["deliver","shared"]});
    let new = json!({"allow":["base","deliver"],"ask":["shared"],"deny":["shared"]});
    // The frozen lists hold an entry of an older release and miss a newer one.
    let mut frozen =
        json!({"allow":["older"],"ask":["push","shared"],"deny":["deliver","older","shared"]});
    let want = json!({"allow":["older","deliver"],"ask":["shared"],"deny":["older","shared"]});
    for _ in 0..2 {
        carry(&mut frozen, &old, &new).unwrap();
        assert_eq!(frozen, want);
    }
}

#[test]
fn a_repeated_order_keeps_the_first_record() {
    let saved = json!({"shipping":"deny","repositories":[{"shipping":"deny"}]});
    let first = allowed(&saved);
    assert_eq!(first["shipping"], "allow");
    assert_eq!(first["repositories"][0]["shipping"], "allow");
    assert_eq!(plot_shipping(&first), "deny");
    assert_eq!(allowed(&first), first);
    let open = json!({"shipping":"allow"});
    assert_eq!(allowed(&open), open);
}
