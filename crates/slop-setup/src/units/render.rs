use super::*;

// Keep the shell source constant. The same guard runs at firing time on both platforms.
pub(super) const PAUSE: &str = concat!(
    r#"for d in "$HOME/.config/slop" "$HOME/.config/slopmeister"; do "#,
    r#"if [ -e "$d/$1-paused" ] || [ -L "$d/$1-paused" ]; then exit 0; fi; "#,
    r#"if [ -e "$d" ] || [ -L "$d" ]; then test -x "$d" || exit 1; fi; done; "#,
    r#"test -f "$HOME/.config/slopmeister/$1.json" || exit 0; "#,
    r#"exec "$HOME/.local/bin/slopmeister-weekly" "$1""#,
);

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub(super) fn plist(unit: &Unit, home: &str) -> String {
    if unit.name == "slop-cellar" {
        return include_str!("../../../../assets/home/launchd/local.vault-commit.plist.tmpl")
            .replace("$HOME", &xml(home));
    }
    let workstation = unit.part == hosts::Part::AgentHosts || unit.part == hosts::Part::Bots;
    let exe = format!("{home}/.local/share/slop/current/slop");
    let mut args = if unit.schedule == Schedule::Weekly {
        vec!["/bin/sh", "-c", PAUSE, "slop"]
    } else {
        vec![exe.as_str()]
    };
    args.extend(unit.args);
    let args = args
        .iter()
        .map(|arg| format!("<string>{}</string>", xml(arg)))
        .collect::<String>();
    let env = if workstation {
        format!(
            "<key>EnvironmentVariables</key><dict><key>PATH</key><string>{}/.local/bin:/opt/homebrew/opt/node@24/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string></dict>",
            xml(home)
        )
    } else {
        String::new()
    };
    let schedule = match unit.schedule {
        Schedule::Continuous => "<key>KeepAlive</key><true/>".into(),
        Schedule::EverySeconds(n) => format!("<key>StartInterval</key><integer>{n}</integer>"),
        Schedule::Daily(hours) => {
            let entries=hours.iter().map(|h|format!("<dict><key>Hour</key><integer>{h}</integer><key>Minute</key><integer>0</integer></dict>")).collect::<String>();
            format!("<key>StartCalendarInterval</key><array>{entries}</array>")
        }
        Schedule::Weekly => {
            let (day, hour, minute) = if unit.name == "slop-weekly" {
                (1, 8, 0)
            } else {
                (0, 20, 30)
            };
            format!(
                "<key>StartCalendarInterval</key><dict><key>Weekday</key><integer>{day}</integer><key>Hour</key><integer>{hour}</integer><key>Minute</key><integer>{minute}</integer></dict>"
            )
        }
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>Label</key><string>{}</string><key>ProgramArguments</key><array>{args}</array>{env}{schedule}</dict></plist>\n",
        unit.name
    )
}

pub(super) fn systemd(unit: &Unit) -> Vec<(String, String)> {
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
        Schedule::Weekly => {
            let when = if unit.name == "slop-weekly" {
                "Mon *-*-* 08:00:00"
            } else {
                "Sun *-*-* 20:30:00"
            };
            Some(format!("OnCalendar={when}\n"))
        }
    };
    let mut service = format!("[Service]\n{user}");
    let command = if matches!(unit.part, hosts::Part::AgentHosts | hosts::Part::Bots)
        && schedule.is_some()
    {
        service.push_str("Type=oneshot\nEnvironment=PATH=%h/.local/bin:/home/linuxbrew/.linuxbrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin\n");
        if unit.schedule == Schedule::Weekly {
            // The ':' prefix leaves shell variables untouched by systemd.
            format!(":/bin/sh -c '{PAUSE}' slop")
        } else {
            format!("\"{binary}\"")
        }
    } else {
        binary
    };
    service.push_str(&format!("ExecStart={command} {}\n", unit.args.join(" ")));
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
