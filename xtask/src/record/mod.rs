use crate::Result;
use std::fs::{File, read};
use std::io::Write;
use std::path::Path;
use std::process::Command;

fn matches_fixture(path: &Path, expected: &[u8]) -> std::io::Result<bool> {
    let meta = path.symlink_metadata()?;
    Ok(meta.is_file() && meta.len() == expected.len() as u64 && read(path)? == expected)
}

pub fn kickoff() -> Result<()> {
    let dir = Path::new("fixtures/kickoff");
    for folder in [Path::new("fixtures"), dir] {
        if !folder.symlink_metadata()?.is_dir() {
            return Err("expected a fixture directory".into());
        }
    }
    let input = dir.join("input.txt");
    if !matches_fixture(&input, b"Mode: freeform\n\nRead the example.\n")? {
        return Err("expected the synthetic kickoff".into());
    }
    let home = tempfile::tempdir()?;
    let output = Command::new("python3")
        .args(["-I", "-B", "bin/slopmeister", "kickoff", "-"])
        .env_clear()
        .env("HOME", home.path())
        .env("PATH", std::env::var_os("PATH").ok_or("missing PATH")?)
        .stdin(File::open(input)?)
        .output()?;
    if !output.status.success()
        || !output.stderr.is_empty()
        || output.stdout != b"kickoff adheres: stdin (33 bytes, 2 paragraphs)\n"
    {
        return Err("unexpected Python response, fixture unchanged".into());
    }
    let path = dir.join("stdout.txt");
    if path.try_exists()? {
        if !matches_fixture(&path, &output.stdout)? {
            return Err("existing fixture differs".into());
        }
    } else {
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&output.stdout)?;
        file.persist_noclobber(path)?;
    }
    println!("confirmed Python kickoff, exit 0 and empty stderr");
    Ok(())
}

#[test]
fn matching_bytes_through_a_link_are_not_a_fixture() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input");
    let link = dir.path().join("link");
    std::fs::write(&input, b"example").unwrap();
    std::os::unix::fs::symlink(&input, &link).unwrap();
    assert!(matches_fixture(&input, b"example").unwrap());
    assert!(!matches_fixture(&link, b"example").unwrap());
}
