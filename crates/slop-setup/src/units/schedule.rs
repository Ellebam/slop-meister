use super::*;
use std::{
    ffi::OsString,
    io::{Seek, Write},
    os::unix::process::CommandExt,
    process::Command,
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    checkout: PathBuf,
    repository: PathBuf,
    plot: String,
}

fn directory(home: &Path, path: &Path) -> io::Result<PathBuf> {
    let path = match path.strip_prefix("~") {
        Ok(relative) => home.join(relative),
        Err(_) => path.to_owned(),
    };
    if !path.is_absolute() || !path.is_dir() {
        return Err(io::Error::other(
            "checkout and repository must be absolute directories",
        ));
    }
    Ok(path)
}

pub(super) fn prepare(home: &Path, job: &str) -> io::Result<Option<Command>> {
    let kickoff: &[u8] = match job {
        "weekly" => include_bytes!("../../../../assets/home/launchd/update-kickoff.md"),
        "glean" => include_bytes!("../../../../assets/home/launchd/glean-kickoff.md"),
        _ => return Err(io::Error::other("expected weekly or glean")),
    };
    for folder in [".config/slop", ".config/slopmeister"] {
        let dir = home.join(folder);
        install::parents(&dir, false)?;
        match dir.join(format!("{job}-paused")).symlink_metadata() {
            Ok(_) => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    let file = home.join(format!(".config/slopmeister/{job}.json"));
    let meta = match file.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    const LIMIT: usize = 8192;
    if meta.len() > LIMIT as u64 {
        return Err(io::Error::other("schedule file exceeds 8 KiB"));
    }
    let data = read(&file, true)?;
    if data.len() > LIMIT {
        return Err(io::Error::other("schedule file exceeds 8 KiB"));
    }
    let Settings {
        checkout,
        repository,
        plot,
    } = serde_json::from_slice(&data)
        .map_err(|_| io::Error::other("set checkout, repository and plot in the schedule file"))?;
    if !slop_core::validate::is_slug(&plot, 64) {
        return Err(io::Error::other("invalid plot name"));
    }
    let checkout = directory(home, &checkout)?;
    let repository = directory(home, &repository)?;
    let date = process::run(
        Command::new("/bin/date").arg("+%Y%m%d"),
        Duration::from_secs(5),
        64,
    )?;
    let stamp = String::from_utf8_lossy(&date.stdout);
    let stamp = stamp.trim();
    if date.code != 0 || stamp.len() != 8 || !stamp.bytes().all(|b| b.is_ascii_digit()) {
        return Err(io::Error::other("cannot determine local date"));
    }
    let mut input = tempfile::tempfile()?;
    input.write_all(kickoff)?;
    input.rewind()?;
    let mut command = Command::new(std::env::current_exe()?);
    command
        .current_dir(checkout)
        .stdin(input)
        .arg("launch")
        .arg(repository)
        .arg(&plot)
        .arg(format!("{plot}-{job}-{stamp}"));
    if job == "weekly" {
        command.args(["--weekly-update", "--tool", "claude"]);
    }
    Ok(Some(command))
}

pub(crate) fn run(matches: &clap::ArgMatches) -> io::Result<String> {
    let mut args = matches
        .get_many::<OsString>("operands")
        .into_iter()
        .flatten();
    let job = args
        .next()
        .and_then(|a| a.to_str())
        .filter(|_| args.next().is_none())
        .ok_or_else(|| io::Error::other("usage: slop node schedule weekly|glean"))?;
    match prepare(&config::home()?, job)? {
        None => Ok(format!("{job} paused or unconfigured")),
        Some(mut command) => Err(command.exec()),
    }
}
