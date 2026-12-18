use slop_testkit::api::Sandbox;
use std::{fs, path::PathBuf, process::Command};

pub fn slop(sandbox: &Sandbox) -> PathBuf {
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_slop"));
    // Debug symbols can exceed the release reader's 128 MiB limit.
    if binary.metadata().unwrap().len() <= 128 * 1024 * 1024 {
        return binary;
    }
    // Installation and every lookup must use the same release digest.
    let copy = sandbox.home().join("slop");
    if !copy.exists() {
        fs::copy(binary, &copy).unwrap();
        assert!(
            Command::new("strip")
                .arg("-S")
                .arg(&copy)
                .status()
                .unwrap()
                .success()
        );
    }
    copy
}
