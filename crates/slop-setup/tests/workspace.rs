use slop_core::api::{paths::Paths, release::Digest};
use std::{
    fs,
    os::unix::fs::{MetadataExt, symlink},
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
