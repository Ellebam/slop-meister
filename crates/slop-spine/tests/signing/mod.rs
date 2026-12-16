use super::*;

#[test]
fn linked_worktree_inherits_signer_and_identity_without_unsigned_fallback() {
    let mut w = World::new("[profile.default.end_reviewer]\nenabled=false");
    let global = w.home.join("gitconfig");
    let included = w.home.join("conditional");
    let allowed = w.home.join("allowed");
    let mut signers = String::new();
    for name in ["global", "public"] {
        let key = w.home.join(name);
        ok(w.cmd("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&key)
            .output()
            .unwrap());
        signers.push_str(&format!(
            "{name}@example.invalid {}",
            fs::read_to_string(key.with_extension("pub")).unwrap()
        ));
    }
    fs::write(&allowed, signers).unwrap();
    let main = w.repo.clone();
    fs::write(&global,format!("[user]\nname = Global\nemail = global@example.invalid\nsigningkey = {0}/global\n[gpg]\nformat = ssh\n[gpg \"ssh\"]\nallowedSignersFile = {0}/allowed\n[commit]\ngpgsign = true\n[includeIf \"gitdir:{0}/work/\"]\npath = {0}/conditional\n",w.home.display())).unwrap();
    fs::write(
        &included,
        format!(
            "[user]\nname = Public\nemail = public@example.invalid\nsigningkey = {}/public\n",
            w.home.display()
        ),
    )
    .unwrap();
    let bytes = || [fs::read(&global).unwrap(), fs::read(&included).unwrap()];
    let before = bytes();
    let outside = w.home.join("outside");
    w.git(&["init", "-b", "main", outside.to_str().unwrap()]);
    w.git(&["worktree", "add", "-b", "linked", "../linked"]);
    let linked = w.home.join("linked");
    let mut launch: Value = state::load(&w.dir.join("state.json")).unwrap();
    let settings: Resolved =
        toml::from_str(&fs::read_to_string(w.dir.join("spine.lock.toml")).unwrap()).unwrap();
    for (repo, name) in [(outside, "Global"), (main, "Public"), (linked, "Public")] {
        w.repo = repo;
        w.git(&["commit", "--allow-empty", "-m", "Operator checkpoint"]);
        let identity = w.git(&["show", "-s", "--format=%an %ae %cn %ce %GS", "HEAD"]);
        let email = format!("{}@example.invalid", name.to_lowercase());
        assert_eq!(identity, format!("{name} {email} {name} {email} {email}"));
        w.git(&["verify-commit", "HEAD"]);
    }
    w.dir = Path::new(&w.git(&["rev-parse", "--absolute-git-dir"])).join("slopmeister-config");
    fs::create_dir(&w.dir).unwrap();
    fs::set_permissions(&w.dir, fs::Permissions::from_mode(0o700)).unwrap();
    launch["worktree"] = json!(w.repo);
    launch["commit"] = json!("deny");
    launch["ship_target"]["branch"] = json!("linked");
    launch["spine_digest"] = json!(pin(&w.dir, &settings).unwrap());
    let saved = w.dir.join("state.json");
    state::save(&saved, &launch).unwrap();
    let original = fs::read(&saved).unwrap();
    fs::write(w.repo.join("change"), "operator change").unwrap();
    w.git(&["add", "change"]);
    let staged = w.git(&["write-tree"]);
    w.slop(&["candidate", "freeze"]);
    assert_eq!(w.git(&["write-tree"]), staged);
    w.git(&["commit", "-m", "Sign change"]);
    let head = w.git(&["rev-parse", "HEAD"]);
    w.git(&["verify-commit", "HEAD"]);
    w.slop(&["candidate", "verify-commit", "--commit", &head]);
    w.slop(&["candidate", "freeze"]);
    w.slop(&["spine", "gate"]);
    let bad = w
        .cmd(binary())
        .env("GIT_AUTHOR_NAME", "Override")
        .args(DELIVER)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&bad.stderr).contains("Git context override"));
    assert_eq!(w.slop(DELIVER)["pushed"], true);
    fs::write(w.repo.join("change"), "signer missing").unwrap();
    w.git(&["add", "change"]);
    let staged = w.git(&["write-tree"]);
    fs::remove_file(w.home.join("public")).unwrap();
    let failed = w
        .cmd("git")
        .args(["commit", "-m", "No fallback"])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    let error = String::from_utf8_lossy(&failed.stderr);
    assert!(
        error.contains("sign") || error.contains("key") || error.contains("public"),
        "{error}"
    );
    assert_eq!(w.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(w.git(&["write-tree"]), staged);
    assert_eq!(original, fs::read(saved).unwrap());
    assert_eq!(before, bytes());
}
