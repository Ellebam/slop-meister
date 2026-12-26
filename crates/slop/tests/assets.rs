use std::{collections::HashMap, fs, path::Path, process::Command};

// Ask the parser for help only. Never run examples supplied by a document.
fn check(example: &str, cache: &mut HashMap<String, String>) -> Result<(), String> {
    if let Some((first, next)) = example.split_once("&&") {
        check(first, cache)?;
        return check(next, cache);
    }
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
        if matches!(word, "--" | "|" | ">") {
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
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut todo: Vec<_> = [
        "assets/skills",
        "assets/home",
        "assets/plots",
        "README.md",
        "CONTRIBUTING.md",
    ]
    .map(|name| root.join(name))
    .into();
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
    assert!(check("ikarus render && ikarus missing", &mut cache).is_err());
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
    // Guides.
    ("docs/testing-rust.md", "/release/slop --version", PATH),
    ("docs/testing-rust.md", "Run `slop --version` there", PATH),
    ("docs/testing-rust.md", "/current/slop\" --version", PATH),
    ("docs/home-install.md", "~/.local/bin/slop --version", PATH),
    ("docs/testing-sessions.md", "~/.local/bin/slop worker", PATH),
    (
        "docs/vault-history-scheduled.md",
        "`slop cellar sweep",
        PATH,
    ),
    ("docs/agy.md", "`slop hook ", HOOK),
    ("docs/launcher-recovery.md", "slop hook", HOOK),
    ("docs/board-actions.md", "`slop deliver --push-only", BOARD),
    ("docs/board-actions.md", "`slop review run --mode", BOARD),
    ("docs/board-data.md", "slop deliver --push-only", BOARD),
    ("docs/permissions.md", "`slop deliver`", RULE),
    ("docs/home-install.md", "`slop install`", FIRST),
    (
        "docs/home-install.md",
        "`slop install .local/bin/ikarus`",
        FIRST,
    ),
    (
        "docs/home-install.md",
        "`slop install --rollback .local/bin/ikarus`",
        FIRST,
    ),
    ("docs/home-install.md", "`slop doctor`", FIRST),
];
const HOOK: &str = "installed hook command, compared or hashed as it is";
const PATH: &str = "a path to the installed file, which keeps its name";
const RUNNING: &str = "sent to a running bot or worker";
const BOARD: &str = "stored with a board question, compared at pickup and run by a running worker";
const RULE: &str = "a rule for the old word, which still works";
const FIRST: &str = "the second name can be missing there or lead to another program";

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
        .chain(["cellar".to_owned()])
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
    let mut todo: Vec<_> = ["assets", "docs", "host", "README.md", "CONTRIBUTING.md"]
        .map(|name| root.join(name))
        .into();
    for part in fs::read_dir(root.join("crates")).unwrap() {
        todo.push(part.unwrap().path().join("src"));
    }
    let (mut used, mut errors) = (vec![false; KEEP.len()], Vec::new());
    while let Some(path) = todo.pop() {
        if path.is_dir() {
            if !path.ends_with("node_modules") {
                todo.extend(fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
            }
            continue;
        }
        // Tests hold old commands as input, and the notes of a release name the command of their time.
        if path.ends_with("tests.rs")
            || path.to_str().unwrap().ends_with(".test.mjs")
            || path.ends_with("docs/releases.md")
        {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let name = path.strip_prefix(&root).unwrap().to_str().unwrap();
        for (i, line) in text.lines().enumerate() {
            for found in old.find_iter(line) {
                // `cargo test -p slop` names the crate.
                if line[..found.start()].ends_with("-p ") {
                    continue;
                }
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

struct Kept {
    files: Option<regex::Regex>,
    part: Option<(String, String)>,
    texts: Vec<(regex::Regex, std::cell::Cell<bool>)>,
}

fn keep_list(source: &str) -> Vec<Kept> {
    let list: toml::Table = toml::from_str(source).unwrap();
    let entries = list["keep"].as_array().unwrap();
    assert!(list.len() == 1 && !entries.is_empty());
    entries
        .iter()
        .map(|entry| {
            let entry = entry.as_table().unwrap();
            let known = ["name", "reason", "texts", "files", "from", "to"];
            assert!(entry.keys().all(|k| known.contains(&k.as_str())), "{entry}");
            let get = |key: &str| entry.get(key).map(|v| v.as_str().unwrap().to_owned());
            for key in ["name", "reason"] {
                assert!(get(key).is_some_and(|s| !s.trim().is_empty()), "{entry}");
            }
            assert_eq!(get("from").is_some(), get("to").is_some(), "{entry}");
            let texts = entry["texts"].as_array().unwrap();
            assert!(!texts.is_empty(), "{entry}");
            Kept {
                files: get("files").map(|s| regex::Regex::new(&s).unwrap()),
                part: get("from").zip(get("to")),
                texts: texts
                    .iter()
                    .map(|s| {
                        (
                            regex::Regex::new(s.as_str().unwrap()).unwrap(),
                            false.into(),
                        )
                    })
                    .collect(),
            }
        })
        .collect()
}

/// Every place of the old name in one file, its path included, that no entry of the list covers.
fn old_names(word: &str, path: &str, text: &str, list: &[Kept]) -> Vec<String> {
    let old = regex::Regex::new(word).unwrap();
    let mut inside = vec![false; list.len()];
    let mut found = vec![];
    for (number, line) in std::iter::once(path).chain(text.lines()).enumerate() {
        for (inside, entry) in inside.iter_mut().zip(list) {
            if let Some((from, to)) = &entry.part {
                *inside = number > 0 && line != to && (*inside || line == from);
            }
        }
        for hit in old.find_iter(line) {
            let mut kept = false;
            for (inside, entry) in inside.iter().zip(list) {
                if entry.files.as_ref().is_some_and(|f| !f.is_match(path))
                    || entry.part.is_some() && !inside
                {
                    continue;
                }
                for (text, used) in &entry.texts {
                    if text
                        .find_iter(line)
                        .any(|m| m.start() <= hit.start() && hit.end() <= m.end())
                    {
                        used.set(true);
                        kept = true;
                    }
                }
            }
            if !kept {
                found.push(format!("{path}:{number}: {}", line.trim()));
            }
        }
    }
    // Without its last line a part would reach to the end of the file and allow too much.
    for (inside, entry) in inside.iter().zip(list) {
        if let Some((from, to)) = &entry.part
            && *inside
            && entry.files.as_ref().is_none_or(|f| f.is_match(path))
        {
            found.push(format!("{path}: \"{to}\" does not stand after \"{from}\""));
        }
    }
    found
}

const PROJECT: &str = "(?i)slop[-_ ]?meister";
const PAGE_SERVER: &str = "(?i)grove";

/// Reads every file of the repository. `names` is the list of the places that may keep the old name.
fn stands_only_in(names: &str, old: &str, new: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // The build copy of cargo-mutants has no repository, so Git names no file there.
    if !root.join(".git").exists() {
        eprintln!("not checked: this copy has no Git repository");
        return;
    }
    let source = fs::read_to_string(root.join(names)).unwrap();
    let list = keep_list(&source);
    let out = Command::new("git")
        .args(["ls-files", "-z", "-t", "-co", "--exclude-standard"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(out.status.success());
    let files = String::from_utf8(out.stdout).unwrap();
    let mut found = vec![];
    for file in files.split_terminator('\0') {
        let (tag, path) = file.split_once(' ').unwrap();
        // S marks a file that the launcher covers with its delivered copy. The list itself has to name the old name.
        if tag == "S" || path == names {
            continue;
        }
        let Ok(meta) = root.join(path).symlink_metadata() else {
            continue; // deleted, but not yet committed
        };
        // A picture has no text to read, but its file name counts.
        let bytes = if meta.is_file() {
            fs::read(root.join(path)).unwrap()
        } else {
            vec![]
        };
        found.extend(old_names(
            old,
            path,
            std::str::from_utf8(&bytes).unwrap_or(""),
            &list,
        ));
    }
    assert!(
        found.is_empty(),
        "{} places show the old name. Write {new}, or add an entry with a reason to {names}:\n{}",
        found.len(),
        found.join("\n")
    );
    let unused: Vec<_> = list
        .iter()
        .flat_map(|entry| &entry.texts)
        .filter(|(_, used)| !used.get())
        .map(|(text, _)| text.as_str())
        .collect();
    assert!(unused.is_empty(), "no longer needed: {unused:?}");
}

#[test]
fn old_name_stands_only_in_the_keep_list() {
    stands_only_in("fixtures/old-name.toml", PROJECT, "Ikarus");
}

#[test]
fn old_name_of_the_page_server_stands_only_in_the_keep_list() {
    stands_only_in("fixtures/holodeck-name.toml", PAGE_SERVER, "Holodeck");
}

#[test]
fn a_new_text_with_the_old_name_of_the_page_server_is_found() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let list = keep_list(&fs::read_to_string(root.join("fixtures/holodeck-name.toml")).unwrap());
    for (path, text, count) in [
        ("docs/orca.md", "Publish the page to Grove.", 1),
        (
            "assets/skills/hologram/SKILL.md",
            "Open Grove, then look.",
            1,
        ),
        (
            "crates/slop-tools/src/api.rs",
            "eprintln!(\"Grove, refused.\");",
            1,
        ),
        ("crates/slop-tools/src/api.rs", "\"grove: optional\"", 1),
        ("docs/releases.md", "- Grove has a new door.", 1),
        (
            "docs/releases.md",
            "- Large Grove pages now open on tablets.",
            1,
        ),
        ("docs/orca.md", "Call [\"serve\", \"grove\"].", 1),
        ("docs/orca.md", "Restart slop-serve-grove.", 1),
        (
            "docs/orca.md",
            "Settings are in `/etc/slopmeister/grove.json`.",
            0,
        ),
        (
            "docs/orca.md",
            "Grove reads `/etc/slopmeister/grove.json`.",
            1,
        ),
    ] {
        let found = old_names(PAGE_SERVER, path, text, &list);
        assert_eq!(found.len(), count, "{path}: {text}");
    }
}

#[test]
fn old_name_is_found_in_every_spelling_and_place() {
    let list = keep_list(
        "[[keep]]\nname = 'a'\nreason = 'b'\ntexts = ['old/slopmeister\\b']\n\
         [[keep]]\nname = 'c'\nreason = 'd'\nfiles = '^notes$'\nfrom = '## Old'\nto = '## New'\ntexts = ['Slopmeister']\n",
    );
    for (path, text, count) in [
        ("a", "Slopmeister refuses this", 1),
        ("a", "slop-meister, SLOP_MEISTER and Slop Meister", 3),
        ("a", "old/slopmeister", 0),
        ("a", "old/slopmeister by Slopmeister", 1),
        ("assets/slopmeister-hero.webp", "", 1),
        (
            "notes",
            "Slopmeister\n## Old\nSlopmeister\n## New\nSlopmeister",
            2,
        ),
        ("notes", "## Old\nSlopmeister\n## Later\nSlopmeister", 1),
        ("other", "## Old\nSlopmeister", 1),
    ] {
        let found = old_names(PROJECT, path, text, &list);
        assert_eq!(found.len(), count, "{path}: {text}");
    }
}
