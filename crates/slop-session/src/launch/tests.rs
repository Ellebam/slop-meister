use super::*;
use serde_json::{Value, json};
use slop_core::api::{paths::Paths, release::Digest, state};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn reuse_checks_client_options_against_the_restored_tool() {
    let options = |native: &[&str], extra: &[&str]| {
        let mut flags = BTreeMap::from([("redispatch".into(), vec![])]);
        for key in extra {
            flags.insert(
                (*key).into(),
                vec!["00000000-0000-4000-8000-000000000001".into()],
            );
        }
        Options {
            repo: None,
            plot: "slopmeister".into(),
            name: "slopmeister-test".into(),
            slot: false,
            flags,
            native: native.iter().map(|s| (*s).into()).collect(),
        }
    };
    let codex_option = options(&["--no-alt-screen"], &[]);
    // Before restore the saved tool is unknown, so Codex options wait for it.
    codex_option.validate().unwrap();
    let restored = recovery::restore(&codex_option, Some(&json!({"tool":"codex"}))).unwrap();
    assert_eq!(restored.tool(), "codex");
    // A workspace without a saved tool needs an explicit --tool, never the default.
    let error = recovery::restore(&options(&[], &[]), Some(&json!({}))).err();
    assert_eq!(
        error.as_deref(),
        Some("workspace has no saved tool, pass --tool")
    );
    let mut explicit = codex_option.clone();
    explicit.flags.insert("tool".into(), vec!["codex".into()]);
    let restored = recovery::restore(&explicit, Some(&json!({}))).unwrap();
    assert_eq!(restored.tool(), "codex");
    let resume = options(&[], &["resume"]);
    resume.validate().unwrap();
    assert!(recovery::restore(&resume, Some(&json!({"tool":"codex"}))).is_err());
    recovery::restore(&resume, Some(&json!({"tool":"claude"}))).unwrap();
}

#[test]
fn launch_preflight_and_installed_replay() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let home = temp.path().canonicalize().unwrap();
    let paths = Paths::new(&home).unwrap();
    let digest = Digest::try_from(crate::workspace::hash(b"pinned")).unwrap();
    let exe = paths.release(&digest);
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, "pinned").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    symlink(
        exe.parent().unwrap().strip_prefix(paths.data()).unwrap(),
        paths.data().join("current"),
    )
    .unwrap();
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    for tool in ["codex", "claude"] {
        symlink("/usr/bin/true", bin.join(tool)).unwrap();
    }
    let ws = home.join(".slop/sessions/slopmeister-test");
    let test = std::env::current_exe().unwrap();
    let run = |mode: &str, orca: &str| {
        let mut child = Command::new(&test)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env(
                "PLOT_DECLARATIONS",
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/plots"),
            )
            .env("PLOT_SESSION_ORCA", orca)
            .env("SESSION_CASE", mode)
            .args(["--exact", "launch::tests::inside_guest", "--nocapture"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"Mode: freeform\n\nCheck it.\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let config = home.join(".config/slopmeister");
    fs::create_dir_all(&config).unwrap();
    let file = config.join("models.toml");
    fs::write(
        &file,
        "[pause.claude]\nreason='weekly limit'\nuntil=2099-01-01T12:00:00+01:00",
    )
    .unwrap();
    run("paused", "/nonexistent-fixture");
    assert!(!ws.exists());
    fs::write(
        file,
        "[pause.codex]\nreason='quota'\nuntil=2099-01-01T00:00:00Z",
    )
    .unwrap();
    run("preflight", "/nonexistent-fixture");
    assert!(!ws.exists());
    // Unreachable Orca must refuse before creating the workspace.
    run("orca-down", "/nonexistent-fixture");
    assert!(!ws.exists());
    // A mock Orca that passes pre-write reachability and fails terminal create writes state and reports retry.
    let mock_orca = bin.join("mock-orca");
    fs::write(
        &mock_orca,
        r#"#!/bin/sh
case "$1 $2" in
  "repo list") echo '{"ok":true,"result":{"repos":[]}}' ;;
  "repo add") echo '{"ok":true,"result":{}}' ;;
  "terminal list") echo '{"ok":true,"result":{"truncated":false,"terminals":[]}}' ;;
  "terminal create") echo '{"ok":false,"error":{"code":"execution_failed"}}'; exit 1 ;;
  *) echo '{"ok":true,"result":{}}' ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&mock_orca, fs::Permissions::from_mode(0o700)).unwrap();
    symlink("/usr/bin/true", bin.join("lsof")).unwrap();
    run("launch", mock_orca.to_str().unwrap());
    let saved: Value = state::load(&ws.join(".slopmeister-config/state.json")).unwrap();
    assert_eq!(saved["release"], json!(digest));
    assert_eq!(saved["task"], "slopmeister-test");
    assert_eq!(saved["run"], "worker");
    assert_eq!(saved["commit"], "-");
    assert_eq!(saved["tool"], "claude");
    assert_eq!(fs::read(ws.join("slopmeister-test-NOTES.md")).unwrap(), b"");
    run("verify", mock_orca.to_str().unwrap());
    run("resume", mock_orca.to_str().unwrap());
    fs::write(ws.join("AGENTS.md"), "drift").unwrap();
    run("drift", mock_orca.to_str().unwrap());
}

#[test]
fn inside_guest() {
    let Ok(mode) = std::env::var("SESSION_CASE") else {
        return;
    };
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    let ws = home.join(".slop/sessions/slopmeister-test");
    if mode == "resume" {
        let session = "00000000-0000-4000-8000-000000000001";
        let task = "slopmeister-test";
        let file = crate::meter::identity::path(&ws).unwrap();
        pin::ensure(file.parent().unwrap()).unwrap();
        state::save(&file,&json!({"version":1,"state":"confirmed","task":task,"workspace":ws,"tool":"claude","session_id":session})).unwrap();
        assert!(crate::account::check_resume(&ws, session).is_err());
        let marker = file.with_extension("stopped");
        state::save(
            &marker,
            &json!({"version":1,"task":task,"workspace":ws,"session_id":session}),
        )
        .unwrap();
        assert!(crate::account::check_resume(&ws, "wrong").is_err());
        crate::account::check_resume(&ws, session).unwrap();
        assert!(crate::account::delivered(&ws, "wrong").is_err());
        assert!(marker.is_file());
        crate::account::delivered(&ws, session).unwrap();
        assert!(crate::account::check_resume(&ws, session).is_err());
        return;
    }
    if mode == "verify" {
        crate::workspace::verify(&ws).unwrap();
        return;
    }
    if mode == "drift" {
        assert!(
            crate::workspace::verify(&ws)
                .unwrap_err()
                .contains("changed")
        );
        return;
    }
    let mut flags = BTreeMap::from([("directory".into(), vec![])]);
    if matches!(mode.as_str(), "preflight" | "paused") {
        flags.insert("preflight".into(), vec![]);
    }
    let options = Options {
        repo: None,
        plot: "slopmeister".into(),
        name: "slopmeister-test".into(),
        slot: false,
        flags,
        native: vec![],
    };
    let result = execute(
        &options,
        |_, _| {
            Ok(crate::workspace::tests::distribution(
                &std::path::PathBuf::from(std::env::var_os("HOME").unwrap()),
            ))
        },
        None,
        None,
        &mut false,
    );
    if mode == "paused" {
        let error = result.unwrap_err();
        assert!(
            error.contains("claude is paused until 2099-01-01T12:00:00+01:00")
                && error.contains("weekly limit"),
            "{error}"
        );
    } else if mode == "preflight" {
        let result = result.unwrap();
        assert_eq!(result["preflight"], true);
        assert_eq!(result["worker"]["tool"], "claude");
    } else if mode == "orca-down" {
        assert!(result.unwrap_err().contains("Orca"));
    } else {
        let err = result.unwrap_err();
        assert!(
            err.contains("orca terminal create failed (execution_failed)")
                && err.contains("exists:")
                && err.contains("--redispatch"),
            "{err}"
        );
    }
}

#[test]
fn expiry_is_exclusive_and_invalid_entries_block_other_tools() {
    use time::OffsetDateTime;
    let end = OffsetDateTime::from_unix_timestamp(0).unwrap();
    let pause = "[pause.claude]\nreason='quota'\nuntil=1970-01-01T01:00:00+01:00";
    assert!(models::parse(pause, "claude", end).is_ok());
    assert!(models::parse(pause, "claude", end - time::Duration::SECOND).is_err());
    for invalid in [
        format!("{pause}\nextra=1"),
        pause.replace("+01:00", ""),
        pause.replace("quota", " "),
        pause.replace("claude", "unknown"),
    ] {
        assert!(models::parse(&invalid, "codex", end).is_err(), "{invalid}");
    }
}

#[test]
fn native_effort_accepts_every_level_the_launcher_starts() {
    let effort = |tool: &str, native: &[&str]| {
        Options {
            repo: None,
            plot: "slopmeister".into(),
            name: "slopmeister-test".into(),
            slot: false,
            flags: [("tool".into(), vec![tool.into()])].into(),
            native: native.iter().map(|s| (*s).into()).collect(),
        }
        .native_effort()
        .map(|found| found.map(|(_, value)| value))
    };
    for level in ["low", "medium", "high", "xhigh", "max"] {
        assert_eq!(
            effort("claude", &["--effort", level]),
            Ok(Some(level.into()))
        );
    }
    assert!(effort("claude", &["--effort", "bogus"]).is_err());
    assert!(effort("claude", &["--effort", "xhigh", "--effort", "xhigh"]).is_err());
    assert!(effort("codex", &["-c", "model_reasoning_effort=\"max\""]).is_err());
}

#[test]
fn model_override_preserves_explicit_profile_effort() {
    use slop_spine::profile::{Choice, Model, Profile, Resolved, Role};
    use std::collections::BTreeMap as Map;
    use time::OffsetDateTime;

    let make = |model: &str, profile_effort: Option<&str>, worker_effort: &str| {
        let tier = Map::from([
            (
                "default".into(),
                Map::from([
                    (
                        "codex".into(),
                        Model {
                            model: "gpt-6.2-sol".into(),
                            effort: "high".into(),
                        },
                    ),
                    (
                        "claude".into(),
                        Model {
                            model: "claude-opus-5-5".into(),
                            effort: "high".into(),
                        },
                    ),
                ]),
            ),
            (
                "advanced".into(),
                Map::from([(
                    "codex".into(),
                    Model {
                        model: "gpt-6.2-astra".into(),
                        effort: "high".into(),
                    },
                )]),
            ),
            (
                "light".into(),
                Map::from([
                    (
                        "codex".into(),
                        Model {
                            model: "gpt-6.1-terra".into(),
                            effort: "high".into(),
                        },
                    ),
                    (
                        "claude".into(),
                        Model {
                            model: "claude-sonnet-5-5".into(),
                            effort: "high".into(),
                        },
                    ),
                ]),
            ),
        ]);
        let options = Options {
            repo: None,
            plot: "slopmeister".into(),
            name: "slopmeister-test".into(),
            slot: false,
            flags: Map::from([
                ("tool".into(), vec!["codex".into()]),
                ("model".into(), vec![model.into()]),
            ]),
            native: vec![],
        };
        let resolved = Resolved {
            plot: "slopmeister".into(),
            profile: Profile {
                security: "normal".into(),
                stability: "normal".into(),
                performance: "normal".into(),
                speed: "normal".into(),
                handoff: "none".into(),
                worker: Role {
                    tier: Some("kind".into()),
                    effort: profile_effort.map(String::from),
                    ..Role::default()
                },
                support: Role::default(),
                end_reviewer: Role::default(),
                legacy_review: None,
            },
            end_review: "independent".into(),
            levers: Map::new(),
            sources: Map::new(),
            tier,
            cheapest: Map::from([("claude".into(), "claude-haiku-5-5".into())]),
            gate: None,
            mutation: None,
            benchmark: None,
            proposal_dropped: false,
            roles: Map::from([(
                "worker".into(),
                Choice {
                    tool: "codex".into(),
                    model: model.into(),
                    effort: worker_effort.into(),
                    tier: "default".into(),
                },
            )]),
        };
        (options, resolved)
    };

    let empty = models::parse("", "codex", OffsetDateTime::UNIX_EPOCH).unwrap();
    for model in ["gpt-6.2-sol", "gpt-6.1-terra", "custom-codex-alias"] {
        let (options, mut resolved) = make(model, Some("xhigh"), "xhigh");
        empty.select(&options, &mut resolved, false).unwrap();
        let worker = &resolved.roles["worker"];
        assert_eq!(worker.model, model);
        assert_eq!(
            worker.effort, "xhigh",
            "explicit profile effort lost for --model {model}"
        );
    }

    // Without explicit profile effort, --model still adopts the matched override tier effort.
    let overrides = models::parse(
        "[light.codex]\nmodel='fixture-light'\neffort='medium'\nuntil=2099-01-01T00:00:00Z",
        "codex",
        OffsetDateTime::UNIX_EPOCH,
    )
    .unwrap();
    let (options, mut resolved) = make("fixture-light", None, "high");
    overrides.select(&options, &mut resolved, false).unwrap();
    assert_eq!(resolved.roles["worker"].model, "fixture-light");
    assert_eq!(resolved.roles["worker"].tier, "light");
    assert_eq!(resolved.roles["worker"].effort, "medium");

    // Foreign models still fail fit and fall back to the resolved tier pair.
    let (options, mut resolved) = make("claude-sonnet-5-5", Some("xhigh"), "xhigh");
    overrides.select(&options, &mut resolved, false).unwrap();
    assert_eq!(resolved.roles["worker"].model, "fixture-light");
    assert_eq!(resolved.roles["worker"].tier, "light");
    assert_eq!(resolved.roles["worker"].effort, "medium");
}

#[test]
fn repin_validation_native_restore_and_model_selection() {
    use slop_spine::profile::{Choice, Model, Profile, Resolved, Role};
    use std::collections::BTreeMap as Map;
    use time::OffsetDateTime;

    let make_opts = |flags: &[(&str, &[&str])], native: &[&str]| Options {
        repo: None,
        plot: "slopmeister".into(),
        name: "slopmeister-test".into(),
        slot: false,
        flags: flags
            .iter()
            .map(|(k, v)| ((*k).into(), v.iter().map(|s| (*s).into()).collect()))
            .collect(),
        native: native.iter().map(|s| (*s).into()).collect(),
    };

    // --repin requires --redispatch and refuses --resume.
    assert_eq!(
        make_opts(&[("repin", &[])], &[]).validate().unwrap_err(),
        "--repin requires --redispatch"
    );
    assert!(
        make_opts(
            &[
                ("redispatch", &[]),
                ("repin", &[]),
                ("tool", &["claude"]),
                ("resume", &["00000000-0000-4000-8000-000000000001"]),
            ],
            &[]
        )
        .validate()
        .is_err()
    );

    // Without --repin, redispatch refuses --kind and --tier light; with --repin both pass validation.
    assert_eq!(
        make_opts(&[("redispatch", &[]), ("kind", &["routine"])], &[])
            .validate()
            .unwrap_err(),
        "redispatch only supports --tier default <reason>"
    );
    assert_eq!(
        make_opts(
            &[("redispatch", &[]), ("tier", &["light", "small fix"])],
            &[]
        )
        .validate()
        .unwrap_err(),
        "redispatch only supports --tier default <reason>"
    );
    make_opts(
        &[("redispatch", &[]), ("repin", &[]), ("kind", &["routine"])],
        &[],
    )
    .validate()
    .unwrap();
    make_opts(
        &[
            ("redispatch", &[]),
            ("repin", &[]),
            ("tier", &["light", "small fix"]),
        ],
        &[],
    )
    .validate()
    .unwrap();

    // OpenCode refuses --tier and --kind even with --repin.
    assert!(
        make_opts(
            &[
                ("redispatch", &[]),
                ("repin", &[]),
                ("tool", &["opencode"]),
                ("tier", &["default", "why"]),
            ],
            &[]
        )
        .validate()
        .is_err()
    );

    // Switching tools with --repin drops saved native options from the previous tool.
    let prior = json!({"tool": "codex", "native": ["--no-alt-screen"]});
    let switch = make_opts(
        &[("redispatch", &[]), ("repin", &[]), ("tool", &["claude"])],
        &[],
    );
    let restored = recovery::restore(&switch, Some(&prior)).unwrap();
    assert_eq!(restored.tool(), "claude");
    assert!(restored.native.is_empty());

    // Keeping the same tool with --repin preserves saved native options when none are passed.
    let same = make_opts(&[("redispatch", &[]), ("repin", &[])], &[]);
    let restored = recovery::restore(&same, Some(&prior)).unwrap();
    assert_eq!(restored.tool(), "codex");
    assert_eq!(restored.native, vec!["--no-alt-screen"]);

    // On --repin, models::Overrides::select treats the worker as a fresh selection (respects --tier light and overrides).
    let overrides = models::parse(
        "[light.codex]\nmodel='override-light'\neffort='medium'\nuntil=2099-01-01T00:00:00Z",
        "codex",
        OffsetDateTime::UNIX_EPOCH,
    )
    .unwrap();
    let opts = make_opts(
        &[
            ("redispatch", &[]),
            ("repin", &[]),
            ("tool", &["codex"]),
            ("tier", &["light", "small fix"]),
        ],
        &[],
    );
    let mut resolved = Resolved {
        plot: "slopmeister".into(),
        profile: Profile {
            security: "normal".into(),
            stability: "normal".into(),
            performance: "normal".into(),
            speed: "normal".into(),
            handoff: "none".into(),
            worker: Role {
                tier: Some("light".into()),
                ..Role::default()
            },
            support: Role::default(),
            end_reviewer: Role::default(),
            legacy_review: None,
        },
        end_review: "independent".into(),
        levers: Map::new(),
        sources: Map::new(),
        tier: Map::from([
            (
                "default".into(),
                Map::from([(
                    "codex".into(),
                    Model {
                        model: "gpt-6.2-sol".into(),
                        effort: "high".into(),
                    },
                )]),
            ),
            (
                "light".into(),
                Map::from([(
                    "codex".into(),
                    Model {
                        model: "gpt-6.1-terra".into(),
                        effort: "high".into(),
                    },
                )]),
            ),
        ]),
        cheapest: Map::new(),
        gate: None,
        mutation: None,
        benchmark: None,
        proposal_dropped: false,
        roles: Map::from([(
            "worker".into(),
            Choice {
                tool: "codex".into(),
                model: "gpt-6.1-terra".into(),
                effort: "high".into(),
                tier: "light".into(),
            },
        )]),
    };
    let recorded = overrides.select(&opts, &mut resolved, false).unwrap();
    assert!(recorded);
    assert_eq!(resolved.roles["worker"].tier, "light");
    assert_eq!(resolved.roles["worker"].model, "override-light");
    assert_eq!(resolved.roles["worker"].effort, "medium");
}
