use std::fs;
use std::process::Command;

const XTASK: &str = env!("CARGO_BIN_EXE_xtask");

#[test]
fn mutation_requires_a_real_selection_and_successful_baseline_and_tests() {
    let lab = tempfile::tempdir().unwrap();
    let tool = lab.path().join("cargo-mutants");
    slop_testkit::api::write_program(
        &tool,
        r#"#!/bin/sh
echo "$@" >> "$TRACE"
case "$*" in
  *--version*) echo 'cargo-mutants 27.1.0';;
  *--list*) if [ "$MODE" != empty ]; then echo mutant; fi;;
  *)
    [ "$SLOP_BUILD_COMMIT" = 1234567 ] || exit 91
    [ "$MODE" != baseline ] || exit 4
    [ "$MODE" != missed ] || exit 2
    while [ "$1" != --output ]; do shift || exit 90; done
    /bin/mkdir "$2/mutants.out" || exit 90
    echo '{"total_mutants":1,"caught":1}' > "$2/mutants.out/outcomes.json"
    ;;
esac
"#,
        0o700,
    );
    slop_testkit::api::write_program(
        &lab.path().join("git"),
        "#!/bin/sh\n[ \"$*\" = 'rev-parse HEAD' ] && echo 1234567\n",
        0o700,
    );
    for mode in ["invalid", "empty", "baseline", "missed", "caught"] {
        let log = lab.path().join(mode);
        let file = if mode == "invalid" {
            "crates/*/src/lib.rs"
        } else {
            "crates/slop-tools/src/ci/mod.rs"
        };
        let out = Command::new(XTASK)
            .env_clear()
            .env("PATH", lab.path())
            .env("TRACE", &log)
            .env("MODE", mode)
            .args(["mutate", "--file", file, "--re", "replace text"])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), mode == "caught", "{out:?}");
        if mode == "invalid" {
            assert!(!log.exists());
            continue;
        }
        let calls = fs::read_to_string(log).unwrap();
        assert!(calls.contains("--list"));
        assert!(calls.contains("--gitignore=true"));
        assert_eq!(
            calls.contains("--cargo-arg=--package=slop"),
            mode != "empty"
        );
        assert_eq!(calls.contains("--output"), mode != "empty");
        assert!(
            calls
                .lines()
                .filter(|l| !l.contains("--version"))
                .all(|l| l.contains(file) && l.contains("--re replace text"))
        );
        if mode == "baseline" || mode == "missed" {
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(if mode == "baseline" {
                    "exit status: 4"
                } else {
                    "exit status: 2"
                })
            );
        }
    }
}

#[test]
fn guest_names_cannot_be_options_or_paths() {
    for name in ["-all", "../guest", "a/b", "a b", &"g".repeat(65)] {
        let out = Command::new(XTASK)
            .args(["vm-gh-login", name])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("invalid Tart machine name"));
    }
}
