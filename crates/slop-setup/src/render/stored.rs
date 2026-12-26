//! A restart runs the stored program that started the worker, and that program reads the overlay of today.
//! It cannot be changed any more, so it is asked before a newer overlay goes live.

use crate::{gc::references, install::parents};
use rustix::process::getuid;
use slop_core::{hex, lock::Lock, names, paths::Paths, process, release::Digest, state};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const LIMIT: Duration = Duration::from_secs(30);
/// Each version carries this planet itself.
const PUBLIC: &str = "slopmeister";

/// Refuses an overlay that takes the restart from a worker which still has it with the live one. The notes name the
/// versions that have lost it already or could not be asked. They stop nothing.
pub(crate) fn check(paths: &Paths, overlay: &Path, live: &Path) -> io::Result<Vec<String>> {
    // Without an overlay a worker has only the public planets.
    let real = |path: &Path| match path.canonicalize() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        other => other.map(Some),
    };
    let (overlay, live) = (real(overlay)?, real(live)?);
    let mut notes = vec![];
    let mut found = BTreeSet::new();
    for record in state::records(&paths.state())? {
        match record {
            Ok(ws) => drop(found.insert(ws)),
            Err(e) => notes.push(format!("{e}. The version of its worker was not checked")),
        }
    }
    let mut versions = BTreeMap::<String, BTreeMap<String, Vec<String>>>::new();
    for ws in found {
        // A worker without its folder is finished.
        if ws
            .symlink_metadata()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            continue;
        }
        match references::worker(&ws) {
            Some((id, planet)) => {
                let name = ws.file_name().unwrap_or(ws.as_os_str());
                let name = name.to_string_lossy().escape_default().to_string();
                let planets = versions.entry(id).or_default();
                planets.entry(planet).or_default().push(name);
            }
            None => notes.push(format!(
                "cannot read the version that {ws:?} uses, so it was not checked"
            )),
        }
    }
    if versions.is_empty() {
        return Ok(notes);
    }
    // No clean-up removes a version while it answers. Without this folder all of them are gone.
    let _guard = if paths.data().try_exists()? {
        Some(Lock::releases(&paths.data(), true)?)
    } else {
        None
    };
    let mut refused = vec![];
    for (id, planets) in versions {
        let all = some(&planets.values().flatten().cloned().collect::<Vec<_>>());
        let Some(exe) = program(paths, &id) else {
            notes.push(format!(
                "the stored version of {all} is gone or changed, so it was not checked. \
                 A restart needs --redispatch --upgrade"
            ));
            continue;
        };
        // A program that also fails without this overlay says nothing about it.
        let early = ask(paths, &exe, None, PUBLIC, false)?.is_some();
        if early && let Some(why) = ask(paths, &exe, None, PUBLIC, true)? {
            let version = version(&exe);
            notes.push(format!(
                "version {version} of {all} cannot answer, so it was not checked, {why}"
            ));
            continue;
        }
        let mut taken = BTreeMap::<String, Vec<String>>::new();
        let (mut lost, mut reasons) = (vec![], BTreeSet::new());
        for (planet, workers) in planets {
            let Some(why) = ask(paths, &exe, overlay.as_deref(), &planet, early)? else {
                continue;
            };
            let before = if live == overlay {
                Some(why.clone())
            } else {
                ask(paths, &exe, live.as_deref(), &planet, early)?
            };
            if let Some(why) = before {
                lost.extend(workers);
                reasons.insert(why);
            } else {
                taken.entry(why).or_default().extend(workers);
            }
        }
        for (why, workers) in taken {
            refused.push(format!(
                "version {} of {} cannot read this overlay, {why}",
                version(&exe),
                workers.join(", ")
            ));
        }
        if !lost.is_empty() {
            notes.push(format!(
                "version {} of {} already cannot read the settings, {}. \
                 A restart needs --redispatch --upgrade",
                version(&exe),
                some(&lost),
                reasons.into_iter().collect::<Vec<_>>().join(" and ")
            ));
        }
    }
    if refused.is_empty() {
        return Ok(notes);
    }
    refused.push(
        "Nothing was changed. Correct the overlay, or restart these workers with --redispatch --upgrade. \
         Then run the same command again"
            .into(),
    );
    refused.extend(notes);
    Err(io::Error::other(refused.join("\n")))
}

/// Finished work often keeps its folder, so a note stays short.
fn some(workers: &[String]) -> String {
    match workers {
        [a, b, c, _, ..] => format!("{} workers, among them {a}, {b}, {c}", workers.len()),
        _ => workers.join(", "),
    }
}

/// The stored program, only when a restart would run it too.
fn program(paths: &Paths, id: &str) -> Option<PathBuf> {
    let digest = Digest::try_from(id.to_owned()).ok()?;
    let exe = paths.release(&digest);
    let m = exe.symlink_metadata().ok()?;
    (m.is_file()
        && m.uid() == getuid().as_raw()
        && m.mode() & 0o022 == 0
        && m.mode() & 0o100 != 0
        && exe.canonicalize().ok()? == exe
        && Digest::of(&exe).ok()? == digest)
        .then_some(exe)
}

fn version(exe: &Path) -> String {
    let mut cmd = Command::new(exe);
    let out = process::run(cmd.env_clear().arg("--version"), LIMIT, 4096);
    let text = out.map_or_else(|_| vec![], |out| out.stdout);
    let text = String::from_utf8_lossy(&text);
    let text = text.trim();
    let text = text.split_once(' ').map_or(text, |(_, version)| version);
    text.escape_default().take(80).collect()
}

/// Why this program cannot start a worker of the planet with the overlay. `plots show` renders with the same function
/// as a restart and checks every planet. The program gets an empty home of its own, so it neither sees nor changes the
/// real one.
///
/// Before 1.1.0 `plots show` reads only a folder. Such an `early` version renders with `install --diff` first.
fn ask(
    paths: &Paths,
    exe: &Path,
    overlay: Option<&Path>,
    planet: &str,
    early: bool,
) -> io::Result<Option<String>> {
    let home = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(paths.data())?;
    let root = home.path().canonicalize()?;
    let data = Paths::new(&root)?.data();
    // The program looks for an installed version. A file in a folder with its digest is one.
    let id = hex::sha256("probe");
    let release = data.join("releases").join(&id);
    parents(&release, true)?;
    fs::write(release.join("slop"), "probe")?;
    fs::set_permissions(release.join("slop"), fs::Permissions::from_mode(0o700))?;
    symlink(Path::new("releases").join(&id), data.join("current"))?;
    // Every version finds this folder. The older ones know no other name.
    let settings = root.join(".config").join(names::NAMES[0]);
    parents(&settings, true)?;
    let link = settings.join("overlay");
    if let Some(overlay) = overlay {
        symlink(overlay, link)?;
    } else if early {
        parents(&link, true)?;
        fs::write(link.join("rules.md"), "Rules")?;
        let roster = "version = 1\nglobal = \"rules.md\"\nshared = \"rules.md\"\nbots = []\n";
        fs::write(link.join("bots.toml"), roster)?;
    }
    let empty = root.join("empty");
    parents(&empty, true)?;
    let run = |args: &[&str], dir: &Path, plots: &Path| {
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .env_clear()
            .env("HOME", &root)
            .env("PATH", "/usr/bin:/bin")
            .env("PLOT_DECLARATIONS", plots)
            .current_dir(dir);
        let out = match process::run(&mut cmd, LIMIT, 1024 * 1024) {
            Ok(out) if out.code == 0 => return None,
            Ok(out) => out,
            Err(e) => return Some(e.to_string()),
        };
        let text = String::from_utf8_lossy(&out.stderr);
        let Some(line) = text.lines().rfind(|line| !line.trim().is_empty()) else {
            return Some(format!("exit code {} without a reason", out.code));
        };
        // The person knows the file in the overlay, not its place in this home.
        let after = |dir: &Path| Some(line.rsplit_once(&format!("{}/", dir.display()))?.1);
        let rendered = || Some(after(&data.join("dist"))?.split_once('/')?.1);
        let line = overlay
            .and_then(after)
            .or_else(rendered)
            .map_or_else(|| line.replace(&*root.to_string_lossy(), "~"), String::from);
        Some(line.chars().filter(|c| !c.is_control()).take(300).collect())
    };
    let mut plots = PathBuf::new();
    if early {
        // The preview needs more than this home has. The rendered folder tells that it read the overlay.
        let why = run(&["install", "--diff"], exe.parent().unwrap(), &plots);
        let dist = data.join("dist").read_dir().into_iter().flatten();
        let mut found = dist
            .filter_map(|e| Some(e.ok()?.path().join("plots")))
            .filter(|p| p.is_dir());
        match found.next() {
            Some(dir) => plots = dir,
            None => return Ok(Some(why.unwrap_or_else(|| "nothing rendered".into()))),
        }
    }
    Ok(run(&["plots", "show", planet], &empty, &plots))
}
