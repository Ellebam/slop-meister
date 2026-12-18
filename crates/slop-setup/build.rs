use std::{env, fs, os::unix::fs::PermissionsExt, path::Path};

// Only the public asset inventory checked by xtask belongs in the executable.
fn collect(root: &Path, rel: &Path, out: &mut String) {
    let path = root.join(rel);
    let meta = path.symlink_metadata().unwrap();
    if meta.is_dir() {
        let mut names: Vec<_> = path
            .read_dir()
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        for name in names {
            if name.as_encoded_bytes().starts_with(b".") || name == "__pycache__" {
                continue;
            }
            collect(root, &rel.join(name), out);
        }
    } else {
        assert!(meta.is_file(), "unexpected asset type");
        let name = rel.to_str().unwrap();
        let target = if matches!(
            name,
            "assets/permissions.toml" | "assets/claude/settings.json"
        ) {
            format!("src/{}", name.strip_prefix("assets/").unwrap())
        } else if let Some(name) = name.strip_prefix("assets/skills/") {
            format!("src/skills/{name}")
        } else if let Some(name) = name.strip_prefix("assets/home/") {
            format!("plots/home/{name}")
        } else {
            name.strip_prefix("assets/").unwrap_or(name).to_owned()
        };
        let mode = if meta.permissions().mode() & 0o111 == 0 {
            0o644
        } else {
            0o755
        };
        out.push_str(&format!("({target:?},include_bytes!({path:?}),{mode}),\n"));
    }
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let mut out = String::from("&[\n");
    for name in [
        "assets/skills",
        "assets/plots",
        "assets/home",
        "assets/permissions.toml",
        "assets/claude/settings.json",
    ] {
        println!("cargo::rerun-if-changed=../../{name}");
        collect(&root, Path::new(name), &mut out);
    }
    out.push_str("]\n");
    fs::write(
        Path::new(&env::var_os("OUT_DIR").unwrap()).join("public.rs"),
        out,
    )
    .unwrap();
}
