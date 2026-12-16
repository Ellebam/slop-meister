use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["quality"],
    flags: &[
        ("kind", 1),
        ("skip", 1),
        ("report", 1),
        ("list", 0),
        ("inventory", 0),
        ("root", 1),
        ("pr-text", 1),
    ],
}];

use regex::Regex;
use rustix::fs::OFlags;
use slop_core::process;
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

const LIMIT: usize = 16 * 1024 * 1024;

pub(crate) fn read(path: &Path, private: bool) -> io::Result<Vec<u8>> {
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.uid() != rustix::process::getuid().as_raw()
        || (private && meta.mode() & 0o477 != 0o400)
    {
        return Err(io::Error::other("unsafe file owner, type or mode"));
    }
    let mut bytes = vec![];
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(io::Error::other("file too large"));
    }
    Ok(bytes)
}

fn patterns(root: &Path, path: &Path) -> io::Result<Regex> {
    let invalid = || {
        io::Error::other(
            "private identifier patterns require an owner-only file outside the repository",
        )
    };
    if path
        .canonicalize()
        .map_err(|_| invalid())?
        .starts_with(root)
    {
        return Err(invalid());
    }
    let bytes = read(path, true).map_err(|_| invalid())?;
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
    let mut rules: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .map(|s| format!("(?:{s})"))
        .collect();
    if rules.is_empty() {
        return Err(invalid());
    }
    rules.push(r"^(?:\+| )?\s*-----BEGIN (?:OPENSSH |RSA |EC )?PRIVATE KEY-----|github_pat_[A-Za-z0-9_]{40,}|gh[pousr]_[A-Za-z0-9]{36,}".into());
    Regex::new(&format!("(?i){}", rules.join("|"))).map_err(|_| invalid())
}

fn walk(path: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for item in fs::read_dir(path)? {
        let item = item?;
        let kind = item.file_type()?;
        if kind.is_dir() {
            walk(&item.path(), files)?
        } else if kind.is_file() {
            files.push(item.path())
        } else {
            return Err(io::Error::other("unsafe workspace entry"));
        }
    }
    Ok(())
}

fn git(root: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    let result = process::run(
        std::process::Command::new("git")
            .current_dir(root)
            .args(args),
        Duration::from_secs(30),
        LIMIT,
    )?;
    if result.code != 0 {
        return Err(io::Error::other(
            "private identifier range check needs origin/main in a readable Git checkout",
        ));
    }
    Ok(result.stdout)
}

fn scan(pattern: &Regex, data: &[u8], name: &str) -> io::Result<()> {
    if let Some((line, _)) = String::from_utf8_lossy(data)
        .lines()
        .enumerate()
        .find(|(_, s)| pattern.is_match(s))
    {
        let name = if pattern.is_match(name) {
            "[redacted]"
        } else {
            name
        };
        return Err(io::Error::other(format!(
            "{name}:{}: private identifier or secret",
            line + 1
        )));
    }
    Ok(())
}

pub(crate) fn inventory(root: &Path, pr: Option<&str>) -> io::Result<Vec<PathBuf>> {
    let source = std::env::var_os("SLOPMEISTER_PRIVATE_PATTERNS")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|p| PathBuf::from(p).join(".config/slopmeister/private-patterns"))
        })
        .ok_or_else(|| io::Error::other("missing private identifier patterns"))?;
    let pattern = patterns(root, &source)?;
    let mut files = vec![];
    if root.join(".git").exists() {
        let names = git(root, &["ls-files", "-co", "--exclude-standard", "-z"])?;
        for path in names.split(|&v| v == 0).filter(|p| !p.is_empty()) {
            let file = root.join(
                std::str::from_utf8(path).map_err(|_| io::Error::other("invalid tracked path"))?,
            );
            let relative = std::str::from_utf8(path).map_err(io::Error::other)?;
            scan(&pattern, path, "file name")?;
            if file.is_dir() && !file.is_symlink() {
                // A prepared workspace replaces the tracked skill links with fixed copies.
                let mode = git(root, &["ls-files", "-s", "--", relative])?;
                if !mode.starts_with(b"120000 ") {
                    return Err(io::Error::other("tracked file replaced by a directory"));
                }
                scan(
                    &pattern,
                    &git(root, &["show", &format!(":{relative}")])?,
                    "tracked link",
                )?;
            } else if file.is_symlink() {
                scan(
                    &pattern,
                    fs::read_link(&file)?.as_os_str().as_encoded_bytes(),
                    "tracked link",
                )?;
            } else {
                files.push(file)
            }
        }
        let base = git(root, &["merge-base", "origin/main", "HEAD"])?;
        let base = std::str::from_utf8(&base).map_err(io::Error::other)?.trim();
        if base.len() != 40 || !base.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(io::Error::other("invalid merge base"));
        }
        let log = git(
            root,
            &[
                "log",
                "--cc",
                "--text",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-p",
                "--format=%x1e%h%n%an %ae%n%cn %ce%n%B",
                &format!("{base}..HEAD"),
            ],
        )?;
        let mut commit = "";
        for line in String::from_utf8_lossy(&log).lines() {
            if let Some(id) = line.strip_prefix('\x1e')
                && id.len() <= 40
                && id.bytes().all(|v| v.is_ascii_hexdigit())
            {
                commit = id;
            } else if !line.starts_with('-') && pattern.is_match(line) {
                return Err(io::Error::other(format!(
                    "commit:{commit}: field identifier or secret"
                )));
            }
        }
        if pattern.is_match(&String::from_utf8_lossy(&git(
            root,
            &["branch", "--show-current"],
        )?)) {
            return Err(io::Error::other("branch: field identifier or secret"));
        }
    } else {
        walk(root, &mut files)?
    }
    if let Some(path) = pr {
        scan(&pattern, &read(Path::new(path), false)?, "pr-text")?
    }
    files.sort();
    for file in &files {
        let name = file
            .strip_prefix(root)
            .map_err(io::Error::other)?
            .to_string_lossy();
        scan(&pattern, name.as_bytes(), "file name")?;
        scan(&pattern, &read(file, false)?, &name)?;
    }
    Ok(files)
}

#[test]
fn patterns_are_external_private_and_redacted() {
    let dir = tempfile::tempdir().unwrap();
    let mut file = tempfile::NamedTempFile::new().unwrap();
    use std::io::Write;
    writeln!(file, "SYNTHETIC_99").unwrap();
    let pattern = patterns(dir.path(), file.path()).unwrap();
    let hit = scan(&pattern, b"ok\nsynthetic_99", "example.md")
        .unwrap_err()
        .to_string();
    assert_eq!(hit, "example.md:2: private identifier or secret");
    let header = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
    assert!(scan(&pattern, header.as_bytes(), "fake").is_err());
    assert!(scan(&pattern, format!("HEADER = {header:?}").as_bytes(), "code").is_ok());
    assert!(patterns(dir.path(), &dir.path().join("absent")).is_err());
    let root = file.path().parent().unwrap().canonicalize().unwrap();
    assert!(patterns(&root, file.path()).is_err());
}
