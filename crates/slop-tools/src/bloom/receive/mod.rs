use super::cleanup::{self, MAX, Result};
use rustix::fs::{self, AtFlags, Mode, OFlags};
use serde_json::Value;
use slop_core::Command;
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
};
pub const COMMANDS: &[Command] = &[Command {
    path: &["hologram", "receive"],
    flags: &[("config", 1)],
}];

pub(crate) fn read(input: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(MAX + 1).read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() as u64 > MAX {
        return Err("invalid page size".into());
    }
    std::str::from_utf8(&bytes)?;
    Ok(bytes)
}

pub(crate) fn write(config: &Value, data: &[u8]) -> Result<String> {
    let (dir, _lock) = cleanup::lock(config)?;
    let mut random = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let name = format!("{token}.html");
    let temp = format!(".{token}.part");
    cleanup::prune(&dir, None)?;
    let mut file: File = fs::openat(
        &dir,
        temp.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?
    .into();
    let mut publish = || -> Result<()> {
        if file.metadata()?.gid() != dir.metadata()?.gid() {
            return Err("invalid viewer group".into());
        }
        file.write_all(data)?;
        fs::fchmod(&file, Mode::from_raw_mode(0o640))?;
        file.sync_all()?;
        fs::renameat_with(
            &dir,
            temp.as_str(),
            &dir,
            name.as_str(),
            fs::RenameFlags::NOREPLACE,
        )?;
        Ok(())
    };
    if let Err(e) = publish() {
        let _ = fs::unlinkat(&dir, temp.as_str(), AtFlags::empty());
        return Err(e);
    }
    cleanup::prune(&dir, Some(&name))?;
    Ok(format!(
        "{}/{}",
        config["base_url"].as_str().ok_or("url")?,
        name
    ))
}
