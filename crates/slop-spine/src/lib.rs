pub mod api;
pub mod bench;
pub mod candidate;
pub mod council;
pub mod deliver;
pub mod gate;
pub mod lock;
pub mod profile;
pub mod receipt;
pub mod resolve;
pub mod review;
pub mod ship;
pub mod stage;
pub mod timing;

pub const COMMANDS: &[&[slop_core::Command]] = &[
    resolve::COMMANDS,
    timing::COMMANDS,
    review::COMMANDS,
    candidate::COMMANDS,
    council::COMMANDS,
    deliver::COMMANDS,
    gate::COMMANDS,
    bench::COMMANDS,
    receipt::COMMANDS,
];

use sha2::{Digest, Sha256};
use slop_core::api::paths::Paths;
use std::path::{Path, PathBuf};
type Result<T> = std::result::Result<T, String>;

fn home() -> Result<Paths> {
    Paths::new(&PathBuf::from(
        std::env::var_os("HOME").ok_or("missing HOME")?,
    ))
    .map_err(|e| e.to_string())
}
fn digest(data: impl AsRef<[u8]>) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn read(path: &Path, private: bool) -> Result<String> {
    use rustix::fs::OFlags;
    use std::{
        fs::OpenOptions,
        io::Read,
        os::unix::fs::{MetadataExt, OpenOptionsExt},
    };
    let flags = OFlags::NONBLOCK
        | OFlags::NOCTTY
        | if private {
            OFlags::NOFOLLOW
        } else {
            OFlags::empty()
        };
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
        .map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file()
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.mode() & if private { 0o077 } else { 0o022 } != 0
    {
        return Err("unsafe file owner, type or mode".into());
    }
    const LIMIT: u64 = 1024 * 1024;
    let mut text = String::new();
    file.take(LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > LIMIT {
        return Err("file too large".into());
    }
    Ok(text)
}
fn optional(path: &Path) -> Result<Option<String>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => read(path, false).map(Some),
    }
}
fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}
fn timestamp(d: toml::value::Datetime) -> Result<i64> {
    use toml::value::Offset;
    let (Some(date), Some(t), Some(o)) = (d.date, d.time, d.offset) else {
        return Err("timestamp needs UTC offset".into());
    };
    let minutes = match o {
        Offset::Z => 0,
        Offset::Custom { minutes } => minutes,
    };
    let date = time::Date::from_calendar_date(
        date.year as i32,
        date.month.try_into().map_err(|_| "invalid month")?,
        date.day,
    )
    .map_err(|_| "invalid date")?;
    Ok(date
        .with_hms(t.hour, t.minute, t.second)
        .map_err(|_| "invalid time")?
        .assume_utc()
        .unix_timestamp()
        - i64::from(minutes) * 60)
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
fn arg<'a>(args: &'a clap::ArgMatches, name: &str) -> Option<&'a str> {
    args.try_get_one::<String>(name)
        .ok()
        .flatten()
        .map(String::as_str)
}
