use std::process::Command;

fn compare(script: &str) {
    let status = Command::new("python3")
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args([
            format!("fixtures/session/{script}.py").as_str(),
            env!("CARGO_BIN_EXE_slop"),
        ])
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn mail_against_python() {
    compare("mail")
}

#[test]
fn board_against_python_and_lost_post() {
    compare("board")
}

#[test]
fn meter_startup_usage_and_interval() {
    compare("measure")
}

#[test]
fn worker_wait_and_activity() {
    compare("worker")
}

#[test]
fn installed_timer_board_and_harvest() {
    compare("watch")
}

#[test]
fn recovery_against_python() {
    compare("recovery")
}

#[test]
fn takeover_and_handback_after_isolation_or_drain() {
    compare("node")
}

#[test]
fn bot_reset_uses_current_conversation() {
    compare("bot")
}

#[test]
fn account_resume_only_stops_the_unconfigured_parent() {
    compare("account")
}
