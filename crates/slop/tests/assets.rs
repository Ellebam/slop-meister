use std::{collections::HashMap, fs, path::Path, process::Command};

// Ask the parser for help only. Never run examples supplied by a document.
fn check(example: &str, cache: &mut HashMap<String, String>) -> Result<(), String> {
    let Some((_, tail)) = ["slop ", "ikarus "]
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
                return Err(format!("unknown command slop {name}"));
            }
            group = help.contains("<COMMAND>");
        } else if word.starts_with("--") {
            let flag = word.split('=').next().unwrap();
            if !cache[&name].split_whitespace().any(|w| w == flag) {
                return Err(format!("unknown option {flag} for slop {name}"));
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
    assert!(check("slop board missing", &mut cache).is_err());
    assert!(check("slop board pickup --missing", &mut cache).is_err());
}
