# Documentation

See [worker recovery on a timer](host-meter.md) for the optional service and [board access](board-access.md) for questions with images.

New to Slopmeister? Start with the [Getting started guide](../README.md#get-started) to set up your machine and Orca bots, then read the [shop search-box walkthrough](session-walkthrough.md) to watch one task travel from your first message to a tested merge.

## Contents

- [Start here](#start-here)
- [Get something done](#get-something-done)
- [Understand the pieces](#understand-the-pieces)
- [Find a procedure](#find-a-procedure)

## Start here

| Guide | What you will learn |
|---|---|
| [Overview & quick start](../README.md) | What Slopmeister is, how bots and workers fit together, and how to onboard a machine. |
| [One session, start to finish](session-walkthrough.md) | Watch a search-box task move through planning, independent review, local QA, and harvest. |
| [Orca & bots](orca.md) | Set up Orca, define manager bots in `assets/home/orca/bots/`, pair your phone, and use Agent Dashboard. |
| [Antigravity CLI (`agy`)](agy.md) | Add Google Gemini workers, read-only reviewers, and council grades alongside Claude Code and Codex. |
| [Skills index](skills.md) | Every shared procedure (`sow`, `implement`, `local-qa`, `deliver`, `harvest`, `council`, and more) in one table. |

## Get something done

### Setup, tools, and machines

| I need to… | Go here |
|---|---|
| Set up a workstation, diagnose a failed launch, or update tools | Say "onboard me" in the repo to run the [workstation skill](../assets/skills/workstation/SKILL.md) (see [Get started](../README.md#get-started)) |
| Install selected home files, command rules, and memory switch-off | [Home install](home-install.md) |
| Set up Orca, bots, phone pairing, and safe agent controls | [Orca & bots](orca.md) |
| Set up Antigravity (`agy`) with Gemini models | [Antigravity CLI (`agy`)](agy.md) and [agy permission rules](agy-rules.md) |
| Run OpenCode as an experimental worker | [OpenCode](opencode.md) |
| Add a second workstation or check machine prerequisites | [Agent machines](agent-hosts.md) |
| Name your machines and assign optional host services | [The hosts file](agent-hosts.md#the-hosts-file) |
| Review a changed Codex plugin hook | [Plugin hook warnings](codex-plugin-hooks.md) |
| Manage multiple Claude accounts or sign in from the phone | [Claude accounts](claude-accounts.md) |
| Talk to bots or inspect workers from your phone | [Phone access on macOS and Ubuntu](phone-access.md) |

### Running tasks and workspaces

| I need to… | Go here |
|---|---|
| Launch or manage workers through a bot (or directly) | [Walkthrough](session-walkthrough.md#start-a-task) and [the launcher skill](../assets/skills/plot-session/SKILL.md) |
| Launch and inspect workers on a paired remote machine | [Remote dispatch](remote-dispatch.md) |
| Stop, replace, reload rules in, or recover a worker | [Launcher recovery](launcher-recovery.md) |
| Run parallel app stacks and isolated ports | [Slots](slots.md) and [Slot release](slot-release.md) |
| End or hand back a session cleanly | [Harvest](../assets/skills/harvest/SKILL.md) |
| Remove a retired worktree or recover failed cleanup | [Workspace removal](workspace-removal.md) |
| Run scheduled weekly recaps or dependency updates | [Weekly sessions](weekly-sessions.md) |
| Read or update GitLab issues, epics, and merge requests | [GitLab through glab](gitlab.md) |

### Secrets, browsers, approvals, and Linux services

| I need to… | Go here |
|---|---|
| Request 1Password secrets in two tiers from a session | [Secret requests](1password-access.md) and [Secret setup](1password-setup.md) |
| Prepare a project's 1Password references and Task targets | [Project secrets through 1Password](1password.md) |
| Pass a secret to a command on another host over SSH | [Remote secret consumers](1password-remote.md) |
| Sign a worker into a website in an isolated Chrome profile | [Browser login](browser-login.md) and [Browser runtime](browser-runtime.md) |
| Find a 1Password item title without reading its value | [Item metadata search](1password-access.md#item-metadata) |
| Deploy Home Assistant approvals, Grove, the decision board or Ikarus on Linux | [Host services](../host/README.md) |
| Answer agent questions on one private page | [Decision board](board.md) and [Board action buttons](board-actions.md) |
| Learn what a board answer orders, or build a page that reads the board | [Board answers](board-answers.md) and [Board data routes](board-data.md) |
| Watch your agent sessions live and answer board questions in Decisions | [Ikarus](../host/ikarus/README.md) |

### Projects, vault, and contributing

| I need to… | Go here |
|---|---|
| Add a new project (plot) | [Onboard a project](context-layer.md#onboard-a-project) |
| Start a local Markdown vault and enable Git history | [Vault version control](vault-version-control.md) |
| Sync a vault or read Google Drive documents | [Drive access](drive-access.md) |
| Diagnose scheduled vault commits or macOS access | [Scheduled history](vault-history-scheduled.md) and [macOS vault access](vault-history-macos.md) |
| Keep repo docs and vault notes tidy | [Groom](../assets/skills/groom/SKILL.md) |
| Configure review consent for Claude, Codex, and `agy` | [Review consent](review-consent.md) |
| Contribute changes, run checks, or cut a release | [Contributing](../CONTRIBUTING.md), [Testing](testing.md), and [Releases](releases.md) |
| Check size limits or CI/workstation test boundaries | [Size budgets](budgets.md), [Testing environments](testing-environments.md), and [Session testing](testing-sessions.md) |
| List all Task commands | [Taskfile](../Taskfile.yml), or run `task --list-all` |

## Understand the pieces

Additional reference contracts cover [review consent](review-consent.md), [issue ownership](issue-claims.md), [selected service actions](service-actions.md), [native write actions](service-actions-native.md), and [App Store Connect reads](service-actions-asc.md).

| Question | Read |
|---|---|
| Which crate owns each command and what can it use? | [Architecture](architecture.md) |
| Which daily tools are required or optional, and how are they installed? | [Workstation tool catalog](../assets/workstation-tools.toml) |
| What does a worker receive, and how do bots and workers share work? | [Session walkthrough](session-walkthrough.md#what-the-worker-receives) and [Who works on a task](../README.md#who-works-on-a-task) |
| What does each skill do, and who starts it? | [Skills index](skills.md) |
| What rules does a Slopmeister worker load? | [Render and inspect the agreement](testing-rust.md#stage-the-rust-workspace) |
| What belongs in a GitHub issue versus a kickoff brief? | [Task briefs](contracts.md) |
| How does a plot route workers to project knowledge? | [Context and ownership](context-layer.md) |
| How do plot fragments compile into tool-specific files? | [Plot composition](plot-shape.md) |
| What does the launcher prepare, and how does each tool start? | [The launcher](launcher.md) and [Native worker startup](launcher-native.md) |
| Where are command permissions defined and enforced? | [Permission contract](permissions.md) |
| Where are plots and default, advanced, and light models declared? | [Plot declarations](plot-shape.md#declaration) and [default models](../assets/spine.toml) |

## Find a procedure

The [skills index](skills.md) lists every shared skill, what it does, when it runs, and who invokes it.

> [!TIP]
> Returning to an in-progress task? Open its root `*-NOTES.md` file, find your current step in the [spine](../assets/plots/code/plot.md#the-spine), and jump straight to that procedure in the [skills index](skills.md). Your notes carry the decisions already made.
