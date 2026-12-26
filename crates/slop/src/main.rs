mod api;
mod remote;

use clap::{Arg, ArgAction, Command};
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

const NOTES_ALIAS: &str = "cellar is a permanent alias for mainframe.";

/// The allocator of musl holds one lock for all threads, which stalls parallel reads.
#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn add(
    parent: &mut Command,
    path: &'static [&'static str],
    flags: &'static [(&'static str, usize)],
) {
    let name = path[0];
    if parent.find_subcommand(name).is_none() {
        let next = std::mem::take(parent).subcommand(Command::new(name).subcommand_required(true));
        *parent = next;
    }
    let help = match (parent.get_name(), name) {
        ("slop", "quality" | "check") => Some(
            "Scan --root and outgoing history from origin/HEAD. Add --pr-text FILE to scan a PR. Use --inventory for leak checks alone.",
        ),
        ("mail", "bot-clear-push") => Some(
            "Verify --head (git rev-parse HEAD) and a clean --workspace before sending. --base requires an ancestor. --check-leak scans files and outgoing history from origin/HEAD.",
        ),
        ("ci", "watch") => Some(
            "Precheck of a bot automation for a GitHub repository without the Orca app. Exit 0 when others wrote, reviewed, merged or closed something, or when checks ended. Read the news with --seen. It writes only to watches/ in the current folder.",
        ),
        ("spine", "receipt") => Some(
            "In the proof session send tester or recheck with --candidate DIGEST --verdict pass|fail --evidence-file FILE. In the owner workspace pick up the same kind with --run RUN.",
        ),
        ("spine", "gate") => Some(
            "Run the pinned gate on the frozen candidate from its workspace. Use ikarus spine explain to inspect settings.",
        ),
        ("slop", "update") => Some(
            "Verify an attested CI build (--to DIGEST) or --signed FILE --revision SHA with FILE.sig. Add --trial for a signed trial. Unsigned --local PATH needs --allow-unsigned and desktop approval. --rollback restores the previous binary.",
        ),
        ("slop", "deliver") => Some(
            "Use --check for readiness across all members. Push the current member with --push-only or supply --title and --body-file for a PR.",
        ),
        ("meter", "census") => Some(
            "Count requests, prompts, usage limits and vault calls from --since to --until (exclusive). The stops field counts refused actions by cause and covers Claude only. The failures field counts known errors of agents by their text. Status 1 with counts means that a named source exists but could not be read.",
        ),
        ("improve", "run") => Some(
            "Try the change of a case folder in made-up copies, or compare an agreed change again. Post one question when the numbers are clearly better.",
        ),
        ("improve", "settle") => Some(
            "Take up the answer to the open question and say what comes next: wait, later, check or case.",
        ),
        ("improve", "status") => Some(
            "Show the switch, the limits, the file that changes them, the open change and past rounds.",
        ),
        ("improve", "suite") => Some(
            "Repeat real failures of agents in made-up projects with the texts, skills, settings and shell of --setup. Name single cases with --case, tries with --runs and a folder for the records with --keep.",
        ),
        ("serve", "board") => Some("Serve the Board on its own sockets or locally"),
        ("serve", "board-request") => Some("Relay one Board request"),
        ("serve", "board-notify") => Some("Deliver pending Board notices"),
        ("bloom", "build") => Some("Turn a file of words into one finished page"),
        ("serve", "holodeck") => Some("Serve the published hologram pages on loopback"),
        ("serve", "grove") => Some("Old name of serve holodeck, which installed services call"),
        ("op", _) => Some("Use the configured 1Password route"),
        ("action", "jira-read" | "asc-read" | "confluence-read") => {
            Some("Run a selected service read")
        }
        ("action", "jira-write" | "confluence-write") => Some("Native client only"),
        _ => None,
    };
    let parent_name = parent.get_name().to_owned();
    let node = parent.find_subcommand_mut(name).unwrap();
    if path.len() > 1 {
        return add(node, &path[1..], flags);
    }
    let slot = parent_name == "slot" && name == "up";
    let page = parent_name == "browser" && name == "run";
    let mut command = std::mem::take(node).subcommand_required(false).arg(
        Arg::new("operands")
            .num_args(0..)
            .trailing_var_arg(page)
            .allow_hyphen_values(page)
            .allow_negative_numbers(parent_name == "desktop")
            .value_parser(clap::value_parser!(OsString)),
    );
    if let Some(help) = help {
        command = command.about(help);
    }
    let after = match (parent_name.as_str(), name) {
        ("slop", "doctor") => Some("--cellar is a permanent alias for --mainframe."),
        ("action", "jira-read") => Some(
            "Supported options (see docs/service-actions.md):\n  \
             --backlog [--start N] [--limit N]\n  \
             --issue KEY [--related [links,children,parent]]\n  \
             --issues KEY,KEY,...\n  \
             --find [--text T] [--summary T] [--project KEY] [--component NAME] [--label NAME]\n         \
             [--status-category todo|in-progress|done] [--assignee me|none|USER]\n         \
             [--sprint ID|open] [--epic KEY] [--parent KEY] [--board ID] [--filter ID]\n         \
             [--keys KEY,...] [--linked-to KEY]\n         \
             [--order updated|created|priority|rank|key] [--start N] [--limit N]\n  \
             --projects [--start N] [--limit N]\n  \
             --boards [--project KEY] [--name T] [--start N] [--limit N]\n  \
             --sprints BOARD_ID [--state active|future|closed] [--start N] [--limit N]\n  \
             --permissions PROJECT_KEY",
        ),
        ("action", "confluence-read") => Some(
            "Supported options (see docs/service-actions.md):\n  \
             --page PAGE_ID_OR_URL\n  \
             --latest-edited\n  \
             --search TEXT [--start N] [--limit N]\n  \
             --title TEXT [--start N] [--limit N]\n  \
             --spaces [--start N] [--limit N]\n  \
             --pages-in-space SPACE [--start N] [--limit N]\n  \
             --children PAGE_ID [--start N] [--limit N]\n  \
             --permissions PAGE_ID",
        ),
        ("bloom", "build") => Some(slop_tools::api::BLOCKS),
        ("action", "asc-read") => Some(
            "Supported options (see docs/service-actions-asc.md), N from 1 to 50:\n  \
             --builds [--limit N]\n  \
             --feedback [--limit N]\n  \
             --releases [--limit N]",
        ),
        _ => None,
    };
    if let Some(after) = after {
        command = command.after_help(after);
    }
    if name == "launch" || slot {
        command = command.about("Start or recover a session").arg(
            Arg::new("native")
                .last(true)
                .num_args(0..)
                .allow_hyphen_values(true),
        );
    }
    let forwarded = if slot {
        slop_session::api::LAUNCH_FLAGS
    } else {
        &[]
    };
    for &(flag, arity) in flags.iter().chain(forwarded) {
        let action = if arity == 0 {
            ArgAction::SetTrue
        } else {
            ArgAction::Append
        };
        let mut arg = Arg::new(flag).long(flag).action(action).num_args(arity);
        if name == "doctor" && flag == "cellar" {
            arg = arg
                .long("mainframe")
                .alias("cellar")
                .value_name("mainframe");
        }
        if (name == "launch" || slot) && flag == "repin" {
            arg = arg.help(
                "Operator-ordered re-pin of the workspace tool, model, effort, support, end reviewer and gate on --redispatch",
            );
        }
        command = command.arg(arg);
    }
    *node = command;
}

/// The commands of a group in one line.
fn names(group: &Command) -> Option<String> {
    let names: Vec<_> = group.get_subcommands().map(Command::get_name).collect();
    // Agents look here for the way to read mail, which Orca has and this program has not.
    let more = match group.get_name() {
        "mail" => ". Read your mail with `orca orchestration check --run <own Run>`",
        _ => "",
    };
    (!names.is_empty()).then(|| format!("Commands: {}{more}", names.join(", ")))
}

/// The last group that the words name, without options.
fn deepest<'a>(root: &'a Command, words: &[String]) -> &'a Command {
    let mut group = root;
    for word in words.iter().filter(|w| !w.starts_with('-')) {
        match group.find_subcommand(word) {
            Some(found) => group = found,
            None => break,
        }
    }
    group
}

fn cli() -> Command {
    let mut root = Command::new("slop")
        .version(env!("SLOP_VERSION"))
        .subcommand_required(true)
        .arg(
            Arg::new("json")
                .long("json")
                .global(true)
                .action(ArgAction::SetTrue),
        );
    for &(groups, _, _) in api::MODULES {
        for &group in groups {
            for command in group {
                add(&mut root, command.path, command.flags);
            }
        }
    }
    // Agents read the first help only, so it names the commands of every group.
    for group in root.get_subcommands_mut() {
        // Existing workspace declarations use the original command and flag IDs.
        if group.get_name() == "cellar" {
            *group = std::mem::take(group)
                .name("mainframe")
                .alias("cellar")
                .long_about("mainframe manages shared notes and their history.")
                .after_help(NOTES_ALIAS);
        }
        if let Some(names) = names(group).filter(|_| group.get_about().is_none()) {
            *group = std::mem::take(group).about(names);
        }
    }
    // The help texts above are found by the first name.
    root.subcommand(Command::new("remote-stdio").about("Read one JSON request from standard input"))
        .after_help(NOTES_ALIAS)
        .name(slop_core::api::names::called())
}

fn main() -> ExitCode {
    let mut args: Vec<_> = std::env::args_os().collect();
    let alias = match Path::new(&args[0]).file_name().and_then(|s| s.to_str()) {
        Some("op") => Some("op"),
        Some("slop-cellar" | "slopmeister-vault") => Some("cellar"),
        Some("slop-prompt" | "slopmeister-prompt") => Some(
            if matches!(
                args.get(1).and_then(|s| s.to_str()),
                Some("show" | "answer")
            ) {
                "prompt"
            } else {
                "hook"
            },
        ),
        Some(alias @ ("decision-board" | "grove")) => {
            let path: &[&str] = match (alias, args.get(1).and_then(|s| s.to_str())) {
                ("decision-board", Some("request")) => &["serve", "board-request"],
                ("decision-board", Some("serve")) => &["serve", "board"],
                ("decision-board", Some("serve-local")) => &["serve", "board", "--local"],
                ("decision-board", Some("notify" | "sender")) => &["serve", "board-notify"],
                ("grove", Some("receive")) => &["bloom", "receive"],
                ("grove", Some("cleanup")) => &["bloom", "cleanup"],
                _ => return ExitCode::from(2),
            };
            args.splice(1..2, path.iter().map(OsString::from));
            None
        }
        _ => None,
    };
    if let Some(name) = alias {
        args.insert(1, name.into());
    }
    if let Some(code) = slop_cellar::api::run(&args[1..]) {
        return code;
    }
    if args.get(1).is_some_and(|a| a == "--json")
        && args.get(2).is_some_and(|a| a == "op" || a == "action")
    {
        args.remove(1);
    }
    let action_help = args.get(1).is_some_and(|a| a == "action")
        && args.get(2).is_some_and(|a| a != "op")
        && (matches!(args.get(3..), Some([h]) if h == "--help" || h == "-h")
            || matches!(
                args.get(3..),
                Some([p, _, h]) if p == "--plot" && (h == "--help" || h == "-h")
            ));
    if let Some("op" | "action") = args.get(1).and_then(|s| s.to_str())
        && args.len() > 2
        && args[2] != "--help"
        && args[2] != "-h"
        && !action_help
    {
        if args[1] == "action" && args[2] == "op" {
            eprintln!("ARGUMENTS_NOT_SUPPORTED");
            return ExitCode::from(2);
        }
        let (name, rest) = if args[1] == "op" {
            ("op", &args[2..])
        } else {
            (args[2].to_str().unwrap_or_default(), &args[3..])
        };
        return ExitCode::from(slop_secrets::api::run(name, rest).unwrap_or(78));
    }
    if args.len() == 2 && args[1] == "__inbox" {
        return match slop_session::api::bootstrap() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("task inbox unavailable: {error}");
                ExitCode::FAILURE
            }
        };
    }
    let words: Vec<String> = args[1..]
        .iter()
        .map_while(|a| a.to_str().map(str::to_owned))
        .collect();
    let mut root = cli();
    let parsed = root.try_get_matches_from_mut(args).unwrap_or_else(|e| {
        if e.kind() == clap::error::ErrorKind::InvalidSubcommand
            && let Some(names) = names(deepest(&root, &words))
        {
            let _ = e.print();
            eprintln!("\n{names}");
            std::process::exit(e.exit_code());
        }
        e.exit()
    });
    let mut matches = &parsed;
    let mut path = Vec::new();
    while let Some((name, child)) = matches.subcommand() {
        path.push(name);
        matches = child;
    }
    if path == ["remote-stdio"] {
        return remote::dispatch();
    }
    if let Some(code) = slop_serve::api::run(&path, matches) {
        return code;
    }
    if let Some(code) = slop_tools::api::run(&path, matches) {
        return code;
    }
    if let Some(code) = slop_session::api::run(&path, matches, slop_setup::api::workspace_tree) {
        return code;
    }
    if let Some(code) = slop_spine::api::run(
        &path,
        matches,
        slop_session::api::submit_proof,
        slop_session::api::replace_review_question,
    ) {
        return code;
    }
    if let Some(code) = slop_policy::api::run(&path, matches) {
        return code;
    }
    if let Some(code) = slop_setup::api::run(&path, matches, api::MODULES) {
        return code;
    }
    let name = path.join(" ");
    let raw =
        matches!(path[0], "hook" | "op" | "receive" | "collect") || name == "mainframe obsidian";
    if parsed.get_flag("json") && !raw {
        println!(
            "{}",
            serde_json::json!({"v":1,"ok":false,"exit_code":78,"error":"unavailable","command":name})
        );
    } else {
        eprintln!("ikarus {name} is unavailable in this build");
    }
    ExitCode::from(78)
}

#[test]
fn command_tree_is_consistent() {
    cli().debug_assert();
}
