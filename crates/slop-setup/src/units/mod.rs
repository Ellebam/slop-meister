use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["node", "units"],
        flags: &[("check", 0)],
    },
    Command {
        path: &["node", "schedule"],
        flags: &[],
    },
];

use crate::{api::Module, config, install, quality::read};
use slop_core::{
    hosts,
    paths::Paths,
    process,
    units::{Account, Schedule, ServerRole, Unit},
};
use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

fn service(program: &str, args: &[&str]) -> io::Result<i32> {
    let output = process::run(
        std::process::Command::new(program).args(args),
        Duration::from_secs(5),
        65536,
    )?;
    if output.code == 124 {
        return Err(io::Error::other("service control timed out"));
    }
    Ok(output.code)
}

fn success(code: i32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("service control failed ({code})")))
    }
}

fn reload_mac(
    label: &str,
    path: &str,
    changed: bool,
    mut call: impl FnMut(&[&str]) -> io::Result<i32>,
    mut wait: impl FnMut(Duration),
) -> io::Result<()> {
    let domain = format!("gui/{}", rustix::process::getuid().as_raw());
    let job = format!("{domain}/{label}");
    match call(&["print", &job])? {
        113 => return success(call(&["bootstrap", &domain, path])?),
        0 => (),
        code => return success(code),
    }
    if !changed {
        return Ok(());
    }
    success(call(&["bootout", &job])?)?;
    for ms in [25, 50, 100, 200, 400, 800, 1000, 1000] {
        wait(Duration::from_millis(ms));
        match call(&["print", &job])? {
            113 => return success(call(&["bootstrap", &domain, path])?),
            0 => (),
            code => return success(code),
        }
    }
    Err(io::Error::other(format!(
        "launchd did not stop {label} in time. Start it again with: launchctl bootstrap {domain} {}",
        crate::update::shell_arg(Path::new(path))
    )))
}

fn validate(unit: &Unit) -> io::Result<()> {
    if !crate::render::safe_name(unit.name)
        || !unit.name.starts_with("slop-")
        || unit.args.is_empty()
        || !unit.args.iter().all(|arg| crate::render::safe_name(arg))
        || matches!(unit.schedule, Schedule::EverySeconds(0))
        || matches!(unit.schedule,Schedule::Daily(hours) if hours.is_empty() || hours.iter().any(|h|*h>23))
    {
        return Err(io::Error::other("invalid service declaration"));
    }
    Ok(())
}

mod render;
use render::{plist, systemd};

mod inspect;
pub(crate) mod schedule;

fn apply(
    home: &Path,
    jobs: &[inspect::Job],
    mac: bool,
    mut call: impl FnMut(&str, &[&str]) -> io::Result<i32>,
) -> io::Result<()> {
    // Removing a file does not unload the old schedule.
    let mut duplicates = vec![];
    for name in jobs.iter().filter_map(|j| j.conflict) {
        let loaded = if mac {
            let uid = rustix::process::getuid().as_raw();
            match call("/bin/launchctl", &["print", &format!("gui/{uid}/{name}")])? {
                113 => false,
                0 => true,
                code => return success(code),
            }
        } else {
            match call(
                "/usr/bin/systemctl",
                &["--user", "is-active", &format!("{name}.timer")],
            )? {
                3 | 4 => false,
                0 => true,
                code => return success(code),
            }
        };
        if loaded {
            duplicates.push(format!("{name}: duplicate loaded schedule"));
        }
    }
    if !duplicates.is_empty() {
        return Err(io::Error::other(duplicates.join("\n")));
    }
    for job in jobs {
        for change in &job.changes {
            install::atomic(
                &change.path,
                change.text.as_bytes(),
                change.before.as_deref(),
            )?;
        }
        if let Err(error) = activate(home, job, mac, &mut call) {
            // Otherwise a retry can mistake an old active job for the new schedule.
            for change in job.changes.iter().rev() {
                if let Err(restore) = change.restore() {
                    return Err(io::Error::other(format!(
                        "{error}, could not restore {}: {restore}",
                        change.path.display()
                    )));
                }
            }
            return Err(error);
        }
    }
    Ok(())
}

fn activate(
    home: &Path,
    job: &inspect::Job,
    mac: bool,
    call: &mut impl FnMut(&str, &[&str]) -> io::Result<i32>,
) -> io::Result<()> {
    let changed = !job.changes.is_empty();
    if mac {
        let path = home.join("Library/LaunchAgents").join(&job.target);
        reload_mac(
            job.label,
            &path.to_string_lossy(),
            changed,
            |args| call("/bin/launchctl", args),
            std::thread::sleep,
        )?;
    } else {
        let mut ctl = |args: &[&str]| {
            let mut flags = if job.user { vec!["--user"] } else { vec![] };
            flags.extend_from_slice(args);
            call("/usr/bin/systemctl", &flags)
        };
        let target = &job.target;
        if changed {
            success(ctl(&["daemon-reload"])?)?;
        }
        if changed || ctl(&["is-enabled", target])? != 0 {
            success(ctl(&["enable", target])?)?;
        }
        if changed {
            success(ctl(&["restart", target])?)?;
        } else if ctl(&["is-active", target])? != 0 {
            success(ctl(&["start", target])?)?;
        }
    }
    Ok(())
}

const fn weekly(name: &'static str, args: &'static [&'static str]) -> Unit {
    Unit {
        name,
        args,
        part: hosts::Part::Bots,
        feature: "core",
        account: Account::Agent,
        schedule: Schedule::Weekly,
    }
}

const WORKSTATION: &[Unit] = &[
    Unit {
        name: "slop-meter",
        args: &["meter", "run"],
        part: hosts::Part::AgentHosts,
        feature: "core",
        account: Account::Agent,
        schedule: Schedule::EverySeconds(120),
    },
    weekly("slop-weekly", &["node", "schedule", "weekly"]),
    weekly("slop-glean", &["node", "schedule", "glean"]),
];

pub(crate) fn run(modules: &[Module], check: bool) -> io::Result<String> {
    let home = config::home()?;
    let paths = Paths::new(&home)?;
    let cfg = config::load(&home)?;
    let mac = cfg!(target_os = "macos");
    let inventory = paths.config().join("hosts.json");
    let enabled = |feature: &str| {
        cfg.get(&format!("features.{feature}"))
            .and_then(|v| v.as_bool())
            == Some(true)
    };
    let local = |part| -> io::Result<bool> {
        let group = hosts::read(&inventory, part)?;
        Ok(!group.is_empty() && group.contains(&hosts::own(&paths.config().join("host"))?))
    };
    let agent = enabled("core") && local(hosts::Part::AgentHosts)?;
    let primary = agent && local(hosts::Part::Bots)?;
    let secondary = agent && !primary;
    let mut units = Vec::new();
    if agent {
        units.push(&WORKSTATION[0]);
        if primary {
            units.extend(&WORKSTATION[1..]);
        }
    }
    for unit in modules.iter().flat_map(|m| m.2) {
        let server = unit.account != Account::Agent
            || !matches!(unit.part, hosts::Part::AgentHosts | hosts::Part::Bots);
        if (server && !enabled("serve"))
            || !enabled(unit.feature)
            || (mac && unit.name == "slop-drive-cellar")
        {
            continue;
        }
        if local(unit.part)? {
            units.push(unit);
        }
    }
    let jobs = inspect::plan(&home, &units, mac, check, secondary)?;
    if !check {
        apply(&home, &jobs, mac, service)?;
    }
    Ok(format!("{} enabled units", jobs.len()))
}

#[test]
fn a_job_that_does_not_stop_is_named_with_its_start_command() {
    let error = reload_mac("slop-demo", "/u/a b.plist", true, |_| Ok(0), |_| ())
        .unwrap_err()
        .to_string();
    let domain = format!("gui/{}", rustix::process::getuid().as_raw());
    assert!(
        error.contains("slop-demo")
            && error.contains(&format!("launchctl bootstrap {domain} '/u/a b.plist'")),
        "{error}"
    );
}

#[test]
fn bounded_reload_preserves_launchd_order() {
    let mut calls = vec![];
    let mut codes = [0, 0, 0, 0, 113, 0].into_iter();
    reload_mac(
        "slop-demo",
        "test",
        true,
        |args| {
            calls.push(args[0].to_owned());
            Ok(codes.next().unwrap())
        },
        |_| {},
    )
    .unwrap();
    assert_eq!(
        calls,
        ["print", "bootout", "print", "print", "print", "bootstrap"]
    );
    calls.clear();
    reload_mac(
        "slop-demo",
        "test",
        false,
        |args| {
            calls.push(args[0].to_owned());
            Ok(0)
        },
        |_| {},
    )
    .unwrap();
    assert_eq!(calls, ["print"]);
    assert!(
        reload_mac(
            "slop-demo",
            "test",
            true,
            |args| {
                assert_ne!(args[0], "bootstrap");
                Ok(0)
            },
            |_| {}
        )
        .unwrap_err()
        .to_string()
        .contains("did not stop")
    );
}

#[test]
fn supplied_timer_has_separate_service() {
    let unit = &WORKSTATION[0];
    let files = systemd(unit);
    assert!(files[0].1.contains("slop\" meter run"));
    assert!(files[1].1.contains("OnUnitActiveSec=120"));
    let xml = plist(unit, "/a&b");
    assert!(xml.contains("/a&amp;b") && xml.contains("<integer>120</integer>"));
}

#[test]
#[cfg(target_os = "macos")]
#[ignore = "Run on the disposable Tart guest only"]
fn tart_twenty_reloads() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap().join("proof.plist");
    let label = format!("slop-proof-{}", std::process::id());
    let job = format!("gui/{}/{label}", rustix::process::getuid().as_raw());
    assert_eq!(service("launchctl", &["print", &job]).unwrap(), 113);
    let mut call = |args: &[&str]| service("launchctl", args);
    let result = (|| -> io::Result<()> {
        for n in 0..=20 {
            let duration = 30 + n / 2;
            let text = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>Label</key><string>{label}</string><key>ProgramArguments</key><array><string>/bin/sleep</string><string>{duration}</string></array><key>KeepAlive</key><true/></dict></plist>"#
            );
            let before = std::fs::read(&path).ok();
            let changed = before.as_deref() != Some(text.as_bytes());
            if changed {
                install::atomic(&path, text.as_bytes(), before.as_deref())?;
            }
            assert_eq!(changed, n % 2 == 0);
            reload_mac(
                &label,
                path.to_str().unwrap(),
                changed,
                &mut call,
                std::thread::sleep,
            )?;
            success(call(&["print", &job])?)?;
        }
        Ok(())
    })();
    let cleanup = call(&["bootout", &job]);
    result.unwrap();
    success(cleanup.unwrap()).unwrap();
}

#[cfg(test)]
mod tests;
