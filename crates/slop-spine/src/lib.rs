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

use slop_core::api::{hex, ledger, paths, paths::Paths, validate};
use std::path::{Path, PathBuf};
type Result<T> = std::result::Result<T, String>;

fn home() -> Result<Paths> {
    Paths::new(&PathBuf::from(
        std::env::var_os("HOME").ok_or("missing HOME")?,
    ))
    .map_err(|e| e.to_string())
}
fn repository(remote: &str) -> Option<&str> {
    let name = remote.trim_end_matches(".git").rsplit(['/', ':']).next()?;
    // Anything but a plain name can hold a credential.
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    (!name.is_empty() && name.chars().all(plain)).then_some(name)
}
/// Adds one line to the cost record. A failure never changes the result of the work it describes.
fn cost(s: &lock::Session, took: std::time::Duration, mut row: serde_json::Value) {
    let end = now();
    let remote = s.launch.ship_target.as_ref().map(|t| t.remote.as_str());
    let name = remote.and_then(repository);
    row["task"] = s.launch.task.as_str().into();
    row["repository"] = name.into();
    row["start"] = end.saturating_sub_unsigned(took.as_secs()).into();
    row["end"] = end.into();
    let done = home().and_then(|h| ledger::record(&h.state(), &[row]).map_err(|e| e.to_string()));
    if let Err(e) = done {
        eprintln!("This run has no cost record: {e}");
    }
}
fn digest(data: impl AsRef<[u8]>) -> String {
    hex::sha256(data)
}
fn read(path: &Path, private: bool) -> Result<String> {
    read_mode(path, if private { 0o077 } else { 0o022 })
}
fn read_mode(path: &Path, forbidden: u32) -> Result<String> {
    let bytes = paths::read_mode(path, 1024 * 1024, forbidden).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}
// Only for text that a command was given, see paths::read_text.
fn read_text(path: &Path) -> Result<String> {
    let bytes = paths::read_text(path, 1024 * 1024).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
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
    validate::is_word(id, 128)
}
fn arg<'a>(args: &'a clap::ArgMatches, name: &str) -> Option<&'a str> {
    args.try_get_one::<String>(name)
        .ok()
        .flatten()
        .map(String::as_str)
}

#[test]
fn the_cost_record_names_a_repository_without_the_rest_of_its_address() {
    for remote in [
        "git@host:me/demo.site.git",
        "https://me:key@host/demo.site",
        "/srv/demo.site.git",
    ] {
        assert_eq!(repository(remote), Some("demo.site"));
    }
    for remote in ["https://host/demo?token=key", "https://host/", ""] {
        assert_eq!(repository(remote), None);
    }
}
