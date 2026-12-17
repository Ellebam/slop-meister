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
    thread,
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
    let cap = usize::try_from(meta.len()).unwrap_or(0).min(LIMIT);
    let mut bytes = Vec::with_capacity(cap);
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

fn scan_files(root: &Path, pattern: &Regex, files: &[PathBuf], check_name: bool) -> io::Result<()> {
    let check_one = |file: &PathBuf| -> io::Result<()> {
        let name = file
            .strip_prefix(root)
            .map_err(io::Error::other)?
            .to_string_lossy();
        if check_name {
            scan(pattern, name.as_bytes(), "file name")?;
        }
        scan(pattern, &read(file, false)?, &name)
    };
    let workers = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8);
    if files.len() < 32 || workers <= 1 {
        for file in files {
            check_one(file)?;
        }
        return Ok(());
    }
    let chunk_size = files.len().div_ceil(workers);
    let results: Vec<io::Result<()>> = thread::scope(|scope| {
        let handles: Vec<_> = files
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    for file in chunk {
                        check_one(file)?;
                    }
                    Ok(())
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for result in results {
        result?;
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
            let relative =
                std::str::from_utf8(path).map_err(|_| io::Error::other("invalid tracked path"))?;
            let file = root.join(relative);
            scan(&pattern, path, "file name")?;
            let meta = fs::symlink_metadata(&file)?;
            if meta.is_symlink() {
                scan(
                    &pattern,
                    fs::read_link(&file)?.as_os_str().as_encoded_bytes(),
                    "tracked link",
                )?;
            } else if meta.is_dir() {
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
            } else {
                files.push(file)
            }
        }
        files.sort();
        if let Some(path) = pr {
            scan(&pattern, &read(Path::new(path), false)?, "pr-text")?;
        }
        let (git_res, file_res) = thread::scope(|scope| {
            let git_handle = scope.spawn(|| -> io::Result<()> {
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
                Ok(())
            });
            let file_res = scan_files(root, &pattern, &files, false);
            (git_handle.join().unwrap(), file_res)
        });
        git_res?;
        file_res?;
        return Ok(files);
    }
    walk(root, &mut files)?;
    if let Some(path) = pr {
        scan(&pattern, &read(Path::new(path), false)?, "pr-text")?
    }
    files.sort();
    scan_files(root, &pattern, &files, true)?;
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

#[test]
fn line_semantics_non_utf8_wildcards_and_parallel_scan_order() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let mut rules = tempfile::NamedTempFile::new().unwrap();
    writeln!(rules, "acme.corp").unwrap();
    writeln!(rules, r"\Atoken\z").unwrap();
    writeln!(rules, "field[^a-z]name").unwrap();
    let pattern = patterns(dir.path(), rules.path()).unwrap();

    // Wildcard rules still catch invalid UTF-8 bytes (mapped to U+FFFD via from_utf8_lossy).
    let non_utf8 = scan(&pattern, b"ok\nacme\xa0corp", "a.txt")
        .unwrap_err()
        .to_string();
    assert_eq!(non_utf8, "a.txt:2: private identifier or secret");

    // Form-feed before private key header is still caught by \s*.
    let ff_key = ["\x0c-----BEGIN ", "PRIVATE KEY-----"].concat();
    assert!(scan(&pattern, ff_key.as_bytes(), "key.pem").is_err());

    // \A and \z match per line, and negated classes never match across two lines.
    assert!(scan(&pattern, b"ok\ntoken\n", "anchor.txt").is_err());
    assert!(scan(&pattern, b"ok\nnot token\n", "anchor.txt").is_ok());
    assert!(scan(&pattern, b"field\nname\n", "lines.txt").is_ok());

    // Parallel scan (>= 32 files) reports the earliest sorted failing file deterministically.
    let work = dir.path().join("repo");
    fs::create_dir(&work).unwrap();
    let mut files = Vec::new();
    for i in 0..40 {
        let path = work.join(format!("{i:02}.txt"));
        let body: &[u8] = if i == 2 || i == 35 {
            b"token\n"
        } else {
            b"clean\n"
        };
        fs::write(&path, body).unwrap();
        files.push(path);
    }
    let err = scan_files(&work, &pattern, &files, true)
        .unwrap_err()
        .to_string();
    assert_eq!(err, "02.txt:1: private identifier or secret");
}
