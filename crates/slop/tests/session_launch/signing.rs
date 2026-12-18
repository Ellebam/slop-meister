use super::*;

#[test]
fn conditional_identity_and_signing_survive_operator_commit() {
    let name = "slopmeister-signed";
    let mut t = World::new(name);
    let home = &t.home;
    let ws = &t.ws;
    let root = &t.root;
    let config = home.join(".config/slop");
    put(
        config.join("overlay/plots/slopmeister/plot.toml"),
        PLOT.replace("commit = \"allow\"", "commit = \"deny\""),
    );
    put(
        config.join("spine.toml"),
        r#"[plot.slopmeister]
profile = "default"
gate = {command = ["test", "-f", "application.txt"], timeout_s = 10}
[profile.default.end_reviewer]
enabled = false
"#,
    );
    let remote = t.origin(&t.repo);
    let outside = t.target("outside");
    t.origin(&outside);
    let email = "public@users.noreply.github.com";
    let global = "global@example.invalid";
    let mut allowed = String::new();
    for (name, address) in [("global", global), ("public", email)] {
        let key = root.join(name);
        assert!(
            t.cmd(home, "ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f", path(&key)])
                .status()
                .unwrap()
                .success()
        );
        allowed.push_str(&format!("{address} {}", text(key.with_extension("pub"))));
    }
    put(root.join("allowed"), allowed);
    t.env
        .insert("XDG_CONFIG_HOME", path(&home.join(".config")).into());
    t.env
        .insert("GIT_CONFIG_GLOBAL", path(&root.join("gitconfig")).into());
    t.env.insert("TEST_TOOL", "codex".into());
    let r = path(root);
    let files = [
        (home.join(".gitconfig"), "[user]\nname = Home\n".to_owned()),
        (
            home.join(".config/git/config"),
            "[user]\nname = XDG\n".to_owned(),
        ),
        (
            root.join("gitconfig"),
            format!(
                r#"[user]
name = Global
email = {global}
signingkey = {r}/global
[gpg]
format = ssh
[gpg "ssh"]
allowedSignersFile = {r}/allowed
[commit]
gpgsign = true
[includeIf "gitdir:{}/"]
path = {r}/conditional
"#,
                t.repo.display()
            ),
        ),
        (
            root.join("conditional"),
            format!("[user]\nname = Public\nemail = {email}\nsigningkey = {r}/public\n"),
        ),
    ];
    for (p, s) in &files {
        put(p, s);
    }
    let unchanged = || {
        for (p, s) in &files {
            assert_eq!(text(p), *s);
        }
    };
    executable(
        home.join(".local/bin/codex"),
        r#"#!/bin/sh
set -eu
if env | grep -Eq '^GIT_(AUTHOR|COMMITTER)_'; then exit 1; fi
test "$PWD" = "$TEST_WS"
echo "$PWD" >> "$HOME/starts"
"#,
    );
    for args in [&["--repository", path(&outside)][..], &["--redispatch"]] {
        let reply =
            t.launch(&[&["--tool", "codex", "--model", "fixture-model"][..], args].concat());
        assert_eq!(reply["result"]["confirmed"], true, "{reply}");
        unchanged();
    }
    assert_eq!(
        text(home.join("starts")).lines().collect::<Vec<_>>(),
        [path(ws); 2]
    );
    let companion = ws.join(".slopmeister-repos/outside");
    let state = t.config(ws).join("state.json");
    let original = text(&state);
    assert_eq!(read(&state)["commit"], "deny");
    for (member, author, address) in [(&companion, "Global", global), (ws, "Public", email)] {
        put(member.join("application.txt"), "signed\n");
        t.git(member, &["add", "application.txt"]);
        t.ok(member, &["candidate", "freeze"]);
        if member == &companion {
            t.ok(member, &["spine", "gate"]);
        }
        t.git(member, &["commit", "-m", "Signed checkpoint"]);
        t.git(member, &["verify-commit", "HEAD"]);
        assert_eq!(
            t.git(
                member,
                &["show", "-s", "--format=%an %ae %cn %ce %GS", "HEAD"]
            ),
            format!("{author} {address} {author} {address} {address}")
        );
    }
    let head = t.git(ws, &["rev-parse", "HEAD"]);
    t.ok(ws, &["candidate", "verify-commit", "--commit", &head]);
    t.ok(ws, &["candidate", "freeze"]);
    t.ok(ws, &["spine", "gate"]);
    let denied = t
        .cmd(ws, SLOP)
        .env("GIT_AUTHOR_NAME", "Override")
        .args(["--json", "deliver", "--push-only"])
        .output()
        .unwrap();
    assert!(
        !denied.status.success()
            && String::from_utf8_lossy(&denied.stdout).contains("Git context override")
    );
    assert_eq!(t.ok(ws, &["deliver", "--push-only"])["pushed"], true);
    assert_eq!(t.git(&remote, &["rev-parse", name]), head);
    t.git(&remote, &["verify-commit", name]);
    unchanged();
    let doctor = |cwd: &Path, status: &str| {
        let out = t.cmd(cwd, SLOP).arg("doctor").output().unwrap();
        assert!(out.status.success());
        let report = String::from_utf8(out.stdout).unwrap();
        assert!(
            report.contains("git:identity: ok")
                && report.contains(&format!("git:signing: {status}")),
            "{report}"
        );
        for hidden in [
            email,
            global,
            &format!("{r}/public"),
            &format!("{r}/global"),
        ] {
            assert!(!report.contains(hidden));
        }
    };
    doctor(ws, "ok");
    put(ws.join("application.txt"), "signer missing\n");
    t.git(ws, &["add", "application.txt"]);
    let staged = t.git(ws, &["write-tree"]);
    fs::remove_file(root.join("public")).unwrap();
    doctor(ws, "problem");
    doctor(&companion, "ok");
    let failed = t
        .cmd(ws, "git")
        .args(["commit", "-m", "Unsigned checkpoint"])
        .output()
        .unwrap();
    assert!(
        !failed.status.success()
            && String::from_utf8_lossy(&failed.stderr).contains("No private key found"),
        "{failed:?}"
    );
    assert_eq!(t.git(ws, &["rev-parse", "HEAD"]), head);
    assert_eq!(t.git(ws, &["write-tree"]), staged);
    assert_eq!(text(state), original);
    unchanged();
}
