use slop_core::api::{paths::Paths, release::Digest};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
};

#[test]
fn installed_tree_is_private_immutable_and_tracks_overlay() {
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::new(&home.path().canonicalize().unwrap()).unwrap();
    let release = Digest::try_from("0".repeat(64)).unwrap();
    let render = || slop_setup::api::workspace_tree(&paths, &release);
    let first = render().unwrap();
    assert_eq!(first, render().unwrap());
    assert_eq!(first.metadata().unwrap().mode() & 0o777, 0o700);
    let source = first.join("codex/plots/slopmeister.md");
    let prior = fs::read(&source).unwrap();
    let folder = paths.overlay().join("plots/slopmeister");
    fs::create_dir_all(&folder).unwrap();
    fs::set_permissions(paths.overlay(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(folder.join("target.md"), "Alternate agreement.\n").unwrap();
    let later = render().unwrap();
    assert_ne!(later, first);
    assert_eq!(fs::read(&source).unwrap(), prior);
    assert!(
        fs::read_to_string(later.join("codex/plots/slopmeister.md"))
            .unwrap()
            .contains("Alternate agreement.")
    );
    fs::write(later.join("manifest.tsv"), "drift").unwrap();
    assert!(render().is_err());
    symlink(&source, folder.join("extra")).unwrap();
    assert!(render().is_err());
}

#[test]
fn launch_reads_the_same_linked_checkout_and_rechecks_manifest_inputs() {
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::new(&home.path().canonicalize().unwrap()).unwrap();
    let release = Digest::try_from("1".repeat(64)).unwrap();
    let render = || slop_setup::api::workspace_tree(&paths, &release);
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir_all(paths.config()).unwrap();
    symlink(root, paths.overlay()).unwrap();
    fs::create_dir(root.join("slop")).unwrap();
    let manifest = root.join("slop/bots.toml");
    fs::write(
        &manifest,
        include_str!("../../../examples/bots.toml")
            .replace("plots/home/global.md", "rules.md")
            .replace("plots/home/orca/bots/lead.md", "job.md")
            .replace("plots/home/orca/bots/bot.md", "common.md"),
    )
    .unwrap();
    fs::write(root.join("rules.md"), "Private {{TOOL}}").unwrap();
    fs::write(root.join("common.md"), "Shared").unwrap();
    fs::write(root.join("job.md"), "Private job").unwrap();
    let first = render().unwrap();
    assert_eq!(
        fs::read_to_string(first.join("codex/AGENTS.md")).unwrap(),
        "Private Codex"
    );
    let soul = "orca/bots/Lead/SOUL.md";
    assert_eq!(
        fs::read_to_string(first.join(soul)).unwrap(),
        "Private job\nShared"
    );
    // The manifest's Lead replaces the shipped lead, so each bot has one folder in any case.
    let mut bots = fs::read_dir(first.join("orca/bots"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_ascii_lowercase())
        .collect::<Vec<_>>();
    let count = bots.len();
    bots.sort();
    bots.dedup();
    assert_eq!(bots.len(), count);
    fs::write(root.join("common.md"), "Updated").unwrap();
    let next = render().unwrap();
    assert_ne!(first, next);
    assert_eq!(
        fs::read_to_string(next.join(soul)).unwrap(),
        "Private job\nUpdated"
    );
    fs::write(root.join("bots.toml"), "duplicate").unwrap();
    assert!(
        render()
            .unwrap_err()
            .to_string()
            .contains("two bot manifests")
    );
    fs::remove_file(&manifest).unwrap();
    fs::remove_file(root.join("bots.toml")).unwrap();
    symlink(root.join("rules.md"), root.join("spine.toml")).unwrap();
    assert!(render().unwrap_err().to_string().contains("unsafe"));
    fs::remove_file(paths.overlay()).unwrap();
    symlink(root.join("absent"), paths.overlay()).unwrap();
    assert!(render().is_err());
}
