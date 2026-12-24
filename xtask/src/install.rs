use crate::Result;
use sha2::{Digest, Sha256};
use std::fs::{self, File, Permissions};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Stdio};

// A certificate keeps the repository name of its signing time. Only the ID survives a rename.
const SIGNERS: [&str; 3] = [
    "Ellebam/slop-meister",
    "Ellebam/slopmeister",
    "Ellebam/ikarus",
];
const REPO_ID: &str = "1413165074";
const LIMIT: u64 = 128 * 1024 * 1024;

pub(super) fn digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    let mut file = File::open(path)?.take(LIMIT + 1);
    let mut buffer = [0; 16384];
    let mut size = 0;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        hash.update(&buffer[..n]);
    }
    if size == 0 || size > LIMIT {
        return Err("invalid binary length".into());
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub(super) fn valid_hex(value: &str, n: usize) -> bool {
    value.len() == n
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn owned_directory(path: &Path, uid: u32) -> Result<()> {
    let stat = fs::symlink_metadata(path)?;
    if !stat.is_dir() || stat.uid() != uid || stat.mode() & 0o022 != 0 {
        return Err("unsafe staging directory".into());
    }
    Ok(())
}

pub fn install(args: &[String]) -> Result<()> {
    let [source, root, expected, revision, target_ref] = args else {
        return Err(
            "usage: xtask install ARTIFACT_DIR PRIVATE_ROOT SHA256 REVISION PR_NUMBER|main".into(),
        );
    };
    let source_ref = if target_ref == "main" {
        "refs/heads/main".to_owned()
    } else if !target_ref.is_empty() && target_ref.bytes().all(|b| b.is_ascii_digit()) {
        let number = target_ref
            .parse::<u64>()
            .map_err(|_| "invalid digest, revision or ref")?;
        if number == 0 {
            return Err("invalid digest, revision or ref".into());
        }
        format!("refs/pull/{number}/merge")
    } else {
        return Err("invalid digest, revision or ref".into());
    };
    if !valid_hex(expected, 64) || !valid_hex(revision, 40) {
        return Err("invalid digest, revision or ref".into());
    }
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("linux", "x86_64") => "x86_64-unknown-linux-musl",
        _ => return Err("unsupported platform".into()),
    };
    let source = Path::new(source);
    let root = Path::new(root);
    let uid = rustix::process::getuid().as_raw();
    owned_directory(root, uid)?;
    let mut staging = tempfile::Builder::new();
    staging.permissions(Permissions::from_mode(0o700));
    let incoming = staging.prefix(".verify-").tempdir_in(root)?;
    let binary = incoming.path().join("slop");
    let list = source.join("SHA256SUMS");
    let artifact = source.join(format!("slop-{platform}"));
    let bundle = source.join("bundle.json");
    for (path, limit) in [(&list, 256), (&artifact, LIMIT), (&bundle, 4 * 1024 * 1024)] {
        let stat = fs::symlink_metadata(path)?;
        if !stat.is_file() || stat.len() > limit {
            return Err("invalid artifact input".into());
        }
    }
    let mut staged = File::create_new(&binary)?;
    io::copy(&mut File::open(artifact)?.take(LIMIT + 1), &mut staged)?;
    drop(staged);
    if digest(&binary)? != *expected
        || fs::read_to_string(list)? != format!("{expected}  slop-{platform}\n")
    {
        return Err("digest mismatch".into());
    }
    let mut signed = false;
    for repo in SIGNERS {
        let out = Command::new("gh")
            .args(["attestation", "verify"])
            .arg(&binary)
            .arg("--bundle")
            .arg(&bundle)
            .args(["--repo", repo, "--signer-workflow"])
            .arg(format!("{repo}/.github/workflows/slop.yml"))
            .args([
                "--cert-oidc-issuer",
                "https://token.actions.githubusercontent.com",
                "--source-digest",
                revision,
                "--source-ref",
                &source_ref,
                "--deny-self-hosted-runners",
                "--format",
                "json",
                "--jq",
                ".[].verificationResult.signature.certificate.sourceRepositoryIdentifier",
            ])
            .stderr(Stdio::inherit())
            .output()?;
        if out.status.success() && out.stdout.trim_ascii() == REPO_ID.as_bytes() {
            signed = true;
            break;
        }
    }
    if !signed {
        return Err("attestation refused".into());
    }
    fs::set_permissions(&binary, Permissions::from_mode(0o755))?;
    let releases = root.join("releases");
    if !releases.try_exists()? {
        fs::DirBuilder::new().mode(0o700).create(&releases)?;
    }
    owned_directory(&releases, uid)?;
    let directory = releases.join(expected);
    let current = root.join("current");
    let previous = root.join("previous");
    let old = match fs::read_link(&current) {
        Ok(target) => {
            let name = target
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("invalid current link")?;
            if !valid_hex(name, 64) || target != Path::new("releases").join(name) {
                return Err("invalid current link".into());
            }
            Some(target)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    if !previous.is_symlink() && previous.try_exists()? {
        return Err("invalid previous link".into());
    }
    if directory.try_exists()? {
        owned_directory(&directory, uid)?;
        let existing = directory.join("slop");
        let meta = fs::symlink_metadata(&existing)?;
        if !meta.is_file()
            || meta.uid() != uid
            || meta.mode() & 0o777 != 0o755
            || digest(&existing)? != *expected
        {
            return Err("existing release differs".into());
        }
    } else {
        fs::rename(incoming.path(), &directory)?;
        let _ = incoming.keep();
    }
    let next = Path::new("releases").join(expected);
    if old.as_ref() != Some(&next) {
        let links = staging.tempdir_in(root)?;
        if let Some(old) = old {
            symlink(old, links.path().join("previous"))?;
            fs::rename(links.path().join("previous"), previous)?;
        }
        symlink(next, links.path().join("current"))?;
        fs::rename(links.path().join("current"), current)?;
    }
    println!("installed {expected}");
    Ok(())
}
