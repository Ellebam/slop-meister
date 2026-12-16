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
            "run slop onboard --step browser with a private profile directory",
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
            "open the agent profile with slop onboard --step browser",
        ));
    }
    Ok(())
}

fn job(home: &Path, dist: &Path, name: &str, plots: &str) -> io::Result<()> {
    if name.is_empty()
        || name.len() > 96
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b' ' | b'|' | b'-' | b'_'))
        || name.trim() != name
        || (name.eq_ignore_ascii_case("dispatcher") && name != "Dispatcher")
    {
        return Err(io::Error::other(
            "invalid bot name, use Dispatcher for the main bot",
        ));
    }
    let plots: Vec<_> = plots.split(',').map(str::trim).collect();
    if plots.iter().any(|id| {
        !render::safe_name(id) || !dist.join("claude/plots").join(format!("{id}.md")).is_file()
    }) {
        return Err(io::Error::other("select existing rendered plots"));
    }
    let templates = dist
        .parent()
        .ok_or_else(|| io::Error::other("missing workspace"))?
        .join("plots/home/orca/bots");
    install::parents(&templates, false)?;
    // Minimal workspaces can use the shipped defaults without copying the bot library.
    let load = |file: &str, fallback: &str| -> io::Result<String> {
        if !templates.try_exists()? {
            return Ok(fallback.to_owned());
        }
        String::from_utf8(crate::quality::read(&templates.join(file), false)?)
            .map_err(|_| io::Error::other("invalid bot template"))
    };
    let template = if name == "Dispatcher" {
        load(
            "dispatcher.md",
            include_str!("../../../../plots/home/orca/bots/dispatcher.md"),
        )?
    } else {
        load(
            "lead.md",
            include_str!("../../../../plots/home/orca/bots/lead.md"),
        )?
    };
    let shared = load(
        "bot.md",
        include_str!("../../../../plots/home/orca/bots/bot.md"),
    )?;
    let body = template
        .split_once("\n+++\n\n")
        .ok_or_else(|| io::Error::other("missing bot template header"))?
        .1
        .replace("example-app and example-client", &plots.join(", "))
        .replace("--managed-by bot:Lead", "--managed-by 'bot:Lead'")
        .replace("Lead", name);
    let text = format!("{body}\nManaged plots: {}.\n\n{shared}", plots.join(", "));
    let dir = Paths::new(home)?.overlay().join("bots").join(name);
    install::parents(&dir, true)?;
    let path = dir.join("SOUL.md");
    if path.try_exists()? {
        if crate::quality::read(&path, true)? == text.as_bytes() {
            return Ok(());
        }
        return Err(io::Error::other(
            "bot job already exists, review it before changing plots",
        ));
    }
    install::atomic(&path, text.as_bytes(), None)
}

fn ask(text: &str) -> io::Result<String> {
    eprint!("{text} ");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim().into())
}

pub(crate) fn run(args: &clap::ArgMatches) -> io::Result<String> {
    let home = config::home()?;
    let root = std::env::current_dir()?;
    let dist = root.join("dist");
    let step = args.get_one::<String>("step").map_or("all", String::as_str);
    if !matches!(step, "all" | "bots" | "browser" | "install") {
        return Err(io::Error::other("unknown onboarding step"));
    }
    let mut results = vec![];
    let interactive =
        !args.get_flag("headless") && io::stdin().is_terminal() && !args.get_flag("json");
    if step != "browser" {
        results.push(render::run(&root, false)?);
        if matches!(step, "all" | "bots") {
            if let Some(values) = args.get_many::<String>("bot") {
                let values = values.collect::<Vec<_>>();
                for pair in values.as_chunks::<2>().0 {
                    job(&home, &dist, pair[0], pair[1])?
                }
            } else if interactive {
                loop {
                    let name = ask(
                        "Which bot should manage plots? Use Dispatcher for the main bot. Enter to finish.",
                    )?;
                    if name.is_empty() {
                        break;
                    }
                    job(
                        &home,
                        &dist,
                        &name,
                        &ask("Which plots? Separate names with commas.")?,
                    )?;
                }
            }
            results.push("After bot creation repeat slop install. In a new chat ask each bot for its job and plots.".into());
        }
        if interactive {
            let preview = install::install(&home, &dist, true, None, None)?;
            eprintln!("{preview}");
            for path in preview
                .lines()
                .filter_map(|s| s.strip_prefix("preserve edited file, confirm selected reset for "))
                .filter(|p| p.ends_with("/SOUL.md"))
            {
                if ask(&format!(
                    "Back up and replace your edited {path}? Type yes to replace it."
                ))? == "yes"
                {
                    results.push(install::install(&home, &dist, false, Some(path), None)?);
                }
            }
        }
        results.push(install::install(&home, &dist, false, None, None)?);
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
    fs::write(dist.join("claude/plots/shop.md"), "shop").unwrap();
    job(&home, &dist, "Dispatcher", "shop").unwrap();
    assert!(job(&home, &dist, "dispatcher", "shop").is_err());
    let bot = home.join(".orca/bots/Dispatcher");
    fs::create_dir_all(&bot).unwrap();
    fs::write(bot.join("bot.json"), "{}").unwrap();
    let soul = bot.join("SOUL.md");
    fs::write(&soul, "Describe Dispatcher here").unwrap();
    install::install(&home, &dist, false, None, None).unwrap();
    assert!(
        fs::read_to_string(&soul)
            .unwrap()
            .contains("Managed plots: shop")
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
    fs::write(dist.join("claude/plots/test.md"), "test").unwrap();
    let templates = home.join("plots/home/orca/bots");
    fs::create_dir_all(&templates).unwrap();
    fs::write(
        templates.join("lead.md"),
        "+++\nplots=[]\n+++\n\n# Lead on call",
    )
    .unwrap();
    fs::write(templates.join("bot.md"), "shared wording").unwrap();
    job(&home, &dist, "Support", "test").unwrap();
    let job_path = Paths::new(&home)
        .unwrap()
        .overlay()
        .join("bots/Support/SOUL.md");
    let text = fs::read_to_string(job_path).unwrap();
    assert!(text.contains("Support on call") && text.contains("shared wording"));
    fs::write(templates.join("lead.md"), "incomplete").unwrap();
    assert!(job(&home, &dist, "Other", "test").is_err());
}
