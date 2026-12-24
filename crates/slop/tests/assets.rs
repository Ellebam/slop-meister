use std::{collections::HashMap, fs, path::Path, process::Command};

// Ask the parser for help only. Never run examples supplied by a document.
fn check(example: &str, cache: &mut HashMap<String, String>) -> Result<(), String> {
    let Some((_, tail)) = ["ikarus ", "slop "]
        .iter()
        .find_map(|name| example.split_once(name))
    else {
        return Ok(());
    };
    if matches!(tail, "--version" | "--help") {
        return Ok(());
    }
    let mut name = String::new();
    let mut group = true;
    for word in tail.split_whitespace() {
        let word = word.trim_matches(['[', ']', '.', ',', '(', ')']);
        if matches!(word, "--" | "|" | ">" | "&&") {
            break;
        }
        if group {
            name = format!("{name} {word}").trim().to_owned();
            let help = cache.entry(name.clone()).or_insert_with(|| {
                let out = Command::new(env!("CARGO_BIN_EXE_slop"))
                    .arg("help")
                    .args(name.split_whitespace())
                    .output()
                    .unwrap();
                if out.status.success() {
                    String::from_utf8(out.stdout).unwrap()
                } else {
                    String::new()
                }
            });
            if help.is_empty() {
                return Err(format!("unknown command ikarus {name}"));
            }
            group = help.contains("<COMMAND>");
        } else if word.starts_with("--") {
            let flag = word.split('=').next().unwrap();
            if !cache[&name].split_whitespace().any(|w| w == flag) {
                return Err(format!("unknown option {flag} for ikarus {name}"));
            }
        }
    }
    Ok(())
}

#[test]
fn command_examples_use_registered_paths_and_flags() {
    let mut cache = HashMap::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut todo = vec![root.join("skills"), root.join("home"), root.join("plots")];
    let mut errors = Vec::new();
    while let Some(path) = todo.pop() {
        if path.is_dir() {
            todo.extend(fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
        } else if path.extension().is_some_and(|s| s == "md") {
            let mut fence = false;
            for (i, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
                if line.trim_start().starts_with("```") {
                    fence = !fence;
                    continue;
                }
                for (n, example) in line.split('`').enumerate() {
                    if (fence || n % 2 == 1)
                        && let Err(reason) = check(example, &mut cache)
                    {
                        errors.push(format!("{}:{}: {reason}", path.display(), i + 1));
                    }
                }
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    assert!(cache.contains_key("board pickup"));
    assert!(check("ikarus board missing", &mut cache).is_err());
    assert!(check("ikarus board pickup --missing", &mut cache).is_err());
}

/// Places that keep the old command word: file, part of the line, reason. Everything else shows `ikarus`.
const KEEP: &[(&str, &str, &str)] = &[
    // The installed file keeps its name, and other programs or saved files hold this path.
    (
        "assets/claude/settings.json",
        "~/.local/bin/slop hook ",
        HOOK,
    ),
    (
        "crates/slop-policy/src/hooks/mod.rs",
        "/.local/bin/slop\" hook ",
        HOOK,
    ),
    (
        "crates/slop-session/src/clients/policy.rs",
        "slop hook agy-guard failed",
        HOOK,
    ),
    (
        "crates/slop-session/src/clients/trust.rs",
        "/pinned/slop hook ",
        HOOK,
    ),
    (
        "crates/slop-session/src/workspace/payload.rs",
        "slop hook",
        HOOK,
    ),
    ("crates/slop-setup/src/install/hooks.rs", "slop hook ", HOOK),
    (
        "assets/home/claude/bot-housekeeping-hook.sh",
        "\"$slop\" ",
        PATH,
    ),
    (
        "assets/home/orca/settings.json",
        "/current/slop\\\" dispatch ",
        PATH,
    ),
    (
        "assets/home/systemd/slopmeister-host-meter.service",
        "/current/slop\" meter run",
        PATH,
    ),
    (
        "assets/plots/vault/bin/vault-commit.sh",
        "/current/slop\" cellar sweep",
        PATH,
    ),
    (
        "crates/slop-setup/src/units/inspect.rs",
        "/current/slop\" cellar sweep",
        PATH,
    ),
    (
        "crates/slop-setup/src/units/mod.rs",
        "slop\\\" meter run",
        PATH,
    ),
    (
        "crates/slop-setup/src/update/mod.rs",
        "./slop install -- ",
        PATH,
    ),
    (
        "crates/slop-session/src/launch/live.rs",
        ".local/bin/slop --json worker",
        PATH,
    ),
    (
        "crates/slop-session/src/remote/mod.rs",
        ".local/bin/slop remote-stdio",
        PATH,
    ),
    // A running bot or worker reads these, and its own rules know only the old word.
    (
        "assets/home/claude/bot-housekeeping-hook.sh",
        "run slop redispatch bot",
        RUNNING,
    ),
    ("crates/slop-session/src/meter/mod.rs", "| slop {}", RUNNING),
    (
        "crates/slop-policy/src/hooks/mod.rs",
        "the slop program is missing",
        HOOK,
    ),
    (
        "crates/slop-serve/src/board/actions.rs",
        "slop deliver --push-only",
        BOARD,
    ),
    (
        "crates/slop-serve/src/board/actions.rs",
        "slop review run --mode",
        BOARD,
    ),
    (
        "assets/skills/workstation/SKILL.md",
        "`slop install drift`",
        RUNNING,
    ),
    (
        "crates/slop-setup/src/doctor/host.rs",
        "run slop install",
        "the second name is missing there, so only the first one works",
    ),
    // Both words stay allowed or blocked, and old records hold the old one.
    ("crates/slop-core/src/names.rs", "slop deliver", RULE),
    ("crates/slop-core/src/names.rs", "slop --json deliver", RULE),
    (
        "crates/slop-spine/src/deliver/mod.rs",
        "`slop deliver` alone",
        RULE,
    ),
    ("assets/permissions.toml", "slop action ", RULE),
    ("assets/home/codex/rules/default.rules", "[\"slop\", ", RULE),
    (
        "crates/slop-session/src/clients/policy.rs",
        "slop deliver",
        RULE,
    ),
    (
        "crates/slop-session/src/clients/policy.rs",
        "slop --json deliver",
        RULE,
    ),
    (
        "crates/slop-session/src/workspace/permissions.rs",
        "slop\", \"",
        RULE,
    ),
    ("crates/slop-setup/src/render/bots.rs", "slop {cmd}", RULE),
    (
        "crates/slop-session/src/worker/command.rs",
        "\"slop review run\"",
        "a status value that other programs compare",
    ),
    (
        "crates/slop-transcripts/src/reader/timing/events.rs",
        "(\"slop\", [",
        "reads commands of old sessions",
    ),
    (
        "crates/slop/src/main.rs",
        "(\"slop\", ",
        "the name of the parser root, not a text",
    ),
    (
        "crates/slop-setup/src/update/mod.rs",
        "slop {public}",
        "the signing label",
    ),
];
const HOOK: &str = "installed hook command, compared or hashed as it is";
const PATH: &str = "a path to the installed file, which keeps its name";
const RUNNING: &str = "sent to a running bot or worker";
const BOARD: &str = "stored with a board question, compared at pickup and run by a running worker";
const RULE: &str = "a rule for the old word, which still works";

#[test]
fn texts_show_the_new_command() {
    let help = Command::new(env!("CARGO_BIN_EXE_slop"))
        .arg("--help")
        .output()
        .unwrap();
    let names: Vec<_> = String::from_utf8(help.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("  "))
        .filter(|line| line.starts_with(|c: char| c.is_ascii_lowercase()))
        .map(|line| line.split_whitespace().next().unwrap().to_owned())
        .collect();
    assert!(names.iter().any(|name| name == "launch"), "{names:?}");
    let old = regex::Regex::new(&format!(
        r#"\bslop\b"?(?:\.to_owned\(\)|\.into\(\))?(?:[^A-Za-z0-9/.\n-]{{1,12}}(?:--[a-z]|(?:{}|program)\b)| \{{)"#,
        names.join("|")
    ))
    .unwrap();
    for text in [
        "run slop install",
        "`slop --version`",
        "the slop program is missing",
        "vec![\"slop\".to_owned(), \"launch\"]",
    ] {
        assert!(old.is_match(text), "{text}");
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut todo = vec![root.join("assets")];
    for part in fs::read_dir(root.join("crates")).unwrap() {
        todo.push(part.unwrap().path().join("src"));
    }
    let (mut used, mut errors) = (vec![false; KEEP.len()], Vec::new());
    while let Some(path) = todo.pop() {
        if path.is_dir() {
            todo.extend(fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        // Tests hold old commands as input.
        if path.ends_with("tests.rs") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let name = path.strip_prefix(&root).unwrap().to_str().unwrap();
        for (i, line) in text.lines().enumerate() {
            for found in old.find_iter(line) {
                let kept = KEEP.iter().position(|(file, part, _)| {
                    *file == name
                        && line
                            .match_indices(part)
                            .any(|(at, _)| at < found.end() && found.start() < at + part.len())
                });
                match kept {
                    Some(n) => used[n] = true,
                    None => errors.push(format!("{name}:{}: {}", i + 1, found.as_str())),
                }
            }
        }
    }
    errors.sort();
    for ((file, part, reason), _) in KEEP.iter().zip(used).filter(|(_, used)| !used) {
        errors.push(format!(
            "{file}: {part} is gone, take out its entry ({reason})"
        ));
    }
    assert!(
        errors.is_empty(),
        "write `ikarus` here:\n{}",
        errors.join("\n")
    );
}
