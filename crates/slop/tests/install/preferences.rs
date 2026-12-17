use super::*;

#[test]
fn unsafe_bot_edits_stay_out_of_review_and_plain_install() {
    let sandbox = workstation();
    let home = sandbox.home();
    for path in [BOT, SOUL] {
        fs::set_permissions(home.join(path), fs::Permissions::from_mode(0o664)).unwrap();
        let preview = install(&sandbox, &["--diff", path]);
        assert!(preview.contains(path) && preview.contains("unsafe"));
        assert!(!preview.contains("--adopt"));
    }
    install(&sandbox, &[]);
    assert_eq!(
        fs::read(home.join(".claude/CLAUDE.md")).unwrap(),
        b"new file"
    );
    let preview = install(&sandbox, &["--diff"]);
    install(&sandbox, &["--adopt", code(&preview)]);
    for (name, data) in &ORIGINALS[..2] {
        assert_eq!(fs::read(home.join(name)).unwrap(), *data);
    }
}

#[test]
fn saving_host_preferences_does_not_create_drift() {
    let sandbox = workstation();
    let home = sandbox.home();
    let preview = install(&sandbox, &["--diff"]);
    install(&sandbox, &["--adopt", code(&preview)]);
    for path in [CLAUDE, AGY] {
        let text = fs::read_to_string(home.join(path)).unwrap();
        let edited = format!("{{\"zoom\":2,{}\n", &text[1..]);
        put(home, path, edited.as_bytes());
        assert_eq!(install(&sandbox, &["drift"]).trim(), "no changes");
        assert_eq!(install(&sandbox, &[]).trim(), "no changes");
        assert_eq!(fs::read_to_string(home.join(path)).unwrap(), edited);
        refuse(&sandbox, &["--rollback", path], "changed");
    }
}
