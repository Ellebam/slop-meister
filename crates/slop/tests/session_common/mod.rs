use slop_core::api::hex::sha256;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::Path,
};
pub fn private_dir(dir: &Path) {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .unwrap();
}
pub fn write_file(path: &Path, content: impl AsRef<[u8]>, mode: u32) {
    private_dir(path.parent().unwrap());
    if mode & 0o111 != 0 {
        return slop_testkit::api::write_program(path, content, mode);
    }
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}
pub fn release(home: &Path, bytes: &[u8], current: bool) -> String {
    let digest = sha256(bytes);
    let data = home.join(".local/share/slop");
    let dir = format!("releases/{digest}");
    write_file(&data.join(&dir).join("slop"), bytes, 0o755);
    if current {
        symlink(dir, data.join("current")).unwrap();
    }
    digest
}
