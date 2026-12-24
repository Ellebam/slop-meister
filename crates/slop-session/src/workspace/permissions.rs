use super::payload::Files;
use serde_json::{Value, json};
use slop_core::api::names;
use slop_policy::api::{Client, render};
use std::path::Path;

fn list<'a>(perms: &'a mut Value, key: &str) -> Result<&'a mut Vec<Value>, String> {
    perms
        .as_object_mut()
        .ok_or("invalid permissions")?
        .entry(key)
        .or_insert(json!([]))
        .as_array_mut()
        .ok_or_else(|| "invalid permission list".into())
}

pub(super) fn apply(
    files: &mut Files,
    perms: &mut Value,
    ws: &Path,
    binary: &Path,
    home: &Path,
    s: &Value,
    source: &str,
) -> Result<(), String> {
    let proof = s["proof_owner"].is_object();
    let dispatcher = s["run"] == "dispatcher";
    let full = s["unattended"] == true;
    let mut contract: toml::Table = source.parse().map_err(|_| "invalid session policy")?;
    let policy = slop_policy::rules::parse(source).map_err(|_| "invalid permission contract")?;
    let commands = contract
        .get_mut("command")
        .and_then(toml::Value::as_array_mut)
        .ok_or("missing commands")?;
    for (entry, rule) in commands.iter_mut().zip(&policy.command) {
        let action = if proof && (rule.remote_write || rule.terminal_input) {
            "deny"
        } else if dispatcher && rule.terminal_input {
            "allow"
        } else {
            continue;
        };
        let row = entry.as_table_mut().ok_or("invalid permission entry")?;
        row.insert("decision".into(), action.into());
        for key in [
            "allow_unless",
            "ask_when",
            "refuse_without_review",
            "deny_tokens",
        ] {
            row.remove(key);
        }
        for prefix in rule.prefixes() {
            for form in [format!("Bash({prefix})"), format!("Bash({prefix} *)")] {
                for key in ["allow", "ask", "deny"] {
                    list(perms, key)?.retain(|v| *v != form);
                }
                list(perms, action)?.push(form.into());
            }
        }
    }
    let source = toml::to_string(&contract).map_err(|_| "invalid role permissions")?;
    let rendered = render(Client::Codex, &source).map_err(|_| "invalid Codex role policy")?;
    let mut rules = String::from_utf8(rendered).map_err(|_| "invalid Codex rules")?;
    if full {
        perms
            .as_object_mut()
            .ok_or("invalid permissions")?
            .remove("ask");
        rules = rules
            .split_inclusive('\n')
            .filter(|r| !r.contains(", decision=\"prompt\","))
            .collect();
    }
    files.insert(
        ".codex/rules/permissions.rules".into(),
        (rules.into_bytes(), 0o644),
    );
    if s["directory"] == true {
        return Ok(());
    }
    let mut git = String::new();
    let mut add = |words: Vec<&str>, allow: bool, deny: bool| -> Result<(), String> {
        if full && !allow && !deny {
            return Ok(());
        }
        let (decision, category) = if deny {
            ("forbidden", "deny")
        } else if allow {
            ("allow", "allow")
        } else {
            ("prompt", "ask")
        };
        let why = if allow {
            "Use the saved delivery target"
        } else if deny {
            "Proof sessions cannot publish changes"
        } else {
            &policy.order
        };
        git.push_str(&format!(
            "prefix_rule(pattern={}, decision=\"{decision}\", justification={})\n",
            json!(words),
            json!(why)
        ));
        list(perms, category)?.push(json!(format!("Bash({} *)", words.join(" "))));
        Ok(())
    };
    let ship = s["commit"] == "allow" && s["shipping"] == "allow" && !proof;
    for command in [
        "push",
        "commit",
        "merge",
        "rebase",
        "cherry-pick",
        "revert",
        "am",
        "pull",
    ] {
        if (command == "push" && !ship) || s["commit"] == "deny" {
            let deny = proof && command == "push";
            add(vec!["git", command], false, deny)?;
            add(
                vec![
                    "git",
                    "-C",
                    ws.to_str().ok_or("invalid workspace path")?,
                    command,
                ],
                false,
                deny,
            )?;
        }
    }
    let installed = home.join(".local/bin/slop");
    for executable in [
        "slop",
        binary.to_str().ok_or("invalid release path")?,
        installed.to_str().ok_or("invalid install path")?,
        "~/.local/bin/slop",
    ]
    .into_iter()
    .flat_map(names::both)
    {
        add(vec![&executable, "deliver"], ship, proof)?;
        add(vec![&executable, "--json", "deliver"], ship, proof)?;
    }
    for tree in [".agents", ".claude"] {
        let entry = ws.join(tree).join("skills/deliver/scripts/deliver.py");
        add(
            vec!["python3", entry.to_str().ok_or("invalid delivery path")?],
            false,
            true,
        )?;
    }
    if !git.is_empty() {
        files.insert(
            ".codex/rules/git-permission.rules".into(),
            (git.into_bytes(), 0o644),
        );
    }
    Ok(())
}

#[test]
fn delivery_follows_the_worker_role_for_both_clients() {
    for (proof, commit, shipping, category, decision) in [
        (true, "allow", "allow", "deny", "forbidden"),
        (false, "allow", "deny", "ask", "prompt"),
        (false, "deny", "allow", "ask", "prompt"),
        (false, "allow", "allow", "allow", "allow"),
    ] {
        let mut state = json!({"commit":commit, "shipping":shipping});
        if proof {
            state["proof_owner"] = json!({"name":"owner"});
        }
        let mut files = Files::new();
        let mut permissions = json!({});
        apply(
            &mut files,
            &mut permissions,
            Path::new("/work"),
            Path::new("/release/slop"),
            Path::new("/home/test"),
            &state,
            slop_policy::rules::SOURCE,
        )
        .unwrap();
        let rules = std::str::from_utf8(&files[".codex/rules/git-permission.rules"].0).unwrap();
        assert!(rules.contains(r#"pattern=["python3","/work/.agents/skills/deliver/scripts/deliver.py"], decision="forbidden""#));
        for words in [
            vec!["slop", "deliver"],
            vec!["/release/slop", "deliver"],
            vec!["/home/test/.local/bin/slop", "deliver"],
            vec!["~/.local/bin/slop", "deliver"],
            vec!["slop", "--json", "deliver"],
            vec!["/release/slop", "--json", "deliver"],
            vec!["/home/test/.local/bin/slop", "--json", "deliver"],
            vec!["~/.local/bin/slop", "--json", "deliver"],
            vec!["ikarus", "deliver"],
            vec!["/release/ikarus", "deliver"],
            vec!["/home/test/.local/bin/ikarus", "deliver"],
            vec!["~/.local/bin/ikarus", "deliver"],
            vec!["ikarus", "--json", "deliver"],
            vec!["/home/test/.local/bin/ikarus", "--json", "deliver"],
            vec!["~/.local/bin/ikarus", "--json", "deliver"],
        ] {
            assert!(
                rules.contains(&format!(
                    "pattern={}, decision=\"{decision}\"",
                    json!(words)
                )),
                "{words:?}"
            );
            assert!(
                permissions[category]
                    .as_array()
                    .unwrap()
                    .contains(&json!(format!("Bash({} *)", words.join(" "))))
            );
        }
    }
}
