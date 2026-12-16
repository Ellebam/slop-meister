use sha2::{Digest, Sha256};
use std::{io, process::Command, time::Duration};

const REVIEWED: [u8; 32] = [
    100, 139, 169, 6, 231, 253, 211, 28, 29, 46, 138, 235, 249, 51, 206, 99, 36, 89, 101, 69, 102,
    140, 24, 124, 157, 179, 46, 154, 8, 155, 223, 7,
];

fn expect(script: &str, code: i32, message: &str) -> io::Result<()> {
    let mut command = Command::new("/usr/bin/bwrap");
    command.env_clear().current_dir("/").args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/bin",
        "/bin",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--tmpfs",
        "/tmp",
        "--chdir",
        "/tmp",
        "--",
        "/bin/sh",
        "-eu",
        "-c",
        script,
    ]);
    let result = slop_core::process::run(&mut command, Duration::from_secs(5), 4096)
        .map_err(|_| io::Error::other("reviewed fence requires working bubblewrap isolation"))?;
    if result.code != code
        || result.stdout != format!("{message}\n").as_bytes()
        || !result.stderr.is_empty()
    {
        return Err(io::Error::other(format!(
            "sandbox did not prove {message} (exit {})",
            result.code
        )));
    }
    Ok(())
}

pub(super) fn run(script: &str, mutate: bool) -> io::Result<()> {
    if Sha256::digest(script)[..] != REVIEWED {
        return Err(io::Error::other("reviewed fence digest mismatch"));
    }
    expect(script, 0, "intact")?;
    if mutate {
        for (from, to, code, name) in [
            (" && [ \"$2\" = verified ]", "", 11, "backup"),
            ("|--mirror", "", 21, "push"),
            (r"sed 's/</\\u003c/g'", "cat", 31, "escape"),
        ] {
            if script.matches(from).count() != 1 {
                return Err(io::Error::other(format!(
                    "missing unique mutation site for {name}"
                )));
            }
            expect(&script.replacen(from, to, 1), code, name)?;
        }
    }
    Ok(())
}

#[test]
fn altered_fence_is_never_run() {
    assert_eq!(
        run("exit 0", false).unwrap_err().to_string(),
        "reviewed fence digest mismatch"
    );
}

#[test]
#[cfg(target_os = "linux")]
fn each_edit_fails_its_own_assertion() {
    let source = include_str!("../../../../fixtures/minimal-workspace/src/skills/publish/SKILL.md");
    let doc = super::markdown::parse(std::path::Path::new("SKILL.md"), source).unwrap();
    run(doc.script.as_deref().unwrap(), true).unwrap();
}
