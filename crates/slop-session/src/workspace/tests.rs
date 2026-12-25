use super::payload::*;
use serde_json::{Value, json};
use std::{fs, path::Path};
pub(crate) fn distribution(root: &Path) -> std::path::PathBuf {
    use slop_policy::api::{Client, render};
    let dist = root.join("distribution");
    for tool in ["claude", "codex"] {
        let dir = dist.join(tool);
        fs::create_dir_all(dir.join("skills/sow")).unwrap();
        fs::create_dir_all(dir.join("plots")).unwrap();
        fs::write(
            dir.join("plots/slopmeister.md"),
            format!("Frozen {tool} rules."),
        )
        .unwrap();
        fs::write(
            dir.join("skills/sow/SKILL.md"),
            format!("Frozen {tool} skill."),
        )
        .unwrap();
    }
    fs::create_dir_all(dist.join("codex/skills/plan")).unwrap();
    fs::write(dist.join("codex/skills/plan/SKILL.md"), "Older name.").unwrap();
    fs::write(
        dist.join("manifest.tsv"),
        "alias\tplan\tshared\nskill\tsow\tshared\n",
    )
    .unwrap();
    fs::write(
        dist.join("claude/settings.json"),
        render(Client::Claude, slop_policy::rules::SOURCE).unwrap(),
    )
    .unwrap();
    dist
}
#[test]
fn copies_frozen_plot_and_pins_guard_and_budget() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let ws = home.join("work");
    let dist = distribution(&ws);
    let binary = ws.join("pinned slop");
    let state = json!({"plot":"slopmeister","worktree":ws,"task":"slopmeister-unit","directory":false,"commit":"allow","shipping":"allow","grants":[],"service_actions":[]});
    let plot: toml::Table = include_str!("../../../../assets/plots/slopmeister/plot.toml")
        .parse()
        .unwrap();
    let files = build(&dist, &binary, &ws, &state, &plot, &home).unwrap();
    write(&ws, &files).unwrap();
    let read = |path: &str| fs::read_to_string(ws.join(path)).unwrap();
    let body = read("AGENTS.md");
    assert!(
        body.starts_with(
            fs::read_to_string(dist.join("codex/plots/slopmeister.md"))
                .unwrap()
                .trim_end()
        )
    );
    assert_eq!(
        read(".agents/skills/sow/SKILL.md"),
        fs::read_to_string(dist.join("codex/skills/sow/SKILL.md")).unwrap()
    );
    assert_eq!(read(".agents/skills/plan/SKILL.md"), "Older name.");
    assert!(!ws.join(".claude/skills/plan").exists());
    assert!(read(".codex/hooks.json").contains("pinned slop"));
    let config: toml::Table = read(".codex/config.toml").parse().unwrap();
    let sandbox = &config["sandbox_workspace_write"];
    assert_eq!(
        serde_json::to_value(&sandbox["writable_roots"]).unwrap(),
        json!([
            ws.join(".slopmeister-tmp"),
            home.join(".slop-gate-slopmeister-unit")
        ])
    );
    assert_eq!(
        config["features"]["omit_skill_descriptions"].as_bool(),
        Some(false)
    );
    assert_eq!(sandbox["exclude_slash_tmp"].as_bool(), Some(true));
    assert_eq!(sandbox["exclude_tmpdir_env_var"].as_bool(), Some(true));
    let data: Value = serde_json::from_str(&read(".claude/access-settings.json")).unwrap();
    assert_eq!(
        data["permissions"]["additionalDirectories"],
        json!([ws.join(".slopmeister-tmp")])
    );
    // The session state hook stays first, the turn end check comes beside it.
    let stops = data["hooks"]["Stop"].as_array().unwrap();
    let ends: Vec<_> = stops
        .iter()
        .map(|stop| stop["hooks"][0]["command"].as_str().unwrap())
        .map(|command| command.contains("pinned slop' hook turn-end"))
        .collect();
    assert_eq!(ends, [false, true]);
    assert_eq!(
        data["hooks"]["PermissionRequest"][0]["hooks"][0]["timeout"],
        300
    );
    // A change of the user's own settings reads the project settings again too.
    let reload = &data["hooks"]["ConfigChange"];
    let sources = "user_settings|project_settings|local_settings";
    assert_eq!(reload[0]["matcher"], sources);
    let check = reload[0]["hooks"][0]["command"].as_str().unwrap();
    assert!(
        check.contains("pinned slop' workspace check --verify-only "),
        "{check}"
    );
    assert!(check.ends_with(" || exit 2"), "{check}");
    assert!(write(&ws, &files).is_err());
    let mut role = state;
    role["shipping"] = "deny".into();
    role["commit"] = "deny".into();
    role["proof_owner"] = json!({"name":"owner"});
    let proof = build(&dist, &binary, &ws, &role, &plot, &home).unwrap();
    let access: Value = serde_json::from_slice(&proof[".claude/access-settings.json"].0).unwrap();
    let deny = access["permissions"]["deny"].as_array().unwrap();
    assert!(deny.contains(&json!("Bash(gh issue create *)")));
    assert!(deny.contains(&json!("Bash(/usr/bin/orca-ide terminal send *)")));
    assert!(
        access["permissions"]["ask"]
            .as_array()
            .unwrap()
            .contains(&json!("Bash(git commit *)"))
    );
    let rules = String::from_utf8_lossy(&proof[".codex/rules/permissions.rules"].0);
    assert!(rules.lines().any(
        |r| r.contains(r#"["gh", "issue", "create"]"#) && r.contains(r#"decision="forbidden""#)
    ));
    role["proof_owner"] = Value::Null;
    role["unattended"] = true.into();
    let full = build(&dist, &binary, &ws, &role, &plot, &home).unwrap();
    let access: Value = serde_json::from_slice(&full[".claude/access-settings.json"].0).unwrap();
    assert!(access["permissions"]["ask"].is_null());
    let rules = String::from_utf8_lossy(&full[".codex/rules/permissions.rules"].0);
    assert!(!rules.contains(r#"decision="prompt""#) && rules.contains(r#"decision="forbidden""#));
}

#[test]
fn long_task_gate_root_has_plain_characters() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let ws = home.join("work");
    let dist = distribution(&ws);
    let task = "slopmeister-long-task-name";
    let state = json!({"plot":"slopmeister","worktree":ws,"task":task,"directory":false,"commit":"allow","shipping":"allow","grants":[],"service_actions":[]});
    let plot: toml::Table = include_str!("../../../../assets/plots/slopmeister/plot.toml")
        .parse()
        .unwrap();
    let files = build(&dist, &ws.join("slop"), &ws, &state, &plot, &home).unwrap();
    write(&ws, &files).unwrap();
    let config: toml::Table = fs::read_to_string(ws.join(".codex/config.toml"))
        .unwrap()
        .parse()
        .unwrap();
    let roots = config["sandbox_workspace_write"]["writable_roots"]
        .as_array()
        .unwrap();
    let gate = slop_spine::receipt::gate_root(&home, task).unwrap();
    assert_eq!(roots[1].as_str(), gate.to_str());
    // Codex gets write access to the same folder the gate creates, and it holds no "~".
    let name = gate.file_name().unwrap().to_str().unwrap();
    assert!(
        name.starts_with(".slop-gate-.") && !name.contains('~'),
        "{name}"
    );
}
#[test]
fn housekeeping_and_deny_shipping_match_rust_guards() {
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().canonicalize().unwrap();
    let dist = distribution(&ws);
    let binary = ws.join("slop");
    let plot: toml::Table = include_str!("../../../../assets/plots/slopmeister/plot.toml")
        .parse()
        .unwrap();
    let render = |commit: &str, shipping: &str, housekeeping: bool| {
        let state = json!({
            "plot": "slopmeister",
            "worktree": ws,
            "task": "slopmeister-unit",
            "directory": false,
            "commit": commit,
            "shipping": shipping,
            "weekly_housekeeping": housekeeping,
            "grants": [],
            "service_actions": []
        });
        build(&dist, &binary, &ws, &state, &plot, &ws).unwrap()
    };

    let allow_deny = render("allow", "deny", true);
    for doc in ["AGENTS.md", "CLAUDE.md"] {
        let text = std::str::from_utf8(&allow_deny[doc].0).unwrap();
        let (_, section) = text
            .split_once("This session is a weekly update session for housekeeping.")
            .unwrap();
        for expected in [
            "ikarus cellar status",
            "ikarus cellar commit",
            "ikarus install drift",
            "ikarus workspace remove",
            "ikarus slot down",
            "ikarus install clean",
            "ikarus doctor",
        ] {
            assert!(section.contains(expected), "{doc} missing {expected}");
        }
        for legacy in [
            "vaultgit",
            "slopmeister-vault",
            "task home:diff",
            "task workspace:remove",
            "task slot:down",
            "bin/slopmeister workstation",
        ] {
            assert!(!section.contains(legacy), "{doc} still contains {legacy}");
        }
        let lines = section.lines().collect::<Vec<_>>();
        assert_eq!(
            lines[1..5]
                .iter()
                .map(|l| l.split('.').next().unwrap())
                .collect::<Vec<_>>(),
            vec!["1", "2", "3", "4"]
        );
        assert!(lines[5].starts_with("End with one done report"));
        assert!(
            text.contains("--redispatch --allow-shipping")
                && !text.contains("even on an operator order")
        );
        assert!(text.contains("Stop and hand off without pushing."));
        assert!(!text.contains("operator instruction may approve the fixed deliver command"));
    }
    let access: Value =
        serde_json::from_slice(&allow_deny[".claude/access-settings.json"].0).unwrap();
    assert_eq!(access["syncClaudeAiSkills"], false);
    let exception = access["autoMode"]["allow"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .find(|s| s.starts_with("Declared weekly housekeeping session:"))
        .unwrap();
    assert!(
        exception.contains("ikarus workspace remove")
            && exception.contains("ikarus slot down")
            && exception.contains("slop is the same program")
    );
    assert!(!exception.contains("task workspace:remove") && !exception.contains("task slot:down"));

    let deny_deny = render("deny", "deny", false);
    for doc in ["AGENTS.md", "CLAUDE.md"] {
        let text = std::str::from_utf8(&deny_deny[doc].0).unwrap();
        assert!(
            text.contains("--redispatch --allow-shipping")
                && !text.contains("even on an operator order")
        );
        assert!(text.contains("grants no push or remote write."));
        assert!(!text.contains("create commits or push"));
        assert!(!text.contains("commit or push"));
        assert!(!text.contains("operator instruction may approve the fixed deliver command"));
    }

    let deny_allow = render("deny", "allow", false);
    for doc in ["AGENTS.md", "CLAUDE.md"] {
        let text = std::str::from_utf8(&deny_allow[doc].0).unwrap();
        assert!(text.contains(
            "Agent shipping permission for this session is allow, but commit permission is deny"
        ));
        assert!(
            text.contains(
                "explicit operator instruction may approve the fixed deliver command once"
            )
        );
        assert!(!text.contains("--allow-shipping"));
        assert!(!text.contains("commit or push"));
    }
}

struct Reap(std::process::Child);
impl Drop for Reap {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn disappearing_pid_is_skipped_without_failing_occupants() {
    use std::process::Command;

    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().canonicalize().unwrap();

    // 1. Reaped exited child PID.
    let mut dead = Command::new("/bin/sh")
        .args(["-c", "exit 0"])
        .spawn()
        .unwrap();
    let dead_pid = dead.id();
    assert!(dead.wait().unwrap().success());

    // 2. Unreaped zombie child PID.
    let mut zombie = Reap(
        Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .unwrap(),
    );
    let zombie_pid = zombie.0.id();
    let mut became_zombie = false;
    for _ in 0..100 {
        let out = Command::new("ps")
            .args(["-p", &zombie_pid.to_string(), "-o", "stat="])
            .output()
            .unwrap();
        if String::from_utf8_lossy(&out.stdout).trim().starts_with('Z') {
            became_zombie = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(became_zombie, "child never entered zombie state");

    // 3. Live child PID.
    let live = Reap(Command::new("/bin/sleep").arg("30").spawn().unwrap());
    let live_pid = live.0.id();

    assert_eq!(super::signature_if_present(dead_pid).unwrap(), None);
    assert!(super::signature(dead_pid).is_err());
    assert_eq!(super::signature_if_present(zombie_pid).unwrap(), None);
    assert!(super::signature(zombie_pid).is_err());
    let live_sig = super::signature_if_present(live_pid).unwrap().unwrap();
    assert!(!live_sig.is_empty());
    assert_eq!(super::signature(live_pid).unwrap(), live_sig);

    let rows = format!(
        "p{dead_pid}\ncclaude\nn{ws}\np{zombie_pid}\ncclaude\nn{ws}\np{live_pid}\ncclaude\nn{ws}\n",
        ws = ws.display()
    );
    let found = super::collect_occupants(&ws, &rows).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["pid"], live_pid);
    assert_eq!(found[0]["signature"], live_sig);

    // One reading of all processes finds the same, also a process that started after it.
    let all = super::signatures().unwrap();
    assert_eq!(all.get(&live_pid), Some(&live_sig));
    assert!(!all.contains_key(&zombie_pid));
    let mut seen = super::Signatures::default();
    let shared = super::occupants_in(&ws, &rows, &mut seen).unwrap();
    assert_eq!(shared, found);
    let late = Reap(Command::new("/bin/sleep").arg("30").spawn().unwrap());
    let rows = format!("p{}\ncclaude\nn{}\n", late.0.id(), ws.display());
    let shared = super::occupants_in(&ws, &rows, &mut seen).unwrap();
    assert_eq!(shared, super::collect_occupants(&ws, &rows).unwrap());
    assert_eq!(shared.len(), 1);

    // Explicitly reap zombie before continuing.
    let _ = zombie.0.wait();

    // 4. Failing ps on a live PID must fail closed (never drop a live occupant).
    let bin = ws.join("fake-bin");
    fs::create_dir_all(&bin).unwrap();
    let fake_ps = bin.join("ps");
    slop_testkit::api::write_program(&fake_ps, "#!/bin/sh\nexit 1\n", 0o755);
    let out = Command::new(std::env::current_exe().unwrap())
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("OCCUPANT_CASE", "failing_ps")
        .env("OCCUPANT_WS", &ws)
        .args([
            "--exact",
            "workspace::tests::failing_ps_guest",
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn only_the_update_check_of_agy_is_no_occupant() {
    use std::process::{Command, Stdio};

    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().canonicalize().unwrap();
    // A real program that accepts every argument and waits on its open stdin.
    let source = ws.join("agy.rs");
    fs::write(
        &source,
        "fn main() { std::io::stdin().read_line(&mut String::new()).unwrap(); }",
    )
    .unwrap();
    let agy = ws.join("agy");
    // Cargo can run with a PATH without the compiler and then names it in RUSTC.
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let built = Command::new(rustc).arg("-o").args([&agy, &source]).status();
    assert!(built.unwrap().success());
    let other = ws.join("other");
    fs::hard_link(&agy, &other).unwrap();
    let start = |program: &Path, args: &[&str]| {
        let mut cmd = Command::new(program);
        Reap(cmd.args(args).stdin(Stdio::piped()).spawn().unwrap())
    };
    let count = |children: &[&Reap]| -> Vec<u64> {
        let rows: String = children
            .iter()
            .map(|c| format!("p{}\ncagy\nn{}\n", c.0.id(), ws.display()))
            .collect();
        let found = super::collect_occupants(&ws, &rows).unwrap();
        found.iter().map(|v| v["pid"].as_u64().unwrap()).collect()
    };
    let id = |child: &Reap| u64::from(child.0.id());

    let worker = start(&agy, &["--conversation", "one"]);
    let updater = start(&agy, &["--bg-updater", "--app_data_dir=antigravity-cli"]);
    assert_eq!(count(&[&worker, &updater]), [id(&worker)]);

    let second = start(&agy, &[]);
    assert_eq!(count(&[&worker, &second]), [id(&worker), id(&second)]);
    // The option hides nothing in another place, in a longer word or on another program.
    let later = start(&agy, &["--conversation", "--bg-updater"]);
    let longer = start(&agy, &["--bg-updater-off"]);
    let foreign = start(&other, &["--bg-updater"]);
    assert_eq!(
        count(&[&later, &longer, &foreign]),
        [id(&later), id(&longer), id(&foreign)]
    );
}

#[test]
fn only_the_window_of_opencode_counts_not_its_own_server() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().canonicalize().unwrap();
    // As a window it starts itself once more with the arguments after the first and prints the number of that child.
    let source = ws.join("opencode.rs");
    fs::write(
        &source,
        r#"use std::process::{Command, Stdio};
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let _child = (args[0] == "window").then(|| {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        let child = cmd.args(&args[1..]).stdin(Stdio::piped()).spawn().unwrap();
        println!("{}", child.id());
        child
    });
    std::io::stdin().read_line(&mut String::new()).unwrap();
}"#,
    )
    .unwrap();
    // A folder with a space must not hide the name of the program.
    let program = ws.join("a b/opencode");
    fs::create_dir(ws.join("a b")).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let built = Command::new(rustc)
        .arg("-o")
        .args([&program, &source])
        .status();
    assert!(built.unwrap().success());
    // The child ends with its window, because its open stdin closes.
    let window = |args: &[&str]| {
        let mut cmd = Command::new(&program);
        cmd.arg("window").args(args);
        let mut child = Reap(
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut line = String::new();
        BufReader::new(child.0.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        (u64::from(child.0.id()), line.trim().parse().unwrap(), child)
    };
    let count = |ids: &[u64]| -> Vec<u64> {
        let rows: String = ids
            .iter()
            .map(|id| format!("p{id}\ncopencode\nn{}\n", ws.display()))
            .collect();
        let found = super::collect_occupants(&ws, &rows).unwrap();
        found.iter().map(|v| v["pid"].as_u64().unwrap()).collect()
    };

    let (own, server, _one) = window(&["serve", "--stdio", "--port", "0"]);
    assert_eq!(count(&[own, server]), [own]);
    assert_eq!(count(&[server, own]), [own]);
    // Without its window in the folder the server counts, and so does every other start.
    assert_eq!(count(&[server]), [server]);
    for args in [
        &["serve", "--port", "0"][..],
        &["run", "serve", "--stdio"],
        &["--prompt", "/opencode serve --stdio"],
        &["--session", "one"],
    ] {
        let (own, other, _two) = window(args);
        assert_eq!(count(&[own, other]), [own, other], "{args:?}");
    }
}

#[test]
fn failing_ps_guest() {
    use std::process::Command;

    if std::env::var("OCCUPANT_CASE").as_deref() != Ok("failing_ps") {
        return;
    }
    let ws = std::path::PathBuf::from(std::env::var_os("OCCUPANT_WS").unwrap());
    let mut dead = Command::new("/bin/sh")
        .args(["-c", "exit 0"])
        .spawn()
        .unwrap();
    let dead_pid = dead.id();
    assert!(dead.wait().unwrap().success());

    let live = Reap(Command::new("/bin/sleep").arg("30").spawn().unwrap());
    let live_pid = live.0.id();

    // Dead PID skips cleanly before ps error.
    let dead_rows = format!("p{dead_pid}\ncclaude\nn{}\n", ws.display());
    assert_eq!(
        super::collect_occupants(&ws, &dead_rows).unwrap(),
        Vec::<Value>::new()
    );

    // Live PID with ps exit 1 must fail closed with ps failed (1).
    let live_rows = format!("p{live_pid}\ncclaude\nn{}\n", ws.display());
    let err = super::collect_occupants(&ws, &live_rows).unwrap_err();
    assert!(err.contains("ps failed (1)"), "{err}");
    let mut seen = super::Signatures::default();
    let err = super::occupants_in(&ws, &live_rows, &mut seen).unwrap_err();
    assert!(err.contains("ps failed (1)"), "{err}");
}

#[test]
fn delivered_rules_carry_the_merge_permission_under_both_names() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let ws = home.join("work");
    let dist = distribution(&ws);
    let state = json!({"plot":"slopmeister","worktree":ws,"task":"slopmeister-unit","directory":false,"commit":"allow","shipping":"allow","grants":[],"service_actions":[]});
    let rules = |tables: &[(&str, &str)]| {
        let mut plot: toml::Table = include_str!("../../../../assets/plots/slopmeister/plot.toml")
            .parse()
            .unwrap();
        for (name, value) in tables {
            let table = toml::Table::from_iter([("acceptance".into(), (*value).into())]);
            plot.insert((*name).into(), table.into());
        }
        build(&dist, &ws.join("slop"), &ws, &state, &plot, &home)
    };
    let line = |value: &str| {
        format!("\nAutopilot (old name Hypergrowth) acceptance for this plot is {value}.\n")
    };
    for (tables, value) in [
        (vec![], "proof"),
        (vec![("autopilot", "operator")], "operator"),
        (vec![("hypergrowth", "operator")], "operator"),
        (vec![("autopilot", "by-risk")], "by-risk"),
        (vec![("hypergrowth", "live")], "live"),
    ] {
        let files = rules(&tables).unwrap();
        for file in ["AGENTS.md", "CLAUDE.md"] {
            let text = std::str::from_utf8(&files[file].0).unwrap();
            assert!(text.contains(&line(value)), "{tables:?} {file}");
            assert_eq!(text.matches("acceptance for this plot is").count(), 1);
        }
    }
    // The delivery refuses by itself, so a caller without the check cannot loosen a plot.
    for tables in [
        vec![("autopilot", "live"), ("hypergrowth", "operator")],
        vec![("autopilot", "operator"), ("hypergrowth", "live")],
        vec![("autopilot", "anything")],
        vec![("hypergrowth", "anything")],
    ] {
        assert!(rules(&tables).is_err(), "{tables:?}");
    }
}
