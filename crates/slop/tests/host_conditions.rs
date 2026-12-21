mod session_common;

use serde_json::{Value, json};
use session_common::{private_dir, release, write_file};
use slop_core::api::{paths::Paths, release::Digest, state};
use slop_spine::{lock::pin, profile::Resolved};
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const SLOP: &str = env!("CARGO_BIN_EXE_slop");
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const PLOT: &str = include_str!("../../../assets/plots/slopmeister/plot.toml");

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}
fn put(p: impl AsRef<Path>, data: impl AsRef<[u8]>) {
    write_file(p.as_ref(), data, 0o600);
}
fn script(p: impl AsRef<Path>, data: impl AsRef<[u8]>) {
    write_file(p.as_ref(), data, 0o700);
}
fn xfail(issue: u32, observed_bug: bool, detail: impl std::fmt::Display) -> ! {
    if observed_bug {
        panic!("expected #{issue} fix: {detail}");
    }
    panic!("unexpected failure (not #{issue}): {detail}");
}
fn random_hex(n: usize) -> String {
    let mut bytes = vec![0u8; n];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .unwrap();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn assert_private_dir(dir: &Path, uid: u32) {
    let m = dir.symlink_metadata().unwrap();
    assert!(
        m.is_dir()
            && m.uid() == uid
            && m.mode() & 0o777 == 0o700
            && dir.canonicalize().ok().as_deref() == Some(dir),
        "unsafe browser dir: {dir:?}"
    );
}

struct RemoveOwnedDir(PathBuf, u32);
impl Drop for RemoveOwnedDir {
    fn drop(&mut self) {
        let Some(parent) = self.0.parent() else {
            return;
        };
        let parent_ok = parent
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && m.uid() == self.1 && m.mode() & 0o777 == 0o700)
            && parent.canonicalize().ok().as_deref() == Some(parent);
        if parent_ok
            && let Ok(m) = self.0.symlink_metadata()
            && m.is_dir()
            && m.uid() == self.1
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

struct RestoreWritable(PathBuf);
impl Drop for RestoreWritable {
    fn drop(&mut self) {
        if self.0.symlink_metadata().is_ok() {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }
}

struct HostWorld {
    _sandbox: slop_testkit::api::Sandbox,
    root: PathBuf,
    home: PathBuf,
    tools: PathBuf,
    repo: PathBuf,
    ws: PathBuf,
    state: PathBuf,
    env: BTreeMap<&'static str, String>,
}

impl HostWorld {
    fn new(name: &str) -> Self {
        let sandbox = slop_testkit::api::Sandbox::new(Path::new("/usr/bin/false")).unwrap();
        let root = sandbox.home().canonicalize().unwrap();
        let (home, tools, repo, state) = (
            root.join("home"),
            root.join("tools"),
            root.join("repo"),
            root.join("state"),
        );
        let ws = repo.join(".worktrees").join(name);
        for dir in ["vault", "codex", "state"] {
            private_dir(&root.join(dir));
        }
        script(home.join(".local/bin/codex"), "#!/bin/sh\nexit 0\n");
        for (bin, body) in [
            ("orca", "#!/bin/sh\nexec node \"$TEST_ORCA\" \"$@\"\n"),
            (
                "lsof",
                "#!/bin/sh\nif test -f \"$PLOT_SESSION_STATE_DIR/live\"; then\nprintf 'p%s\\nc%s\\nn%s\\n' \"$TEST_PID\" \"${TEST_TOOL:-codex}\" \"$TEST_WS\"\nfi\nexit 0\n",
            ),
        ] {
            script(tools.join(bin), body);
        }
        let path = std::env::join_paths(
            [home.join(".local/bin"), tools.clone()]
                .into_iter()
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap()
        .into_string()
        .unwrap();
        let env = BTreeMap::from([
            ("HOME", s(&home).into()),
            ("PATH", path),
            ("TEST_WS", s(&ws).into()),
            ("PLOT_SESSION_STATE_DIR", s(&state).into()),
            ("CODEX_HOME", s(&root.join("codex")).into()),
            ("PLOT_SESSION_ORCA", s(&tools.join("orca")).into()),
            ("SLOPMEISTER_VAULT", s(&root.join("vault")).into()),
            (
                "TEST_ORCA",
                s(&Path::new(ROOT).join("fixtures/session/launch.cjs")).into(),
            ),
            ("XDG_STATE_HOME", s(&root.join("xdg")).into()),
            ("TEST_PID", std::process::id().to_string()),
            ("TEST_SLOP", SLOP.into()),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ("LANG", "C".into()),
        ]);
        put(
            home.join(".gitconfig"),
            "[user]\nname=Test\nemail=test@example.test\n",
        );
        release(&home, b"#!/bin/sh\nexec \"$TEST_SLOP\" \"$@\"\n", true);
        let t = Self {
            _sandbox: sandbox,
            root,
            home,
            tools,
            repo,
            ws,
            state,
            env,
        };
        private_dir(&t.repo);
        t.git(&t.repo, &["init", "-b", "main"]);
        t.git(&t.repo, &["commit", "--allow-empty", "-m", "init"]);
        t
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .env_clear()
            .envs(&self.env)
            .current_dir(cwd)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn reply(&self, cwd: &Path, args: &[&str]) -> Value {
        let mut child = Command::new(SLOP)
            .env_clear()
            .envs(&self.env)
            .current_dir(cwd)
            .arg("--json")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"Mode: freeform\n\nCheck host condition.\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let v: Value =
            serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{args:?}: {out:?}"));
        assert_eq!(v["ok"], out.status.success(), "{args:?}: {v}");
        v
    }

    fn preflight(&self, plot: &str, name: &str) -> Value {
        let args = [
            "launch",
            s(&self.repo),
            plot,
            name,
            "--tool",
            "codex",
            "--preflight",
        ];
        self.reply(&self.home, &args)
    }
}

// Case 1 (#240/#247): short PATH without user tool folders still finds ~/.cargo/bin/cargo.
#[test]
fn short_path_finds_cargo_in_user_bin() {
    let mut t = HostWorld::new("slopmeister-short-path");
    let git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git on host PATH");
    let sys = t.root.join("sys");
    private_dir(&sys);
    symlink(git, sys.join("git")).unwrap();
    t.env.insert("PATH", s(&sys).into());

    let missing = t.preflight("slopmeister", "slopmeister-short-path");
    let err = missing["error"].as_str().unwrap_or_default();
    let cargo_bin = t.home.join(".cargo/bin");
    assert_eq!(missing["ok"], false, "{missing}");
    assert!(
        err.contains("Missing standard gate programs on this host: cargo")
            && err.contains("Searched:")
            && err.contains(s(&cargo_bin))
            && !t.ws.exists(),
        "{missing}"
    );
    script(cargo_bin.join("cargo"), "#!/bin/sh\nexit 0\n");
    let ready = t.preflight("slopmeister", "slopmeister-short-path");
    assert_eq!(ready["ok"], true, "{ready}");
    assert_eq!(ready["result"]["gate"], "standard", "{ready}");
    assert!(!t.ws.exists());
}

// Case 2 (#258): shared umask 0002 leaves a 0o664 keeper config that browser start must repair.
#[test]
#[should_panic(expected = "expected #258 fix")]
fn shared_umask_0002_repairs_keeper_config() {
    let t = HostWorld::new("slopmeister-umask");
    let uid = fs::metadata(&t.root).unwrap().uid();
    let base = Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!("sm-browser-{uid}"));
    match fs::DirBuilder::new().mode(0o700).create(&base) {
        Ok(()) => (),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
        Err(e) => panic!("create {base:?}: {e}"),
    }
    assert_private_dir(&base, uid);
    let profile = format!("qa-host-{}", random_hex(6));
    let profile_dir = base.join(&profile);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&profile_dir)
        .unwrap();
    let _cleanup = RemoveOwnedDir(profile_dir.clone(), uid);
    let (keeper, pw) = (
        profile_dir.join("keeper"),
        profile_dir.join("keeper/.playwright"),
    );
    for dir in [&keeper, &pw] {
        fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
    }
    for dir in [&profile_dir, &keeper, &pw] {
        assert_private_dir(dir, uid);
    }
    let config = pw.join("cli.config.json");
    put(&config, "{}");

    script(t.tools.join("tmutil"), "#!/bin/sh\nexit 0\n");
    let path = std::env::join_paths(
        std::iter::once(t.tools.clone())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let start_browser = || -> Value {
        let out = Command::new(SLOP)
            .env_clear()
            .current_dir(&t.repo)
            .env("HOME", &t.home)
            .env("XDG_DATA_HOME", t.root.join("xdg-data"))
            .env("TMPDIR", t.root.join("tmp"))
            .env("SLOPMEISTER_SESSION_WORKSPACE", &t.repo)
            .env("PATH", &path)
            .args([
                "browser",
                "start",
                "--profile",
                &profile,
                "https://example.test/",
            ])
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"))
    };
    let control = start_browser();
    assert_eq!(
        control["reason"], "BROWSER_PREREQUISITE: run task browser:install",
        "0600 control failed before keeper check: {control}"
    );
    fs::set_permissions(&config, fs::Permissions::from_mode(0o664)).unwrap();
    let reply = start_browser();
    let mode = config.symlink_metadata().unwrap().mode() & 0o777;
    if reply["reason"] == "BROWSER_PREREQUISITE: run task browser:install" && mode == 0o600 {
        return;
    }
    xfail(
        258,
        reply["reason"] == "BROWSER_STATE_REFUSED" && mode == 0o664,
        format!("mode={mode:#o} reply={reply}"),
    );
}

// Case 3 (#241/#288): linked ~/.slopmeister/checkout confirms an agy launch with a claim,
// and an agy worker closes its own claim (including a pre-existing pending claim) with strict caller checks.
#[test]
fn linked_checkout_confirms_agy_launch() {
    let mut t = HostWorld::new("slopmeister-linked-agy");
    t.git(
        &t.repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/demo.git",
        ],
    );
    let real = t.root.join("real-checkout");
    private_dir(&real);
    private_dir(&t.home.join(".slopmeister"));
    symlink(&real, t.home.join(".slopmeister/checkout")).unwrap();

    let paths = Paths::new(&t.home).unwrap();
    let dist = slop_setup::api::workspace_tree(&paths, &Digest::try_from("0".repeat(64)).unwrap())
        .unwrap();
    for file in ["agy/settings.json", "codex/config.toml"] {
        put(
            t.home.join("dist").join(file),
            fs::read(dist.join(file)).unwrap(),
        );
    }
    fs::set_permissions(
        paths.data().join("current/slop"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    symlink("../share/slop/current/slop", t.home.join(".local/bin/slop")).unwrap();
    assert_eq!(t.reply(&t.home, &["install"])["ok"], true);

    t.env.remove("PLOT_SESSION_STATE_DIR");
    t.env.insert("TEST_TOOL", "agy".into());
    let export = "export PLOT_SESSION_STATE_DIR=\"$HOME/.slopmeister/checkout/tmp/plot-session\"\nmkdir -p \"$PLOT_SESSION_STATE_DIR\"\n";
    let gh = concat!(
        "cd \"$PLOT_SESSION_STATE_DIR\"\n",
        "labels='[{\"name\":\"agent:claimed\"}]'\n",
        "case \"$5 $6\" in\n",
        "'GET repos/example/demo/issues/17')\n",
        "  state=open; test -f closed && state=closed\n",
        "  test -f claimed || labels='[]'\n",
        "  printf '{\"number\":17,\"state\":\"%s\",\"labels\":%s}\\n' \"$state\" \"$labels\" ;;\n",
        "'GET repos/example/demo/labels?per_page=100&page=1') echo \"$labels\" ;;\n",
        "'POST repos/example/demo/issues/17/labels')\n",
        "  echo claimed > claimed; echo \"$labels\" ;;\n",
        "'PATCH repos/example/demo/issues/17')\n",
        "  echo closed > closed; echo '{\"number\":17,\"state\":\"closed\",\"labels\":[]}' ;;\n",
        "'DELETE repos/example/demo/issues/17/labels/agent%3Aclaimed')\n",
        "  rm -f claimed; echo '[]' ;;\n",
        "*) exit 12 ;;\n",
        "esac\n",
    );
    for (bin, body) in [
        ("orca", "exec node \"$TEST_ORCA\" \"$@\"\n"),
        (
            "lsof",
            "if test -f \"$PLOT_SESSION_STATE_DIR/live\"; then\nprintf 'p%s\\ncagy\\nn%s\\n' \"$TEST_PID\" \"$TEST_WS\"\nfi\nexit 0\n",
        ),
        ("gh", gh),
        (
            "agy",
            "node -e 'const fs=require(\"node:fs\"),path=require(\"node:path\"),{pathToFileURL}=require(\"node:url\"),ws=process.cwd(),base=process.env.PLOT_SESSION_STATE_DIR,id=\"00000000-0000-4000-8000-000000000002\",text=fs.readFileSync(base+\"/\"+path.basename(ws)+\".md\",\"utf8\").trimEnd(),store=process.env.HOME+\"/.gemini/antigravity-cli\",db=new (require(\"node:sqlite\").DatabaseSync)(store+\"/conversation_summaries.db\");db.exec(\"create table if not exists conversation_summaries(conversation_id,workspace_uris,last_modified_time)\");db.prepare(\"insert into conversation_summaries values(?,?,CURRENT_TIMESTAMP)\").run(id,JSON.stringify([pathToFileURL(ws).href]));db.close();const logs=store+\"/brain/\"+id+\"/.system_generated/logs/\";fs.mkdirSync(logs,{recursive:true});const u={type:\"USER_INPUT\",created_at:new Date().toISOString(),content:\"<USER_REQUEST>\\n\"+text+\"\\n</USER_REQUEST>\"},m={type:\"PLANNER_RESPONSE\",model:\"fixture/model\"};for(const f of [\"transcript.jsonl\",\"transcript_full.jsonl\"]) fs.writeFileSync(logs+f,JSON.stringify(u)+\"\\n\"+JSON.stringify(m)+\"\\n\")'\n",
        ),
    ] {
        script(
            t.tools.join(bin),
            format!("#!/bin/sh\nset -eu\n{export}{body}"),
        );
    }
    let args = [
        "launch",
        s(&t.repo),
        "slopmeister",
        "slopmeister-linked-agy",
        "--tool",
        "agy",
        "--model",
        "fixture/model",
        "--issue-id",
        "17",
        "--confirm-timeout",
        "3",
    ];
    let reply = t.reply(&t.home, &args);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["result"]["confirmed"], true, "{reply}");
    let real_records = real.join("tmp/plot-session");
    let expected_evidence = real_records.join("slopmeister-linked-agy.agy.jsonl");
    assert_eq!(reply["result"]["evidence"], json!(expected_evidence));

    let issue_path = t
        .repo
        .join(".git/worktrees/slopmeister-linked-agy/slopmeister-config/issue.json");
    let receipt: Value = state::load(&issue_path).unwrap();
    assert_eq!(receipt["phase"], "claimed", "{receipt}");
    assert_eq!(receipt["delivery"]["tool"], "agy");
    assert_eq!(receipt["delivery"]["evidence"], json!(expected_evidence));
    assert!(real_records.join("claimed").exists());

    // An unverified occupant (different PID) is refused with the same strict check as Codex.
    let saved_pid = t.env.get("TEST_PID").unwrap().clone();
    t.env.insert("TEST_PID", "1".into());
    let wrong = t.reply(&t.ws, &["claims", "close", "--workspace", s(&t.ws)]);
    assert_eq!(wrong["ok"], false, "{wrong}");
    assert_eq!(
        wrong["error"], "unverified occupant: occupant mismatch",
        "{wrong}"
    );
    t.env.insert("TEST_PID", saved_pid.clone());

    // A symlinked evidence file is still refused during claim close.
    let backup = real_records.join("backup.jsonl");
    fs::rename(&expected_evidence, &backup).unwrap();
    symlink(&backup, &expected_evidence).unwrap();
    let linked = t.reply(&t.ws, &["claims", "close", "--workspace", s(&t.ws)]);
    assert_eq!(linked["ok"], false, "{linked}");
    assert_eq!(
        linked["error"], "unsafe delivery evidence: link chain",
        "{linked}"
    );
    fs::remove_file(&expected_evidence).unwrap();
    fs::rename(&backup, &expected_evidence).unwrap();

    // The live owning agy worker closes its own claimed issue while running.
    let closed = t.reply(&t.ws, &["claims", "close", "--workspace", s(&t.ws)]);
    assert_eq!(closed["ok"], true, "{closed}");
    assert_eq!(closed["result"]["phase"], "closed", "{closed}");
    assert!(real_records.join("closed").exists());
    assert!(!real_records.join("claimed").exists());

    // A pre-existing pending agy claim without delivery still refuses unverified callers,
    // and succeeds when the verified calling worker (bound terminal + ppid + confirmed identity) closes it.
    let mut pending = receipt.clone();
    pending["phase"] = "pending".into();
    pending.as_object_mut().unwrap().remove("delivery");
    pending.as_object_mut().unwrap().remove("claim_attempted");
    state::save(&issue_path, &pending).unwrap();
    fs::remove_file(real_records.join("closed")).unwrap();

    // Without ORCA_TERMINAL_HANDLE, caller is unverified.
    let unverified = t.reply(&t.ws, &["claims", "close", "--workspace", s(&t.ws)]);
    assert_eq!(unverified["ok"], false, "{unverified}");
    assert_eq!(
        unverified["error"], "unverified occupant: caller not bound",
        "{unverified}"
    );

    // With the bound terminal handle matching .orca and calling worker ppid, a linked evidence file is still refused.
    let handle = fs::read_to_string(real_records.join("slopmeister-linked-agy.orca"))
        .unwrap()
        .trim()
        .to_owned();
    t.env.insert("ORCA_TERMINAL_HANDLE", handle);
    fs::rename(&expected_evidence, &backup).unwrap();
    symlink(&backup, &expected_evidence).unwrap();
    let pending_linked = t.reply(&t.ws, &["claims", "close", "--workspace", s(&t.ws)]);
    assert_eq!(pending_linked["ok"], false, "{pending_linked}");
    assert_eq!(
        pending_linked["error"], "unsafe delivery evidence: link chain",
        "{pending_linked}"
    );
    fs::remove_file(&expected_evidence).unwrap();
    fs::rename(&backup, &expected_evidence).unwrap();

    // With canonical evidence, close succeeds on an open issue.
    let pending_closed = t.reply(&t.ws, &["claims", "close", "--workspace", s(&t.ws)]);
    assert_eq!(pending_closed["ok"], true, "{pending_closed}");
    assert_eq!(
        pending_closed["result"]["phase"], "closed",
        "{pending_closed}"
    );
    assert!(real_records.join("closed").exists());
    let after: Value = state::load(&issue_path).unwrap();
    assert_eq!(after["phase"], "closed");
    assert_eq!(after["delivery"]["tool"], "agy");
    assert_eq!(after["delivery"]["evidence"], json!(expected_evidence));

    // Pending recovery also succeeds when the PR merge already closed the GitHub issue.
    state::save(&issue_path, &pending).unwrap();
    let pending_already_closed = t.reply(&t.ws, &["claims", "close", "--workspace", s(&t.ws)]);
    assert_eq!(
        pending_already_closed["ok"], true,
        "{pending_already_closed}"
    );
    assert_eq!(
        pending_already_closed["result"]["phase"], "closed",
        "{pending_already_closed}"
    );
}

// Case 4 (#254/#265): stray file in .worktrees is skipped by slot scan.
#[test]
fn stray_file_in_worktrees_does_not_break_slot_scan() {
    let t = HostWorld::new("slopmeister-stray");
    put(t.repo.join(".worktrees/stray.txt"), "stray\n");
    let reply = t.reply(&t.home, &["slot", "status", s(&t.repo)]);
    assert_eq!(reply["ok"], true, "{reply}");
}

// Case 5: plot without a gate refuses shipping=allow with guidance and allows shipping=deny.
#[test]
fn plot_without_gate_refuses_shipping_and_allows_non_shipping() {
    let t = HostWorld::new("nogate-check");
    let overlay = t.home.join(".config/slop/overlay/plots/nogate");
    put(overlay.join("plot.toml"), PLOT);
    for entry in Path::new(ROOT)
        .join("assets/plots/slopmeister")
        .read_dir()
        .unwrap()
    {
        let entry = entry.unwrap();
        if entry.file_name() != "plot.toml" {
            put(
                overlay.join(entry.file_name()),
                fs::read(entry.path()).unwrap(),
            );
        }
    }
    let refused = t.preflight("nogate", "nogate-check");
    let err = refused["error"].as_str().unwrap_or_default();
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(
        err.contains("Missing standard gate")
            && err.contains("[plot.nogate.gate]")
            && err.contains("spine.toml")
            && !t.repo.join(".worktrees/nogate-check").exists(),
        "{refused}"
    );
    let allowed = t.preflight("example-notes", "example-notes-check");
    assert_eq!(allowed["ok"], true, "{allowed}");
    assert!(allowed["result"]["gate"].is_null(), "{allowed}");
}

// Case 6 (#255/#270): no launcher error is only bare "cannot run command"; names failing command.
#[test]
fn launch_failure_never_reports_bare_cannot_run_command() {
    let mut t = HostWorld::new("slopmeister-no-git");
    t.env.insert("PATH", String::new());
    let reply = t.preflight("slopmeister", "slopmeister-no-git");
    let err = reply["error"].as_str().unwrap_or_default();
    assert_eq!(reply["ok"], false, "{reply}");
    assert_ne!(err, "cannot run command", "{reply}");
    assert!(err.contains("git"), "{reply}");
}

// Case 7 (#237): detached HEAD and read-only files in workspace remove.
#[test]
fn workspace_remove_handles_detached_head_and_readonly_files() {
    let name = "slopmeister-remove-host";
    let mut t = HostWorld::new(name);
    t.env.insert("TEST_TOOL", "codex".into());
    let args = [
        "launch",
        s(&t.repo),
        "slopmeister",
        name,
        "--tool",
        "codex",
        "--model",
        "fixture-model",
        "--confirm-timeout",
        "3",
    ];
    assert_eq!(t.reply(&t.home, &args)["ok"], true);
    fs::remove_file(t.state.join("live")).unwrap();

    let meta = t.repo.join(".git/worktrees").join(name);
    t.git(&t.ws, &["checkout", "--quiet", "--detach", "HEAD"]);
    let detached = t.reply(&t.home, &["workspace", "remove", s(&t.ws)]);
    let d_err = detached["error"].as_str().unwrap_or_default();
    assert_eq!(detached["ok"], false, "{detached}");
    assert!(
        !d_err.contains("git failed (128)")
            && d_err.contains(name)
            && d_err.contains(&format!("switch {name}"))
            && meta.exists()
            && t.ws.exists(),
        "{detached}"
    );

    t.git(&t.ws, &["checkout", "--quiet", name]);
    let ro = t.ws.join(".claude/.cc-writes/ro");
    let delivered = ro.join("delivered");
    write_file(&delivered, "x", 0o444);
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
    let _restore = RestoreWritable(ro);
    let readonly = t.reply(&t.home, &["workspace", "remove", s(&t.ws)]);
    assert_eq!(readonly["ok"], true, "{readonly}");
    assert!(!t.ws.exists() && !meta.exists(), "{readonly}");
}

// Case 8 (#236): review evidence must keep braces, URLs and commit hashes readable while masking secrets.
#[test]
#[should_panic(expected = "expected #236 fix")]
fn review_evidence_keeps_code_braces_urls_and_commit_hashes() {
    let t = HostWorld::new("demo");
    put(t.repo.join(".gitignore"), "*-NOTES.md\n");
    t.git(&t.repo, &["add", ".gitignore"]);
    t.git(&t.repo, &["commit", "-qm", "ignore notes"]);
    let cfg = t.repo.join(".git/slopmeister-config");
    private_dir(&cfg);

    let rel = release(
        &t.home,
        br#"#!/bin/sh
test "$1 $2 $3 $4" = "--json workspace check --verify-only"
printf '{"v":1,"exit_code":0,"ok":true,"result":{"worktree":"%s","task":"demo","verified":true}}' "$5"
"#,
        false,
    );
    put(
        t.home.join(".config/slop/spine.toml"),
        "[plot.code]\nprofile='default'\ngate={command=['true'],timeout_s=10}\n[profile.default.support]\ntool='codex'\n",
    );
    let resolved: Resolved = serde_json::from_value(
        t.reply(
            &t.home,
            &["spine", "resolve", "--plot", "code", "--tool", "codex"],
        )["result"]
            .clone(),
    )
    .unwrap();
    state::save(
        &cfg.join("state.json"),
        &json!({
            "worktree": t.repo, "task": "demo", "environment": "local", "run": "worker",
            "release": rel, "spine_digest": pin(&cfg, &resolved).unwrap(),
            "commit": "allow", "shipping": "allow", "roots": ["AGENTS.md"],
            "baseline": t.git(&t.repo, &["rev-parse", "HEAD"]),
            "ship_target": {"branch": "main", "remote": ""}
        }),
    )
    .unwrap();
    put(
        t.repo.join("demo-NOTES.md"),
        "# Demo\n\n## Plan\nShip host checks.\n",
    );

    let (brace, url, commit) = (
        "if ok { return }",
        "See https://example.test/pull/1",
        "Commit 5edff01d9564a32304be600219e435fa2350ba9d",
    );
    let payload = json!({"passed": true, "findings": [
        {"title": brace}, {"title": url}, {"title": commit},
        {"title": "api_key=sk-secret-value-12345"}
    ]});
    script(
        t.home.join(".local/bin/codex"),
        format!(
            "#!/bin/sh\ncat >/dev/null\nprintf 'OpenAI Codex v0.177.1\\n--------\\nworkdir: .\\nmodel: gpt-6.2-sol\\nreasoning effort: high\\n--------\\n' >&2\nprintf '%s\\n' '{}'\n",
            payload.to_string().replace('\'', "'\\''")
        ),
    );
    let reply = t.reply(
        &t.repo,
        &["review", "run", "--mode", "plan", "--prompt", "Check plan"],
    );
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(
        !reply.to_string().contains("sk-secret-value-12345"),
        "secret leaked: {reply}"
    );
    let titles: Vec<&str> = reply["result"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["title"].as_str())
        .collect();
    if reply["result"]["reviewer_passed"] == true
        && titles.len() == 4
        && titles[0].contains(brace)
        && titles[1].contains(url)
        && titles[2].contains(commit)
        && titles[3].contains("[REDACTED]")
    {
        return;
    }
    xfail(
        236,
        reply["result"]["reviewer_passed"] == true
            && titles == ["[REDACTED]", "[REDACTED]", "[REDACTED]", "[REDACTED]"],
        reply,
    );
}
