use slop_testkit::Sandbox;
use std::env;
use std::fs::{File, read};
use std::path::Path;
use std::process::Command;

#[test]
fn kickoff() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let fixture = root.join("fixtures/kickoff");
    let stdout = read(fixture.join("stdout.txt")).expect("run xtask record kickoff");
    let selected = env::var("SLOP_PARITY_BIN").unwrap_or_else(|_| "both".to_owned());
    assert!(matches!(selected.as_str(), "python" | "slop" | "both"));
    for binary in ["python", "slop"] {
        if selected != "both" && selected != binary {
            continue;
        }
        let sandbox = Sandbox::new(Path::new(env!("CARGO_BIN_EXE_slop-mock"))).unwrap();
        let mut command = if binary == "python" {
            let interpreter = env::split_paths(&env::var_os("PATH").unwrap())
                .map(|dir| dir.join("python3"))
                .find(|path| path.is_absolute() && path.is_file())
                .expect("python3");
            let mut py = sandbox.command(interpreter);
            py.args(["-I", "-B"])
                .arg(root.join("bin/slopmeister"))
                .args(["kickoff", "-"]);
            py
        } else {
            let build = Command::new(env!("CARGO"))
                .current_dir(root)
                .args(["build", "--locked", "-p", "slop", "--message-format=json"])
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{}",
                String::from_utf8_lossy(&build.stderr)
            );
            let exe = std::str::from_utf8(&build.stdout)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
                .find(|row| row["target"]["name"] == "slop" && row["executable"].is_string())
                .expect("Cargo emitted the slop binary");
            let mut rust = sandbox.command(exe["executable"].as_str().unwrap());
            rust.args(["kickoff", "check", "-"]);
            rust
        };
        let output = command
            .stdin(File::open(fixture.join("input.txt")).unwrap())
            .output()
            .unwrap();
        let code = output.status.code().expect("terminated by signal");
        let mut changed = Vec::new();
        if code != 0 {
            changed.push("exit")
        }
        if output.stdout != stdout {
            changed.push("stdout")
        }
        if !output.stderr.is_empty() {
            changed.push("stderr")
        }
        println!("{binary} kickoff vs fixture, exit 0 -> {code}, differences {changed:?}");
        if binary == "python" {
            assert!(changed.is_empty());
        } else {
            let allowed: serde_json::Value =
                serde_json::from_slice(&read(fixture.join("allowed.json")).unwrap()).unwrap();
            assert_eq!(changed, ["exit", "stdout", "stderr"]);
            assert_eq!(
                allowed["slop"],
                serde_json::json!({
                    "exit": code,
                    "stdout": std::str::from_utf8(&output.stdout).unwrap(),
                    "stderr": std::str::from_utf8(&output.stderr).unwrap()
                })
            );
        }
    }
}
