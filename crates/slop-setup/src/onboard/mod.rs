use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["onboard"],
    flags: &[
        ("headless", 0),
        ("adopt-existing", 0),
        ("step", 1),
        ("bot", 2),
    ],
}];

use crate::{config, install, render};
use slop_core::{paths::Paths, process};
use std::{
    io::{self, IsTerminal, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};

const PROFILE: &str = ".local/state/slopmeister/browsers/agent";
const CHROME: &str = if cfg!(target_os = "macos") {
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
} else {
    "/opt/google/chrome/chrome"
};

pub(crate) fn browser(home: &Path, apply: bool) -> io::Result<()> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    if !data.is_absolute() || install::parents(&data, false).is_err() {
        return Err(io::Error::other(
            "set XDG_DATA_HOME to an absolute directory without links",
        ));
    }
    let page = data.join("slopmeister/playwright/node_modules/@playwright/cli/playwright-cli.js");
    if !page.is_file() {
        return Err(io::Error::other(
            "run task browser:install for the pinned page tool",
        ));
    }
    if !Path::new(CHROME).is_file() {
        return Err(io::Error::other("install Google Chrome"));
    }
    let profile = home.join(PROFILE);
    install::parents(&profile, apply)?;
    if !profile.symlink_metadata().is_ok_and(|m| {
        m.is_dir() && m.mode() & 0o777 == 0o700 && m.uid() == rustix::process::getuid().as_raw()
    }) {
        return Err(io::Error::other(
            "run ikarus onboard --step browser with a private profile directory",
        ));
    }
    if apply {
        let mut chrome = std::process::Command::new(CHROME);
        chrome
            .env_clear()
            .env("HOME", home)
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--headless",
                "--disable-sync",
                "--disable-background-networking",
                "--no-first-run",
                "--dump-dom",
                "data:text/html,<p>slop-ready</p>",
            ]);
        let result = process::run(&mut chrome, Duration::from_secs(30), 65536)?;
        if result.code != 0
            || !String::from_utf8_lossy(&result.stdout).contains("<p>slop-ready</p>")
        {
            return Err(io::Error::other("browser smoke failed, check Chrome"));
        }
    }
    if !profile.join("Default/Preferences").is_file() {
        return Err(io::Error::other(
            "open the agent profile with ikarus onboard --step browser",
        ));
    }
    Ok(())
}

mod adopt;
mod bots;
use bots::job;

pub(crate) fn ask(text: &str) -> io::Result<String> {
    eprint!("{text} ");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim().into())
}

pub(crate) fn run(args: &clap::ArgMatches) -> io::Result<String> {
    let home = config::home()?;
    if args.get_flag("adopt-existing") {
        return adopt::run(&home, args);
    }
    let root = std::env::current_dir()?;
    let dist = root.join("dist");
    let step = args.get_one::<String>("step").map_or("all", String::as_str);
    if !matches!(step, "all" | "bots" | "browser" | "install") {
        return Err(io::Error::other("unknown onboarding step"));
    }
    let mut results = vec![];
    let mut checks = vec![];
    let interactive =
        !args.get_flag("headless") && io::stdin().is_terminal() && !args.get_flag("json");
    if step != "browser" {
        results.push(render::run(&root, false).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                io::Error::other(format!("{e}, run this in your slop-meister folder"))
            } else {
                e
            }
        })?);
        if matches!(step, "all" | "bots") {
            if let Some(values) = args.get_many::<String>("bot") {
                let values = values.collect::<Vec<_>>();
                for pair in values.as_chunks::<2>().0 {
                    job(&home, &dist, pair[0], pair[1], false)?
                }
            } else if interactive {
                loop {
                    let name = ask(
                        "Which bot should manage planets? Use Dispatcher for the main bot. Enter to finish.",
                    )?;
                    if name.is_empty() {
                        break;
                    }
                    job(
                        &home,
                        &dist,
                        &name,
                        &ask("Which planets? Separate names with commas.")?,
                        true,
                    )?;
                }
            }
            checks = bots::instructions(&home, &root, interactive)?;
        }
        if interactive {
            eprintln!("{}", install::install(&home, &dist, true, None, None)?);
        }
        results.push(install::apply_selection(
            &home,
            &dist,
            false,
            None,
            None,
            &[],
            interactive,
        )?);
        if !checks.is_empty() {
            results.push("After bot creation repeat ikarus install.".into());
            results.extend(checks);
        }
    }
    if matches!(step, "all" | "browser") {
        browser(&home, true)?;
        results.push("agent-browser: ok".into());
    }
    Ok(results.join("\n"))
}

#[test]
fn jobs_survive_creation_order_and_custom_souls() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let dist = home.join("dist");
    fs::create_dir_all(dist.join("claude/plots")).unwrap();
    fs::create_dir_all(dist.join("claude/skills")).unwrap();
    fs::create_dir_all(home.join("plots/shop")).unwrap();
    fs::create_dir_all(home.join("plots/home")).unwrap();
    fs::create_dir_all(dist.join("claude/skills")).unwrap();
    fs::write(home.join("plots/shop/plot.toml"), "[plot]").unwrap();
    fs::write(home.join("plots/home/global.md"), "rules").unwrap();
    fs::write(dist.join("claude/plots/shop.md"), "shop").unwrap();
    job(&home, &dist, "Dispatcher", "shop", false).unwrap();
    assert!(job(&home, &dist, "dispatcher", "shop", false).is_err());
    let bot = home.join(".orca/bots/Dispatcher");
    fs::create_dir_all(&bot).unwrap();
    fs::write(bot.join("bot.json"), "{}").unwrap();
    let soul = bot.join("SOUL.md");
    fs::write(&soul, "Describe Dispatcher here").unwrap();
    install::install(&home, &dist, false, None, None).unwrap();
    assert!(
        fs::read_to_string(&soul)
            .unwrap()
            .contains("Managed planets: shop")
    );
    fs::write(&soul, "mine").unwrap();
    install::install(&home, &dist, false, None, None).unwrap();
    assert_eq!(fs::read_to_string(&soul).unwrap(), "mine");
}

#[test]
fn jobs_use_the_checkout_templates_at_runtime() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let dist = home.join("dist");
    fs::create_dir_all(dist.join("claude/plots")).unwrap();
    fs::create_dir_all(home.join("plots/test")).unwrap();
    fs::create_dir_all(home.join("plots/home")).unwrap();
    fs::create_dir_all(dist.join("claude/skills")).unwrap();
    fs::write(home.join("plots/test/plot.toml"), "[plot]").unwrap();
    fs::write(home.join("plots/home/global.md"), "rules").unwrap();
    fs::write(dist.join("claude/plots/test.md"), "test").unwrap();
    let templates = home.join("plots/home/orca/bots");
    fs::create_dir_all(&templates).unwrap();
    fs::write(
        templates.join("lead.md"),
        "+++\nplots=[]\n+++\n\n# Lead on call",
    )
    .unwrap();
    fs::write(templates.join("bot.md"), "shared wording").unwrap();
    job(&home, &dist, "Support", "test", false).unwrap();
    let job_path = Paths::new(&home)
        .unwrap()
        .overlay()
        .join("bots/Support/SOUL.md");
    let text = fs::read_to_string(job_path).unwrap();
    assert!(text.contains("Support on call") && !text.contains("shared wording"));
    let manifest = config::bots::load(&home, &home).unwrap().unwrap();
    assert!(manifest.bots[0].soul.contains("shared wording"));
    fs::write(templates.join("lead.md"), "incomplete").unwrap();
    assert!(job(&home, &dist, "Other", "test", false).is_err());
}
