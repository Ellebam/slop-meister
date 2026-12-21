include!("version.rs");

fn watch(path: &Path) {
    if path.exists() {
        println!("cargo::rerun-if-changed={}", path.display());
    }
}

fn main() {
    println!("cargo::rerun-if-env-changed=SLOP_BUILD_COMMIT");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=version.rs");
    let root = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../..")
        .canonicalize()
        .unwrap();
    let env_commit = std::env::var("SLOP_BUILD_COMMIT").ok();
    let version = resolve_version(env!("CARGO_PKG_VERSION"), &root, env_commit.as_deref());
    println!("cargo::rustc-env=SLOP_VERSION={version}");
    if env_commit.is_some() || !root.join(".git").exists() {
        return;
    }
    for arg in ["HEAD", "index"] {
        if let Some(path) = git(&root, &["rev-parse", "--git-path", arg]) {
            watch(&root.join(path.trim()));
        }
    }
    if let Some(common) = git(&root, &["rev-parse", "--git-common-dir"]) {
        let common = root.join(common.trim());
        watch(&common.join("packed-refs"));
        if let Some(sym) = git(&root, &["symbolic-ref", "-q", "HEAD"]) {
            watch(&common.join(sym.trim()));
        }
    }
    if let Some(files) = git(&root, &["ls-files", "-z"]) {
        for rel in files.split('\0').filter(|s| !s.is_empty()) {
            // Always emit tracked paths so restoring a removed file triggers a rerun.
            println!("cargo::rerun-if-changed={}", root.join(rel).display());
        }
    }
}
