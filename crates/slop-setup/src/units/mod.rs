use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["node", "units"],
    flags: &[("check", 0)],
}];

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
    // A restart can wait for launchd's throttle interval before the job starts.
    let timeout = match args {
        ["kickstart", "-k", _] => Duration::from_secs(30),
        _ => Duration::from_secs(5),
    };
    let output = process::run(
        std::process::Command::new(program).args(args),
        timeout,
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
        return success(call(&["kickstart", "-k", &job])?);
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
    Err(io::Error::other("launchd did not stop in time"))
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

fn plist(unit: &Unit, exe: &str) -> String {
    let program = exe
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let args = unit
        .args
        .iter()
        .map(|arg| format!("<string>{arg}</string>"))
        .collect::<String>();
    let schedule = match unit.schedule {
        Schedule::Continuous => "<key>KeepAlive</key><true/>".into(),
        Schedule::EverySeconds(n) => format!("<key>StartInterval</key><integer>{n}</integer>"),
        Schedule::Daily(hours) => {
            let entries=hours.iter().map(|h|format!("<dict><key>Hour</key><integer>{h}</integer><key>Minute</key><integer>0</integer></dict>")).collect::<String>();
            format!("<key>StartCalendarInterval</key><array>{entries}</array>")
        }
        Schedule::Weekly => "<key>StartInterval</key><integer>604800</integer>".into(),
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>Label</key><string>{}</string><key>ProgramArguments</key><array><string>{program}</string>{args}</array>{schedule}</dict></plist>\n",
        unit.name
    )
}

fn systemd(unit: &Unit) -> Vec<(String, String)> {
    let (binary, user) = match unit.account {
        Account::Agent => ("%h/.local/share/slop/current/slop".into(), String::new()),
        Account::Server(role) => {
            let name = match role {
                ServerRole::Board => "board",
                ServerRole::Grove => "grove",
                ServerRole::Ikarus => "ikarus",
            };
            (
                format!("/opt/slop/roles/{name}/slop"),
                format!("User=slop-{name}\n"),
            )
        }
    };
    let schedule = match unit.schedule {
        Schedule::Continuous => None,
        Schedule::EverySeconds(n) => Some(format!("OnBootSec={n}\nOnUnitActiveSec={n}\n")),
        Schedule::Daily(hours) => Some(
            hours
                .iter()
                .map(|h| format!("OnCalendar=*-*-* {h:02}:00:00\n"))
                .collect(),
        ),
        Schedule::Weekly => Some("OnCalendar=weekly\n".into()),
    };
    let mut service = format!(
        "[Service]\n{user}ExecStart={binary} {}\n",
        unit.args.join(" ")
    );
    if schedule.is_none() {
        service.push_str("Restart=on-failure\n[Install]\nWantedBy=default.target\n")
    }
    let mut files = vec![(format!("{}.service", unit.name), service)];
    if let Some(timer) = schedule {
        files.push((
            format!("{}.timer", unit.name),
            format!("[Timer]\n{timer}Persistent=true\n[Install]\nWantedBy=timers.target\n"),
        ));
    }
    files
}

fn write(path: &Path, text: &str, check: bool) -> io::Result<bool> {
    install::parents(path.parent().unwrap(), false)?;
    let old = match read(path, false) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if old.as_deref() == Some(text.as_bytes()) {
        return Ok(false);
    }
    if check {
        return Err(io::Error::other(format!("{}: unit drift", path.display())));
    }
    install::atomic(path, text.as_bytes(), old.as_deref())?;
    Ok(true)
}

fn apply(home: &Path, unit: &Unit, check: bool) -> io::Result<()> {
    validate(unit)?;
    if cfg!(target_os = "macos") {
        if unit.account != Account::Agent {
            return Err(io::Error::other("server units require Linux"));
        }
        let path = home
            .join("Library/LaunchAgents")
            .join(format!("{}.plist", unit.name));
        let exe = home.join(".local/share/slop/current/slop");
        let changed = write(&path, &plist(unit, &exe.to_string_lossy()), check)?;
        if !check {
            reload_mac(
                unit.name,
                &path.to_string_lossy(),
                changed,
                |args| service("/bin/launchctl", args),
                std::thread::sleep,
            )?;
        }
    } else {
        let user = unit.account == Account::Agent;
        let base = if user {
            home.join(".config/systemd/user")
        } else {
            PathBuf::from("/etc/systemd/system")
        };
        let files = systemd(unit);
        for (name, body) in &files {
            write(&base.join(name), body, check)?;
        }
        if !check {
            let systemctl = |args: &[&str]| {
                let mut flags = if user { vec!["--user"] } else { vec![] };
                flags.extend_from_slice(args);
                success(service("/usr/bin/systemctl", &flags)?)
            };
            systemctl(&["daemon-reload"])?;
            let target = &files.last().unwrap().0;
            systemctl(&["enable", target])?;
            systemctl(&["restart", target])?;
        }
    }
    Ok(())
}

pub(crate) fn run(modules: &[Module], check: bool) -> io::Result<String> {
    let home = config::home()?;
    let paths = Paths::new(&home)?;
    let cfg = config::load(&home)?;
    let mut count = 0;
    for unit in modules.iter().flat_map(|m| m.2) {
        if cfg
            .get(&format!("features.{}", unit.feature))
            .and_then(|v| v.as_bool())
            != Some(true)
        {
            continue;
        }
        let hosts = hosts::read(&paths.config().join("hosts.json"), unit.part)?;
        if !hosts.is_empty() && hosts.contains(&hosts::own(&paths.config().join("host"))?) {
            apply(&home, unit, check)?;
            count += 1;
        }
    }
    Ok(format!("{count} enabled units"))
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
    assert_eq!(calls, ["print", "kickstart"]);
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
    let unit = Unit {
        name: "slop-test",
        args: &["meter", "run"],
        part: hosts::Part::AgentHosts,
        feature: "core",
        account: Account::Agent,
        schedule: Schedule::EverySeconds(120),
    };
    let files = systemd(&unit);
    assert!(files[0].1.contains("slop meter run"));
    assert!(files[1].1.contains("OnUnitActiveSec=120"));
    assert!(plist(&unit, "/a&b").contains("/a&amp;b"));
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
            let changed = write(&path, &text, false)?;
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
