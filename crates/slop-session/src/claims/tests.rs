use super::*;
#[test]
fn claim_preserves_delivery_and_rejects_a_changed_prompt() {
    use std::{fs, process::Command as Process};
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().canonicalize().unwrap();
    let git_cmd = |args: &[&str]| {
        assert!(
            Process::new("git")
                .current_dir(&ws)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git_cmd(&["init", "-q"]);
    git_cmd(&[
        "remote",
        "add",
        "origin",
        "https://github.com/example/demo.git",
    ]);
    let dir = ws.join(".git/slopmeister-config");
    fs::create_dir(&dir).unwrap();
    let repo = Repo::open(&ws).unwrap();
    let guard = repo.lock(17).unwrap();
    assert!(repo.lock(17).is_err());
    let claim = Claim {
        repo,
        id: 17,
        _guard: guard,
    };
    let kickoff = dir.join("kickoff");
    fs::write(&kickoff, "Mode: spine\n").unwrap();
    let link = dir.join("linked-kickoff");
    std::os::unix::fs::symlink(&kickoff, &link).unwrap();
    assert_eq!(
        claim.pending(&ws, "demo", &link).unwrap_err(),
        "unsafe kickoff"
    );
    assert!(!dir.join("issue.json").exists());
    claim.pending(&ws, "demo", &kickoff).unwrap();
    let transcript = dir.join("session.jsonl");
    let row = json!({"type":"user","cwd":ws,"sessionId":"a","message":{"content":"Mode: spine"}});
    fs::write(&transcript, format!("{row}\n")).unwrap();
    let path = dir.join("issue.json");
    let mut r: Value = state::load(&path).unwrap();
    r["delivery"] = json!({"tool":"claude","session":"a","evidence":transcript});
    state::save(&path, &r).unwrap();
    crate::clients::verify(&r).unwrap();
    assert_eq!(r["issue"], 17);
    assert_eq!(r["phase"], "pending");
    assert_eq!(r["plot"], "demo");
    assert_eq!(claim.repo.records().unwrap(), [r.clone()]);
    fs::write(kickoff, "changed").unwrap();
    assert_eq!(
        crate::clients::verify(&r).unwrap_err(),
        "saved kickoff changed"
    );
}
