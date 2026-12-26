use super::*;

#[test]
fn explain_outside_session_suggests_resolve() {
    let t = World::new("slopmeister-preview");
    for dir in [&t.home, &t.repo] {
        let explain = t.error(dir, &["spine", "explain"], "ikarus spine resolve --plot");
        let gate = t.reply(dir, &["spine", "gate"]);
        assert_eq!(gate["ok"], false);
        let reason = gate["error"].as_str().unwrap();
        assert!(!reason.contains("ikarus spine resolve"));
        assert!(explain["error"].as_str().unwrap().starts_with(reason));
    }
}

#[test]
fn gate_isolates_node() {
    // Over 20 bytes, so the gate folder takes the short digest form.
    let name = "slopmeister-node-long-task";
    let mut t = World::new(name);
    t.kickoff = "Mode: spine\n\nCheck the package.";
    t.env.insert("TEST_TOOL", "codex".into());
    t.origin(&t.repo);
    put(
        t.home.join(".config/slop/spine.toml"),
        "[plot.slopmeister.gate]\nsetup=['absent-prep']\ncommand=['absent-gate']\ntimeout_s=10\n",
    );
    for args in [
        vec!["--tool", "codex", "--preflight"],
        vec!["--tool", "codex"],
    ] {
        let reply = t.launch(&args);
        let error = reply["error"].as_str().unwrap();
        assert!(
            error.contains("absent-prep") && error.contains("absent-gate") && !t.ws.exists(),
            "{reply}"
        );
    }
    put(
        t.home.join(".config/slop/spine.toml"),
        "[plot.slopmeister.gate]\ncommand=['env','SLOP_FULL_TEST_PLACES=1','absent-gate']\ntimeout_s=10\n",
    );
    let reply = t.launch(&["--tool", "codex", "--preflight"]);
    let error = reply["error"].as_str().unwrap();
    assert!(error.contains("on this host: absent-gate."), "{reply}");
    put(
        t.home.join(".config/slop/spine.toml"),
        "[plot.slopmeister.gate]\ncommand=['node','pkg/check.cjs']\ntimeout_s=10\n",
    );
    let launch = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert_eq!(launch["ok"], true, "{launch}");
    let ws = &t.ws;
    put(ws.join(".gitignore"), "node_modules/\n");
    put(
        ws.join("node_modules/example-dep/index.js"),
        "module.exports=1",
    );
    put(
        ws.join("pkg/node_modules/example-dep/index.js"),
        "module.exports=2",
    );
    for (dir, version) in [(ws.clone(), "1"), (ws.join("pkg"), "2")] {
        let out = t
            .cmd(&dir, "node")
            .args(["-p", "require('example-dep')"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), version);
    }
    put(
        ws.join("pkg/check.cjs"),
        r#"
const fs = require('node:fs'), path = require('node:path'), os = require('node:os');
const scratch = require('node:module').createRequire(path.join(os.tmpdir(), 'probe.js'));
const version = load => { try { return load('example-dep'); } catch (e) {
    if (e.code !== 'MODULE_NOT_FOUND') throw e;
    return 'missing';
}};
const before = [version(require), version(scratch)];
fs.mkdirSync('pkg/node_modules/example-dep', {recursive:true});
fs.writeFileSync('pkg/node_modules/example-dep/index.js', 'module.exports=2');
fs.writeFileSync(path.join(os.homedir(), 'observed'), JSON.stringify([
    ...before, version(require), process.cwd(), os.tmpdir(), process.env.PWD
]));
"#,
    );
    t.env
        .insert("TMPDIR", path(&ws.join(".slopmeister-tmp")).into());
    t.env
        .insert("NODE_PATH", path(&ws.join("node_modules")).into());
    t.ok(ws, &["candidate", "freeze"]);
    t.ok(ws, &["spine", "gate"]);
    // Some project path checks accept only these characters under the gate folder.
    let root = slop_spine::receipt::gate_root(&t.home, name).unwrap();
    let folder = root.file_name().unwrap().to_str().unwrap();
    assert!(
        folder.starts_with(".slop-gate-.") && folder.len() <= 28,
        "{folder}"
    );
    assert!(
        folder
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-')),
        "{folder}"
    );
    assert!(root.is_dir());
    let observed = read(t.home.join("observed"));
    assert_eq!(observed[0], "missing", "{observed}");
    assert_eq!(observed[1], "missing", "{observed}");
    assert_eq!(observed[2], 2);
    assert_eq!(observed[3], observed[5]);
    for i in [3, 4] {
        let dir = Path::new(observed[i].as_str().unwrap());
        assert!(dir.starts_with(&root));
        assert!(!dir.starts_with(ws) && !dir.exists());
    }
    let planted = root.join("node_modules/example-dep/index.js");
    put(&planted, "module.exports=3");
    t.error(ws, &["spine", "gate"], "unexpected entry in gate directory");
    assert_eq!(text(&planted), "module.exports=3");
    assert_eq!(read(t.config(ws).join("gate.json"))["code"], 125);
    fs::remove_dir_all(root.join("node_modules")).unwrap();
    fs::remove_dir(&root).unwrap();
    symlink(ws.join(".slopmeister-tmp"), root).unwrap();
    t.error(ws, &["spine", "gate"], "unsafe gate directory");
    assert_eq!(read(t.config(ws).join("gate.json"))["code"], 125);
}

#[test]
fn gate_prepares_slot_and_workspace_dependencies() {
    let name = "slopmeister-deps";
    let mut t = World::new(name);
    t.env.insert("TEST_TOOL", "codex".into());
    t.env
        .insert("SLOT_STATE_DIR", path(&t.home.join("slots")).into());
    let base = free_ports();
    let port = base + 1;
    let config = t.home.join(".config/slop");
    put(
        config.join("overlay/plots/slopmeister/plot.toml"),
        PLOT.replace(
            "none = true",
            &format!("max = 1\n[slots.ports]\nSAMPLE_PORT = {base}"),
        ),
    );
    let profile = config.join("spine.toml");
    put(
        &profile,
        "[plot.slopmeister.gate]\nsetup=['node','prepare.cjs']\ncommand=['node','check.cjs']\ntimeout_s=8\n",
    );
    t.origin(&t.repo);
    for kickoff in [
        "Mode: spine (ticket 5)\n\nCheck the workspace.",
        "Mode: spine\n\nCheck the workspace.",
    ] {
        t.kickoff = kickoff;
        let refused = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
        let error = refused["error"].as_str().unwrap();
        assert!(error.contains("needs slot up"), "{kickoff}: {error}");
    }
    t.ok(
        &t.home,
        &[
            "slot",
            "up",
            path(&t.repo),
            "slopmeister",
            name,
            "--slot",
            "1",
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--confirm-timeout",
            "3",
        ],
    );
    put(profile, "");
    let ws = &t.ws;
    put(ws.join(".gitignore"), "node_modules/\n.env.local\n");
    put(ws.join("lib/index.js"), "module.exports=42");
    put(
        ws.join("package.json"),
        r#"{"name":"gate","private":true,"workspaces":["lib"]}"#,
    );
    put(
        ws.join("lib/package.json"),
        r#"{"name":"workspace-lib","version":"1.0.0"}"#,
    );
    put(
        ws.join("package-lock.json"),
        r#"{"name":"gate","lockfileVersion":3,"packages":{"":{"name":"gate","workspaces":["lib"]},"lib":{"name":"workspace-lib","version":"1.0.0"},"node_modules/workspace-lib":{"resolved":"lib","link":true}}}"#,
    );
    put(
        ws.join("prepare.cjs"),
        r#"
const fs = require('node:fs');
const git = (...args) => require('node:child_process').execFileSync('git', args);
if (fs.existsSync('.env.local')) throw Error('setup ran twice');
fs.copyFileSync('.slot.env','.env.local');
switch (process.env.CASE) {
    case 'staged': git('rm','--cached','lib/index.js'); break;
    case 'hidden': git('update-index','--assume-unchanged','lib/index.js');
                   fs.writeFileSync('lib/index.js',''); break;
    case 'extra': fs.writeFileSync('injected.js',''); break;
    case 'slot': fs.writeFileSync('.slot.env','SLOT=9'); break;
    case 'filter': // Only the last Git call of the check has its own index.
                   git('config','filter.late.clean',
                       "sh -c '[ -z \"$GIT_INDEX_FILE\" ] || echo SLOT=9 > .slot.env; cat'");
                   fs.writeFileSync('.git/info/attributes','check.cjs filter=late'); break;
    case 'timeout': setTimeout(() => {}, 15000); break;
    case 'verbose': process.stdout.write('x'.repeat(1024 * 1024 + 1)); break;
    case 'broken': console.error('dependency unavailable'); process.exit(7);
    default:
        require('node:child_process').execFileSync('npm',
            ['ci','--offline','--ignore-scripts','--no-audit','--no-fund','--cache',require('node:os').tmpdir()+'/npm'],
            {stdio:'inherit'});
}
"#,
    );
    put(
        ws.join("check.cjs"),
        r#"
const fs = require('node:fs');
const assert = require('node:assert/strict');
assert.equal(require('workspace-lib'),42);
assert.equal(process.version,process.env.EXPECTED_NODE);
if (process.env.IN_GATE) assert.equal(process.umask(),0o077);
fs.writeFileSync(process.env.HOME+'/ran','yes');
require('node:assert').equal(fs.readFileSync('.env.local','utf8').match(/^SAMPLE_PORT=(\d+)$/m)[1], process.env.EXPECTED_PORT);
if (process.env.CASE === 'fail') {
    console.log('API_TOKEN=synthetic-sensitive-value\nnot ok 40 - document\n  error: lost heading');
    console.log('ok\n'.repeat(5000)+'suite failed');
    console.error('API_TOKEN=synthetic-sensitive-value');
    console.error('\x1b[31mfailed: widget\u202e');
    console.error('task: Failed to run task "docs:check": task: Failed to run task "docs:test": exit status 1');
    console.error('task: [check] echo Failed to run task "echoed"\ntask: Failed to run task "check": exit status 201');
    process.exit(9);
}
"#,
    );
    t.env.insert("EXPECTED_PORT", port.to_string());
    let version = t.cmd(ws, "node").arg("--version").output().unwrap();
    t.env.insert(
        "EXPECTED_NODE",
        String::from_utf8(version.stdout).unwrap().trim().into(),
    );
    let frozen = t.ok(ws, &["candidate", "freeze"]);
    for script in ["prepare.cjs", "check.cjs"] {
        let out = t.cmd(ws, "node").arg(script).output().unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    fs::remove_file(t.home.join("ran")).unwrap();
    let env = text(ws.join(".env.local"));
    t.env.insert("IN_GATE", "1".into());
    let gate = ["spine", "gate"];
    t.ok(ws, &gate);
    let ran = t.home.join("ran");
    fs::remove_file(&ran).unwrap();
    assert_eq!(text(ws.join(".env.local")), env);
    assert_eq!(t.ok(ws, &["candidate", "status"]), frozen);
    let record = t.config(ws).join("gate.json");
    for (case, expected) in [
        ("hidden", "setup changed"),
        ("staged", "setup changed"),
        ("extra", "setup changed"),
        ("slot", "setup changed"),
        ("filter", "changed the slot allocation"),
        ("broken", "dependency unavailable"),
        ("verbose", "gate setup output exceeded"),
        ("timeout", "124"),
    ] {
        t.env.insert("CASE", case.into());
        let reply = t.error(ws, &gate, "gate setup");
        let message = reply["error"].as_str().unwrap();
        let log = Path::new(message.rsplit_once("Log: ").unwrap().1);
        assert!(text(log).contains(expected), "{message}");
        assert!(!ran.exists());
        assert_ne!(read(&record)["code"], 0);
    }
    t.env.insert("CASE", "fail".into());
    let reply = t.error(ws, &gate, "exit 9");
    let msg = reply["error"].as_str().unwrap();
    assert!(
        msg.contains(frozen["base"].as_str().unwrap()) && msg.contains(&t.env["EXPECTED_NODE"])
    );
    assert!(msg.contains("Failed tasks: docs:test, check."), "{msg}");
    assert!(!msg.contains("widget") && !msg.contains("synthetic-sensitive-value"));
    let log = Path::new(msg.rsplit_once("Log: ").unwrap().1);
    assert!(!log.starts_with(ws) && log.starts_with(&t.home));
    assert_eq!(log.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let output = text(log);
    assert!(output.contains("suite failed") && output.contains("failed: widget"));
    assert!(output.contains("not ok 40 - document\n  error: lost heading"));
    assert!(!output.contains(['\x1b', '\u{202e}']));
    assert!(!output.contains("synthetic-sensitive-value") && output.contains("[REDACTED]"));
    assert!(!text(&record).contains("widget"));
    t.env.remove("CASE");
    t.ok(ws, &gate);
    assert_eq!(read(record)["code"], 0);
    assert_eq!(text(log), output);
    assert!(
        fs::read_dir(t.home.join(format!(".slop-gate-{name}")))
            .unwrap()
            .all(|e| e
                .unwrap()
                .path()
                .extension()
                .is_some_and(|ext| ext == "log"))
    );
}

/// `keep` names what holds the gate folder when the workspace goes.
fn shared_gate_folder(keep: &str) {
    let name = "slopmeister-329-shared-gate-folder";
    let mut t = World::new(name);
    t.kickoff = "Mode: spine\n\nCheck it.";
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_GROUP", "1".into());
    let second = t.target("second");
    t.origin(&t.repo);
    t.origin(&second);
    // The gate that finds `hold` waits until `held` goes. Every other gate passes at once. Each one
    // leaves a read-only folder in its copy, as a module cache does.
    put(
        t.home.join(".config/slop/spine.toml"),
        "[plot.slopmeister.gate]\ncommand=['sh','-c','mkdir -p cache/in; chmod 500 cache; if mv \"$HOME/hold\" \"$HOME/held\" 2>/dev/null; then while [ -e \"$HOME/held\" ]; do sleep 0.05; done; fi']\ntimeout_s=30\n",
    );
    t.ok(
        &t.home,
        &[
            "launch",
            path(&t.repo),
            "slopmeister",
            name,
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--confirm-timeout",
            "3",
            "--repository",
            path(&second),
        ],
    );
    let companion = t.ws.join(".slopmeister-repos/second");
    freeze(&t, &t.ws, "one");
    freeze(&t, &companion, "two");
    let root = slop_spine::receipt::gate_root(&t.home, name).unwrap();
    let runs = || -> std::collections::BTreeSet<_> {
        fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.join("copy").is_dir())
            .collect()
    };
    let (hold, held) = (t.home.join("hold"), t.home.join("held"));
    let start = || {
        put(&hold, "");
        let mut cmd = t.cmd(&t.ws, env!("CARGO_BIN_EXE_slop"));
        let child = cmd.args(["spine", "gate"]).spawn().unwrap();
        let start = std::time::Instant::now();
        while !held.exists() {
            assert!(start.elapsed().as_secs() < 20, "gate did not start");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        child
    };
    let mut killed = start();
    killed.kill().unwrap();
    killed.wait().unwrap();
    fs::remove_file(&held).unwrap();
    let dead = runs();
    assert_eq!(dead.len(), 1);
    // An older version left no lock in its copy.
    let old = root.join(".run-old");
    fs::create_dir_all(old.join("copy")).unwrap();
    // A gate of the companion runs beside one of the primary and leaves its copy alone.
    let mut running = start();
    let live = runs();
    assert!(live.len() == 2 && live.contains(&old) && live.is_disjoint(&dead));
    t.ok(&companion, &["spine", "gate"]);
    assert_eq!(runs(), live);
    fs::remove_file(&held).unwrap();
    assert!(running.wait().unwrap().success());
    assert_eq!(runs(), [old.clone()].into());

    let log = root.join("failure-1.log");
    put(&log, "last failure");
    fs::set_permissions(old.join("copy"), fs::Permissions::from_mode(0o500)).unwrap();
    let legacy = slop_spine::receipt::legacy_gate_root(&t.home, name)
        .unwrap()
        .unwrap();
    fs::create_dir_all(legacy.join(".run-old")).unwrap();
    fs::set_permissions(&legacy, fs::Permissions::from_mode(0o700)).unwrap();
    let other = t.home.join(".slop-gate-slopmeister-other");
    fs::create_dir(&other).unwrap();
    if keep == "namesake" {
        let refs = t.home.join(".local/state/slop/launch-refs");
        let record = json!({"version":1,"workspace":second.join(".worktrees").join(name)});
        let file = refs.join(format!("{}.1.1.json", "0".repeat(64)));
        put(&file, record.to_string());
        fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let running = (keep == "running").then(&start);
    let copies = runs();
    if keep == "foreign" {
        put(root.join("notes.txt"), "mine");
    }
    fs::remove_file(t.state.join("live")).unwrap();
    let removed = t.ok(&t.home, &["workspace", "remove", path(&t.ws)]);
    assert_eq!(removed["removed"], true, "{removed}");
    for path in [&root, &log, &old].into_iter().chain(&copies) {
        assert_eq!(path.exists(), !keep.is_empty(), "{}", path.display());
    }
    // One folder that stays does not hold back the other one.
    assert_eq!(legacy.exists(), keep == "namesake");
    assert!(other.is_dir());
    if let Some(mut gate) = running {
        fs::remove_file(&held).unwrap();
        gate.wait().unwrap();
    }
}

#[test]
fn a_killed_gate_leaves_no_copy_and_removal_no_folder() {
    shared_gate_folder("");
}

#[test]
fn removal_keeps_the_gate_folder_of_a_namesake() {
    shared_gate_folder("namesake");
}

#[test]
fn removal_keeps_the_folder_of_a_running_gate() {
    shared_gate_folder("running");
}

#[test]
fn removal_keeps_foreign_files_in_a_gate_folder() {
    shared_gate_folder("foreign");
}

#[test]
fn gate_and_proof_delivery() {
    delivery(true);
}
#[test]
fn gate_and_proof_delivery_with_optional_tester() {
    delivery(false);
}

pub(super) fn freeze(t: &World, ws: &Path, value: &str) -> String {
    put(ws.join("change"), value);
    t.git(ws, &["add", "change"]);
    t.git(ws, &["commit", "-qm", "Apply change"]);
    t.ok(ws, &["candidate", "freeze"])["id"]
        .as_str()
        .unwrap()
        .into()
}

fn delivery(high: bool) {
    let name = "slopmeister-replay";
    let mut t = World::new(name);
    t.kickoff = "Mode: spine\n\nCheck it.";
    t.env.insert("TEST_TOOL", "codex".into());
    t.env.insert("TEST_GROUP", "1".into());
    let home = &t.home;
    let ws = &t.ws;
    let repo = &t.repo;
    let config = home.join(".config/slop");
    put(
        config.join("overlay/plots/custom/plot.toml"),
        PLOT.replace("commit = \"allow\"", "commit = \"deny\""),
    );
    for file in Path::new(ROOT)
        .join("assets/plots/slopmeister")
        .read_dir()
        .unwrap()
    {
        let file = file.unwrap();
        if file.file_name() != "plot.toml" {
            put(
                config.join("overlay/plots/custom").join(file.file_name()),
                text(file.path()),
            );
        }
    }
    t.error(
        home,
        &[
            "launch",
            path(repo),
            "custom",
            "custom-worker",
            "--tool",
            "codex",
            "--preflight",
        ],
        "[plot.custom.gate]",
    );
    let launch = [
        "launch",
        path(repo),
        "slopmeister",
        name,
        "--tool",
        "codex",
        "--model",
        "fixture-model",
        "--confirm-timeout",
        "3",
    ];
    for extra in [&["--preflight"][..], &[]] {
        let reply = t.error(
            home,
            &[&launch[..], &["--set", "stability=high"], extra].concat(),
            "[plot.slopmeister.mutation]",
        );
        let msg = reply["error"].as_str().unwrap();
        assert!(
            msg.contains("spine.toml")
                && msg.contains("timeout_s")
                && msg.contains("command")
                && !ws.exists()
        );
    }
    assert_eq!(
        t.ok(home, &[&launch[..], &["--preflight"]].concat())["gate"],
        "standard"
    );
    assert_eq!(
        t.ok(
            home,
            &[
                "launch",
                path(repo),
                "example-notes",
                "example-notes-read",
                "--tool",
                "codex",
                "--set",
                "stability=high",
                "--preflight"
            ]
        )["preflight"],
        true
    );
    let second = t.target("second");
    t.origin(repo);
    t.origin(&second);
    let (hook, stability) = if high {
        ("mutation", "stability=high")
    } else {
        ("gate", "stability=normal")
    };
    put(
        config.join("spine.toml"),
        format!("[plot.slopmeister.{hook}]\ncommand=[\"test\",\"-s\",\"change\"]\ntimeout_s=10\n"),
    );
    t.ok(
        home,
        &[
            &launch[..],
            &["--set", stability, "--repository", path(&second)],
        ]
        .concat(),
    );
    let companion = ws.join(".slopmeister-repos/second");
    freeze(&t, ws, "");
    let gate = ["spine", "gate"];
    let failure = t.error(ws, &gate, "failed gate record");
    let message = failure["error"].as_str().unwrap();
    assert!(message.contains("exit 1") && message.contains("ikarus spine explain"));
    let first = freeze(&t, ws, "one");
    let mut other = freeze(&t, &companion, if high { "broken" } else { "two" });
    assert_eq!(
        t.ok(ws, &["spine", "gate", "--cwd", path(ws)])["depth"],
        if high { "mutation" } else { "standard" }
    );
    let child = repo.join(".worktrees/slopmeister-proof");
    fs::remove_file(t.state.join("live")).unwrap();
    t.env.insert("TEST_OWNER", path(ws).into());
    t.env.insert("TEST_WS", path(&child).into());
    let proof = t.ok(
        home,
        &[
            "launch",
            path(repo),
            "slopmeister",
            "slopmeister-proof",
            "--tool",
            "codex",
            "--model",
            "fixture-model",
            "--proof-for",
            name,
            "--confirm-timeout",
            "3",
        ],
    );
    assert_eq!(proof["proof_run"], "run_proof");
    let evidence = t.root.join("evidence");
    put(
        &evidence,
        "### Scenario combined: Check both trees\nChecked the frozen change",
    );
    let receipt = |t: &World, candidate: &str, verdict: &str, kind: &str, error: &str| {
        let args = [
            "spine",
            "receipt",
            kind,
            "--candidate",
            candidate,
            "--verdict",
            verdict,
            "--evidence-file",
            path(&evidence),
        ];
        if error.is_empty() {
            t.ok(&child, &args)
        } else {
            t.error(&child, &args, error)
        }
    };
    let pickup = ["spine", "receipt", "tester", "--run", "run_proof"];
    let recheck = ["spine", "receipt", "recheck", "--run", "run_proof"];
    // A launch whose registration failed saves no route. Only the bound terminal makes it good.
    for (tree, key) in [
        (&child, "proof_route"),
        (ws, "proof_runs"),
        (&companion, "proof_runs"),
    ] {
        let file = t.config(tree).join("state.json");
        let mut state = read(&file);
        assert!(state.as_object_mut().unwrap().remove(key).is_some());
        fs::write(&file, state.to_string()).unwrap();
    }
    t.env.insert("ORCA_TERMINAL_HANDLE", "term_fixture".into());
    receipt(&t, &first, "pass", "tester", "proof terminal");
    t.env.insert("ORCA_TERMINAL_HANDLE", "term_proof".into());
    let send = |id: &str, verdict: &str, kind: &str| receipt(&t, id, verdict, kind, "");
    let file = t.state.join("slopmeister-proof.run");
    let run = text(&file);
    put(&file, "run_abcdef12");
    receipt(&t, &first, "pass", "tester", "unconfirmed-run");
    put(file, run);
    assert_eq!(t.ok(ws, &["spine", "explain"])["proof_runs"], json!([]));
    receipt(&t, &"0".repeat(64), "pass", "tester", "candidate");
    assert_eq!(
        t.ok(ws, &["spine", "explain"])["proof_runs"],
        json!(["run_proof"])
    );
    // A missing or changed program must not vouch for a proof.
    let release = read(t.config(ws).join("state.json"))["release"].clone();
    let folder = home.join(".local/share/slop/releases");
    let program = folder.join(release.as_str().unwrap()).join("slop");
    let saved = t.root.join("program");
    fs::rename(&program, &saved).unwrap();
    receipt(&t, &first, "pass", "tester", "binary digest mismatch");
    executable(&program, "#!/bin/sh\n# changed\n");
    receipt(&t, &first, "pass", "tester", "binary digest mismatch");
    fs::rename(saved, program).unwrap();
    // A session exists here, so its error gets no hint for the time before a launch.
    let guard = t.config(ws).join("spine.guard");
    fs::set_permissions(&guard, fs::Permissions::from_mode(0o644)).unwrap();
    let broken = t.error(ws, &["spine", "explain"], "spine.guard");
    assert!(!broken["error"].as_str().unwrap().contains("spine resolve"));
    fs::set_permissions(&guard, fs::Permissions::from_mode(0o600)).unwrap();
    receipt(&t, &first, "pass", "gate", "tester or recheck");
    fs::set_permissions(&evidence, fs::Permissions::from_mode(0o644)).unwrap();
    receipt(&t, &first, "pass", "tester", "private evidence");
    fs::set_permissions(&evidence, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        send(&first, "pass", "tester")["next"],
        "ikarus spine receipt tester --run run_proof"
    );
    t.error(
        ws,
        &["spine", "receipt", "tester", "--run", "run_abcdef12"],
        "foreign proof",
    );
    t.error(ws, &recheck, "proof-run_proof-recheck.json");
    assert_eq!(t.ok(ws, &pickup)["candidate"], first);
    send(&first, "fail", "tester");
    t.error(ws, &pickup, "failed tester");
    send(&first, "pass", "tester");
    t.ok(ws, &pickup);
    send(&other, "fail", "tester");
    t.error(&companion, &pickup, "failed tester");
    if high {
        other = freeze(&t, &companion, "two");
        send(&other, "pass", "tester");
        assert_eq!(t.ok(&companion, &pickup)["candidate"], other);
    }
    executable(
        t.home.join(".local/bin/codex"),
        r#"#!/bin/sh
set -eu
while test "$1" != --add-dir; do shift; done
grep -Fq "$2"
grep -Eq '^(two|changed)$' "$2/change"
grep -Eq '^(one|fixed)$' change
test ! -e "$2/AGENTS.md"
echo combined >> "$HOME/reviews"
printf 'OpenAI Codex v0.177.1\n--------\nworkdir: .\nmodel: gpt-6.2-sol\nreasoning effort: high\n--------\n' >&2
echo '{"passed":true}'
"#,
    );
    let review = [
        "review",
        "run",
        "--mode",
        "diff",
        "--guide",
        path(&evidence),
        "--prompt",
        "Check both trees",
    ];
    let verdict = t.ok(ws, &[&review[..], &["--candidate", &first]].concat());
    assert_eq!(verdict["members"][0]["candidate"], first);
    assert_eq!(verdict["members"][1]["candidate"], other);
    assert_eq!(text(home.join("reviews")), "combined\n");
    t.error(&companion, &review, "primary");
    let check = ["deliver", "--check"];
    let push = ["deliver", "--push-only"];
    t.error(ws, &["deliver", "--check", "--push-only"], "--check");
    assert!(
        t.error(ws, &push, "gate.json")["error"]
            .as_str()
            .unwrap()
            .contains("second")
    );
    t.ok(&companion, &gate);
    if !high {
        t.error(ws, &check, "failed tester");
        t.error(&companion, &push, "failed tester");
        return;
    }
    t.error(ws, &check, "recheck");
    send(&other, "pass", "recheck");
    t.ok(&companion, &recheck);
    send(&first, "fail", "tester");
    t.error(&companion, &check, "proof changed");
    send(&first, "pass", "tester");
    t.ok(ws, &pickup);
    put(companion.join("change"), "drift");
    t.error(ws, &push, "changed");
    put(companion.join("change"), "two");
    let remote = t.git(&companion, &["remote", "get-url", "origin"]);
    t.git(
        &companion,
        &["remote", "set-url", "origin", path(&t.root.join("wrong"))],
    );
    t.error(ws, &push, "origin differs");
    t.git(&companion, &["remote", "set-url", "origin", &remote]);
    t.ok(
        ws,
        &[
            "workspace",
            "repository",
            "add",
            "--workspace",
            path(ws),
            "--repo",
            path(&second),
            "--push-branch",
            "feature/x",
        ],
    );
    for (member, branch) in [(ws, name), (&companion, "feature/x")] {
        assert_eq!(t.ok(member, &check)["ready"], true);
        let heads = || t.git(member, &["ls-remote", "--heads", "origin"]);
        let before = heads();
        assert_eq!(t.ok(member, &push)["pushed"], true);
        let head = t.git(member, &["rev-parse", "HEAD"]);
        let after = heads();
        let new: Vec<_> = after
            .lines()
            .filter(|line| !before.lines().any(|old| old == *line))
            .collect();
        assert_eq!(new, [format!("{head}\trefs/heads/{branch}")]);
    }
    other = freeze(&t, &companion, "changed");
    assert_eq!(t.ok(ws, &review)["members"][1]["candidate"], other);
    t.error(ws, &push, "foreign gate");
    t.ok(&companion, &gate);
    send(&other, "pass", "tester");
    t.ok(&companion, &pickup);
    send(&other, "pass", "recheck");
    t.ok(&companion, &recheck);
    let fixed = freeze(&t, ws, "fixed");
    t.ok(ws, &gate);
    receipt(&t, &first, "pass", "tester", "candidate");
    t.ok(ws, &review);
    send(&fixed, "pass", "tester");
    t.ok(ws, &pickup);
    t.error(&companion, &check, "recheck");
    send(&fixed, "pass", "recheck");
    t.ok(ws, &recheck);
    assert_eq!(t.ok(&companion, &check)["ready"], true);
    let third = t.target("third");
    t.origin(&third);
    t.ok(
        ws,
        &[
            "workspace",
            "repository",
            "add",
            "--workspace",
            path(ws),
            "--repo",
            path(&third),
        ],
    );
    freeze(&t, &ws.join(".slopmeister-repos/third"), "three");
    assert_eq!(t.ok(ws, &review)["members"].as_array().unwrap().len(), 3);
    t.error(&companion, &push, "gate.json");
}
#[test]
fn readiness_stops_before_worker_and_rechecks_owned_slot() {
    let name = "slopmeister-ready";
    let mut t = World::new(name);
    let (bot, _guard) = manager(&mut t);
    let extra = t.root.join("extra-vault");
    t.env.insert("SLOPMEISTER_VAULT", path(&extra).into());
    let home = &t.home;
    let ws = &t.ws;
    t.env
        .insert("SLOT_STATE_DIR", path(&home.join("slots")).into());
    let base = free_ports();
    let port = base + 1;
    let config = home.join(".config/slop/overlay/plots/slopmeister/plot.toml");
    let plot = PLOT.replace(
        "none = true",
        &format!("max=1\nsetup=['prepare']\ncompose='db.yml'\n[slots.ports]\nDB_PORT={base}"),
    );
    let up = [
        "slot",
        "up",
        path(&t.repo),
        "slopmeister",
        name,
        "--tool",
        "codex",
        "--model",
        "fixture-model",
        "--managed-by",
        "bot:sample",
        "--confirm-timeout",
        "3",
    ];
    let check = [&up[..], &["--preflight"]].concat();
    let reuse = [
        "launch",
        path(&t.repo),
        "slopmeister",
        name,
        "--redispatch",
        "--managed-by",
        "bot:sample",
        "--preflight",
    ];
    let declare = |list: &str| put(&config, format!("{plot}\n[target.readiness]\n{list}\n"));
    let fail = |args: &[&str], expected: &str| {
        let v = t.error(&bot, args, expected);
        assert!(
            v["error"].as_str().unwrap().contains("ms")
                && !v.to_string().contains("synthetic-secret"),
            "{v}"
        );
        let error = v["error"].as_str().unwrap();
        assert!(
            error.contains("manager=bot:sample host=local worker=slopmeister-ready"),
            "{error}"
        );
        assert!(!t.state.join("live").exists());
        v
    };
    for bad in [
        "files=['../file']",
        "listeners=['OTHER']",
        "logins=['sh']",
        "tools=['sh@1']",
    ] {
        declare(bad);
        t.error(&bot, &check, "readiness");
    }
    put(t.repo.join("db.yml"), "services: {}");
    t.git(&t.repo, &["add", "db.yml"]);
    t.git(&t.repo, &["commit", "-m", "fixture"]);
    executable(
        t.tools.join("prepare"),
        "#!/bin/sh\necho setup >> \"$HOME/calls\"\n",
    );
    executable(
        t.tools.join("docker"),
        r#"#!/bin/sh
case "$*" in
    *"config --format json"*) printf '{"services":{"db":{}}}\n' ;;
    *" ps "*) cat "$HOME/health" ;;
esac
"#,
    );
    declare("tools=['missing-host-tool']");
    fail(&check, "missing-host-tool");
    declare("tools=['node@999']");
    fail(&up, "node@999");
    declare("tools=['gnu-tar']");
    executable(t.tools.join("tar"), "#!/bin/sh\necho bsdtar\n");
    fail(&check, "GNU tar");
    fs::remove_file(t.tools.join("tar")).unwrap();
    declare(
        "tools=['node','./bin/check']\nfiles=['.env.local']\nlisteners=['DB_PORT']\nlogins=['gh']",
    );
    let gh = t.tools.join("gh");
    fs::remove_file(&gh).unwrap();
    executable(&gh, "#!/bin/sh\necho synthetic-secret >&2\nexit 1\n");
    fail(&check, "gh auth login");
    executable(&gh, "#!/bin/sh\nsleep 30\n");
    fail(&check, "timed out");
    executable(&gh, "#!/bin/sh\ntest \"$1 $2\" = 'auth status'\n");
    let pre = t.ok(&bot, &check);
    assert!(pre["readiness_ms"].is_number() && !ws.exists(), "{pre}");
    put(
        home.join("health"),
        json!({"State":"running","Service":"db","Health":"healthy"}).to_string(),
    );
    let missing = fail(&up, ".env.local");
    let error = missing["error"].as_str().unwrap();
    assert!(
        error.contains("Systemic") && error.contains("vault") && error.contains("missing"),
        "{error}"
    );
    let state = t.config(ws).join("state.json");
    let before = read(&state);
    assert_eq!(before["manager_run"], "bot:sample");
    private_dir(&extra);
    let mismatch = fail(&reuse, "SLOPMEISTER_VAULT");
    let reason = mismatch["error"].as_str().unwrap();
    assert!(
        reason.contains("unset") && !reason.contains(path(&t.root)),
        "{reason}"
    );
    fs::remove_dir(&extra).unwrap();
    assert_eq!(read(state), before);
    assert!(!text(t.state.join("calls")).contains("orchestration send"));
    let file = ws.join(".env.local");
    symlink(home.join("calls"), &file).unwrap();
    let local = fail(&reuse, ".env.local");
    let error = local["error"].as_str().unwrap();
    assert!(
        error.contains("Repair") && !error.contains("Systemic"),
        "{error}"
    );
    fs::remove_file(&file).unwrap();
    put(&file, "fixture");
    fail(&reuse, "bin/check");
    executable(ws.join("bin/check"), "#!/bin/sh\nexit 1\n");
    let allocation = ws.join(".slot.env");
    let row = text(&allocation);
    put(
        &allocation,
        row.replace(&format!("DB_PORT={port}"), "DB_PORT=0"),
    );
    fail(&reuse, ".slot.env");
    put(&allocation, row);
    let health = |status: &str| {
        put(
            home.join("health"),
            json!({"State":"running","Service":"db","Health":status}).to_string(),
        )
    };
    health("unhealthy");
    fail(&reuse, "db");
    health("healthy");
    fail(&reuse, "DB_PORT");
    let _db = std::net::TcpListener::bind(("127.0.0.1", port as u16)).unwrap();
    let ready = t.ok(&bot, &reuse);
    assert!(ready["readiness_ms"].is_number(), "{ready}");
    eprintln!(
        "readiness host {} ms, owned slot {} ms",
        pre["readiness_ms"], ready["readiness_ms"]
    );
    for result in [&pre, &ready] {
        assert!(result["readiness_ms"].as_u64().unwrap() < 5000);
    }
    let started = t.ok(&bot, &reuse[..reuse.len() - 1]);
    assert_eq!(started["confirmed"], true, "{started}");
    assert!(started["readiness_ms"].is_number() && t.state.join("live").exists());
    assert_eq!(text(home.join("calls")), "setup\n");
}

#[test]
fn proof_permission_modes() {
    for (tool, full, flag) in [
        ("claude", true, "--dangerously-skip-permissions"),
        ("codex", true, "--dangerously-bypass-approvals-and-sandbox"),
        ("claude", false, "--permission-mode auto"),
        ("codex", false, "approval_policy=\"on-request\""),
    ] {
        let owner = "slopmeister-owner";
        let mut t = World::new(owner);
        if !full {
            put(
                t.home.join(".config/slop/config.toml"),
                format!("permissions.{tool}.slopmeister.mode='ask-first'\n"),
            );
        }
        t.env.insert("TEST_TOOL", tool.into());
        if tool == "claude" {
            private_dir(&t.root.join("claude/projects"));
        }
        let args = ["--tool", tool, "--model", "fixture-model"];
        let native = if tool == "codex" {
            &["--", "-c", r#"approvals_reviewer="user""#][..]
        } else {
            &[]
        };
        let reply = t.launch(&[&args[..], native].concat());
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(text(t.state.join(format!("{owner}.command"))).contains(flag));
        fs::remove_file(t.state.join("live")).unwrap();
        t.env.insert("TEST_OWNER", path(&t.ws).into());
        t.ws = t.repo.join(".worktrees/slopmeister-proof");
        t.env.insert("TEST_WS", path(&t.ws).into());
        if tool == "codex" && full {
            let refused = t.launch(&["--tool", "agy", "--proof-for", owner]);
            assert!(
                refused["error"]
                    .as_str()
                    .unwrap()
                    .contains("--proof-for excludes --tool agy")
            );
            println!("{} proof agy unsupported", std::env::consts::OS);
        }
        let reply = t.launch(&[&args[..], &["--proof-for", owner], native].concat());
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(text(t.state.join("slopmeister-proof.command")).contains(flag));
        let state = read(t.config(&t.ws).join("state.json"));
        assert_eq!(state["unattended"], full);
        assert_eq!(state["shipping"], "deny");
        assert_worker_tools(&t.ws);
        let access = read(t.ws.join(".claude/access-settings.json"));
        let denies = access["permissions"]["deny"].as_array().unwrap();
        assert!(denies.contains(&json!("Bash(gh issue create *)")));
        assert!(denies.contains(&json!("Bash(/usr/bin/orca-ide terminal send *)")));
        let rules = text(t.ws.join(".codex/rules/permissions.rules"));
        assert!(
            rules
                .lines()
                .any(|r| r.contains(r#"["gh", "issue", "create"]"#)
                    && r.contains(r#"decision="forbidden""#))
        );
        println!(
            "{} worker and proof argv {tool} {flag}",
            std::env::consts::OS
        );
    }
}

#[test]
fn local_cargo_readiness_and_gate_work_without_cargo_on_path() {
    let name = "slopmeister-cargo-local";
    let mut t = World::new(name);
    t.kickoff = "Mode: spine\n\nCheck cargo path fallback.";
    t.env.insert("TEST_TOOL", "codex".into());
    t.origin(&t.repo);

    let git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git on host PATH");
    let sys = t.root.join("sys");
    private_dir(&sys);
    symlink(&git, sys.join("git")).unwrap();
    let minimal_path = format!("{}:/bin", path(&sys));
    let launch_path = std::env::join_paths(
        std::env::split_paths(&t.env["PATH"]).filter(|d| !d.join("cargo").is_file()),
    )
    .unwrap()
    .into_string()
    .unwrap();

    t.env.insert("PATH", minimal_path.clone());
    let missing = t.launch(&["--tool", "codex", "--preflight"]);
    assert_eq!(missing["ok"], false, "{missing}");
    let error = missing["error"].as_str().unwrap();
    let cargo_bin = t.home.join(".cargo/bin");
    for expected in [
        "Missing standard gate programs on this host: cargo",
        "Searched:",
        path(&sys),
        "/bin",
        path(&cargo_bin),
    ] {
        assert!(error.contains(expected), "missing {expected:?} in {error}");
    }
    assert!(!t.ws.exists());

    // Non-executable cargo in ~/.cargo/bin must still fail readiness.
    put(cargo_bin.join("cargo"), "#!/bin/sh\nexit 0\n");
    let non_exec = t.launch(&["--tool", "codex", "--preflight"]);
    assert_eq!(non_exec["ok"], false, "{non_exec}");
    assert!(
        non_exec["error"]
            .as_str()
            .unwrap()
            .contains("Missing standard gate programs on this host: cargo"),
        "{non_exec}"
    );
    assert!(!t.ws.exists());
    fs::remove_file(cargo_bin.join("cargo")).unwrap();

    // Symlinked executable cargo plus sibling Rust tools in ~/.cargo/bin pass preflight and gate.
    executable(
        cargo_bin.join("rustup"),
        r#"#!/bin/sh
set -eu
for tool in rustc cargo-clippy rustfmt; do
    command -v "$tool" >/dev/null
done
printf '%s\n%s\n%s\n%s\n' "$PATH" "$(command -v rustc)" "$(command -v cargo-clippy)" "$(command -v rustfmt)" > "$HOME/cargo-ran"
"#,
    );
    symlink("rustup", cargo_bin.join("cargo")).unwrap();
    for tool in ["rustc", "cargo-clippy", "rustfmt"] {
        executable(cargo_bin.join(tool), "#!/bin/sh\nexit 0\n");
    }

    let preflight = t.launch(&["--tool", "codex", "--preflight"]);
    assert_eq!(preflight["ok"], true, "{preflight}");
    assert_eq!(preflight["result"]["preflight"], true, "{preflight}");
    assert_eq!(preflight["result"]["gate"], "standard", "{preflight}");
    assert!(!t.ws.exists());

    // Launch workspace without cargo on PATH, then run spine gate under minimal PATH.
    t.env.insert("PATH", launch_path);
    let launched = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert_eq!(launched["ok"], true, "{launched}");

    t.env.insert("PATH", minimal_path);
    t.ok(&t.ws, &["candidate", "freeze"]);
    let gated = t.ok(&t.ws, &["spine", "gate"]);
    assert_eq!(gated["code"], 0, "{gated}");
    let observed = text(t.home.join("cargo-ran"));
    for tool in ["rustc", "cargo-clippy", "rustfmt"] {
        assert!(
            observed.contains(path(&cargo_bin.join(tool))),
            "expected {tool} under {} in:\n{observed}",
            cargo_bin.display()
        );
    }
}

#[test]
fn large_repo_preflight_without_default_repo() {
    let mut t = World::new("custom-large");
    t.kickoff = "Mode: freeform\n\nCheck large repository preflight.";

    // Populate >1 MiB of tracked paths in HEAD and the index without writing 25k files to disk.
    let mut hash = t
        .cmd(&t.repo, "git")
        .args(["hash-object", "-w", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(hash.stdin.take());
    let empty_blob = String::from_utf8(hash.wait_with_output().unwrap().stdout)
        .unwrap()
        .trim()
        .to_owned();
    let mut index_info = String::with_capacity(25_000 * 110);
    for i in 0..25_000 {
        use std::fmt::Write as _;
        writeln!(
            index_info,
            "100644 blob {empty_blob}\td/{:02}/file-{i:05}-012345678901234567890123456789.txt",
            i % 100
        )
        .unwrap();
    }
    let mut update = t
        .cmd(&t.repo, "git")
        .args(["update-index", "--index-info"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    update
        .stdin
        .take()
        .unwrap()
        .write_all(index_info.as_bytes())
        .unwrap();
    let status = update.wait_with_output().unwrap();
    assert!(status.status.success(), "{status:?}");
    let tree = t.git(&t.repo, &["write-tree"]);
    let commit = t.git(&t.repo, &["commit-tree", &tree, "-m", "large tree"]);
    t.git(&t.repo, &["update-ref", "HEAD", &commit]);

    for args in [
        &["ls-tree", "-rz", "--name-only", "HEAD"][..],
        &["ls-files", "-z"],
    ] {
        let out = t.cmd(&t.repo, "git").args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}");
        assert!(
            out.stdout.len() > 1024 * 1024,
            "fixture must exceed 1 MiB for {args:?}, got {}",
            out.stdout.len()
        );
    }

    // Overlay plot matching #255: [target.repository] with no default and [slots] none = true.
    let overlay_plot = t.home.join(".config/slop/overlay/plots/custom");
    put(
        overlay_plot.join("plot.toml"),
        "[plot]\nbase = \"inject\"\n\n[target]\ntasks = \"manual\"\nlight_tier = \"on\"\n\n[target.repository]\ncommit = \"allow\"\nshipping = \"allow\"\n\n[slots]\nnone = true\n",
    );
    put(overlay_plot.join("target.md"), "# Custom plot\n");

    // Wrong input 1: plot shape without a gate declaration names the missing declaration.
    let nogate = t.reply(
        &t.home,
        &[
            "launch",
            path(&t.repo),
            "custom",
            "custom-nogate",
            "--preflight",
        ],
    );
    assert_eq!(nogate["ok"], false, "{nogate}");
    let err = nogate["error"].as_str().unwrap();
    assert!(
        err.contains("Missing standard gate") && err.contains("[plot.custom.gate]"),
        "{err}"
    );
    // An existing workspace keeps its settings until these options refresh them.
    assert!(
        err.contains("--redispatch --repin") && err.contains("--upgrade"),
        "{err}"
    );
    assert_ne!(err, "cannot run command");
    assert!(!t.repo.join(".worktrees/custom-nogate").exists());

    // Declare the standard gate; preflight must now pass for default tool without creating a worktree.
    put(
        t.home.join(".config/slop/spine.toml"),
        "[plot.custom.gate]\ncommand = [\"sh\", \"-c\", \"exit 0\"]\ntimeout_s = 60\n",
    );
    let passed = t.reply(
        &t.home,
        &[
            "launch",
            path(&t.repo),
            "custom",
            "custom-large",
            "--preflight",
        ],
    );
    assert_eq!(passed["ok"], true, "{passed}");
    assert_eq!(passed["result"]["preflight"], true, "{passed}");
    assert_eq!(passed["result"]["gate"], "standard", "{passed}");
    assert!(!t.repo.join(".worktrees/custom-large").exists());

    // Install agy guard settings and prove --tool agy passes both ls-tree and clients::foreign ls-files.
    executable(t.tools.join("agy"), "#!/bin/sh\nexit 0\n");
    let paths = slop_core::api::paths::Paths::new(&t.home).unwrap();
    let digest = slop_core::api::release::Digest::try_from("0".repeat(64)).unwrap();
    let dist = slop_setup::api::workspace_tree(&paths, &digest).unwrap();
    for file in ["agy/settings.json", "codex/config.toml"] {
        put(t.home.join("dist").join(file), text(dist.join(file)));
    }
    let installed_bin = paths.data().join("current/slop");
    fs::set_permissions(&installed_bin, fs::Permissions::from_mode(0o755)).unwrap();
    symlink("../share/slop/current/slop", t.home.join(".local/bin/slop")).unwrap();
    t.ok(&t.home, &["install"]);

    let agy = t.reply(
        &t.home,
        &[
            "launch",
            path(&t.repo),
            "custom",
            "custom-agy",
            "--tool",
            "agy",
            "--preflight",
        ],
    );
    assert_eq!(agy["ok"], true, "{agy}");
    assert_eq!(agy["result"]["preflight"], true, "{agy}");
    assert_eq!(agy["result"]["gate"], "standard", "{agy}");
    assert_eq!(agy["result"]["worker"]["tool"], "agy", "{agy}");
    assert!(!t.repo.join(".worktrees/custom-agy").exists());

    // Wrong input 2: unborn repository without commits names git ls-tree and the path.
    let unborn = t.root.join("unborn");
    private_dir(&unborn);
    t.git(&unborn, &["init", "-b", "main"]);
    let unborn_res = t.reply(
        &t.home,
        &[
            "launch",
            path(&unborn),
            "custom",
            "custom-unborn",
            "--preflight",
        ],
    );
    assert_eq!(unborn_res["ok"], false, "{unborn_res}");
    let err = unborn_res["error"].as_str().unwrap();
    assert!(
        err.contains("git failed (128)")
            && err.contains("git ls-tree")
            && err.contains(path(&unborn)),
        "{err}"
    );
    assert_ne!(err, "cannot run command");
    assert!(!unborn.join(".worktrees/custom-unborn").exists());

    // Wrong input 3: empty PATH without git names git rev-parse, the repo path and the OS error.
    let empty_bin = t.root.join("empty-bin");
    private_dir(&empty_bin);
    t.env.insert("PATH", path(&empty_bin).into());
    let nogit = t.reply(
        &t.home,
        &[
            "launch",
            path(&t.repo),
            "custom",
            "custom-nogit",
            "--preflight",
        ],
    );
    assert_eq!(nogit["ok"], false, "{nogit}");
    let err = nogit["error"].as_str().unwrap();
    assert!(
        err.starts_with(&format!("cannot run git rev-parse in {}:", path(&t.repo))),
        "{err}"
    );
    assert_ne!(err, "cannot run command");
    assert!(!t.repo.join(".worktrees/custom-nogit").exists());
}

#[test]
fn delivery_refuses_launcher_text_in_any_commit() {
    let name = "slopmeister-history";
    let mut t = World::new(name);
    t.kickoff = "Mode: spine\n\nCheck it.";
    t.env.insert("TEST_TOOL", "codex".into());
    let (ws, repo) = (&t.ws, &t.repo);
    let remote = t.origin(repo);
    put(
        t.home.join(".config/slop/spine.toml"),
        "[plot.slopmeister.gate]\ncommand=[\"test\",\"-s\",\"change\"]\ntimeout_s=10\n",
    );
    let reply = t.launch(&["--tool", "codex", "--model", "fixture-model"]);
    assert_eq!(reply["ok"], true, "{reply}");
    let push = ["deliver", "--push-only"];
    freeze(&t, ws, "one");
    t.ok(ws, &["spine", "gate"]);
    assert_eq!(t.ok(ws, &push)["pushed"], true);
    let before = t.git(&remote, &["rev-parse", name]);
    t.git(ws, &["add", "-f", "AGENTS.md"]);
    t.git(ws, &["commit", "-qm", "Add rules"]);
    let named = format!(
        "changed in {} (AGENTS.md)",
        t.git(ws, &["rev-parse", "HEAD"])
    );
    t.error(ws, &push, &named);
    t.git(ws, &["rm", "-q", "--cached", "AGENTS.md"]);
    t.git(ws, &["commit", "-qm", "Remove rules"]);
    freeze(&t, ws, "two");
    t.ok(ws, &["spine", "gate"]);
    t.error(ws, &push, &named);
    assert_eq!(t.git(&remote, &["rev-parse", name]), before);
}
