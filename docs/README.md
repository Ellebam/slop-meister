# Documentation

What would you like to do? Pick a bed. You do not have to read the whole garden.

[I am new here](#i-am-new-here) · [Set up my computer](#set-up-my-computer) · [Give agents a task](#give-agents-a-task) · [Add my own project](#add-my-own-project) · [Decide what agents may do](#decide-what-agents-may-do) · [Answer and watch from anywhere](#answer-and-watch-from-anywhere) · [Fix something that is stuck](#fix-something-that-is-stuck) · [Change Slopmeister itself](#change-slopmeister-itself)

## I am new here

1. [What Slopmeister is and how to try it](../README.md) takes a few minutes.
2. [One session, start to finish](session-walkthrough.md) follows a search box from the first message to the merge.
3. [Orca and bots](orca.md) explains the chat in which you hand out the work.

Four words come up everywhere. A **bot** talks to you and starts agents. A **worker** is an agent with one task. A **plot** is the set of rules for one project. The **vault** is an optional folder of notes that every agent can read.

<picture>
  <source media="(max-width: 1099px)" srcset="../assets/who-is-who-phone.webp" width="420">
  <img src="../assets/who-is-who.webp" width="838" alt="The four words as a garden. The bot in the straw hat talks to you and starts agents. The worker waters one bed, it is an agent with one task. The bed with its rule sign is the plot, the rules for one project. The shed is the vault, an optional folder of notes.">
</picture>

## Set up my computer

The short way is [Try it](../README.md#try-it). Its last command starts the [setup procedure](../assets/skills/workstation/SKILL.md). It works only after `slop render`. These guides explain the parts.

The older `slop` command still does the same as `ikarus` in these guides, and a version from before the command `ikarus` knows only `slop`.

| I want to… | Guide |
|---|---|
| Install Slopmeister or update it | [Install or update from a release](releases.md#install-or-update-from-a-release) |
| See what goes into my home folder before it does | [Install the chosen home entries](home-install.md) |
| Know what a computer needs, or add a second one | [Agent machines](agent-hosts.md) |
| Add Google's Gemini models | [Antigravity](agy.md) |
| Try another agent tool | [OpenCode, experimental](opencode.md) |
| Use more than one Claude account | [Claude accounts](claude-accounts.md) |
| Run the optional services on Linux | [Host services](../host/README.md) |

## Give agents a task

| I want to… | Guide |
|---|---|
| Write a task that an agent understands | [Write a useful task brief](contracts.md) |
| Choose the tool and model for each role | [Roles and models](launcher.md#choose-the-tool-and-model-for-each-role) |
| Know what each skill does and who starts it | [Skills](skills.md) |
| See which agent owns an issue | [Issue ownership](issue-claims.md) |
| Run several copies of my app side by side | [Slots](slots.md) |
| Start agents on another computer | [Work on a remote agent host](remote-dispatch.md) |
| Repeat a job every week | [Weekly sessions](weekly-sessions.md) |
| Work with GitLab | [GitLab through glab](gitlab.md) |

## Add my own project

| I want to… | Guide |
|---|---|
| Add a project and its notes | [Onboard a project](context-layer.md#onboard-a-project) |
| Write the rules for a project | [Compose a plot](plot-shape.md) |
| Keep the history of my notes | [Save and recover vault notes](vault-version-control.md) |
| Save that history on a schedule | [Scheduled vault history](vault-history-scheduled.md) and [macOS access](vault-history-macos.md) |
| Share notes through Google Drive | [Document access](drive-access.md) |

## Decide what agents may do

| I want to… | Guide |
|---|---|
| Choose between full permission and ask first | [Permissions](permissions.md) |
| See how these rules look for Antigravity | [agy rules](agy-rules.md) |
| Decide which company may receive my code for a review | [Review consent](review-consent.md) |
| Let agents use a password without seeing it | [Secret requests](1password-access.md) and [their setup](1password-setup.md) |
| Give a project its own passwords | [Project secrets through 1Password](1password.md) |
| Use a password on another computer | [Remote secret consumers](1password-remote.md) |
| Let an agent sign in to a website | [Browser login](browser-login.md) and [browser profiles](browser-runtime.md) |
| Let agents read or write Jira and Confluence | [Service actions](service-actions.md) and [write actions](service-actions-native.md) |
| Let agents read App Store Connect | [App Store Connect](service-actions-asc.md) |

## Answer and watch from anywhere

| I want to… | Guide |
|---|---|
| Chat with my bot from my phone | [Phone access](phone-access.md) |
| Answer all open questions on one page | [Decision board](board.md) |
| Know what my answer allows | [What a board answer means](board-answers.md) |
| Approve one exact action with a button | [Board action buttons](board-actions.md) |
| Control who can use the board, or read its data | [Board access](board-access.md) and [data routes](board-data.md) |
| Watch my agents live | [Ikarus](../host/ikarus/README.md) |

## Fix something that is stuck

First ask your agent or run `ikarus doctor`. It lists what is missing or broken.

| What happens | Guide |
|---|---|
| An agent did not start, stopped or runs with old rules | [Launcher recovery](launcher-recovery.md) |
| Agents should continue by themselves after a long chat | [Automatic worker recovery](host-meter.md) |
| The folder of a finished task is still there | [Remove a retired workspace](workspace-removal.md) |
| A slot stays taken | [Release a slot](slot-release.md) |
| Codex warns about a changed plugin hook | [Codex plugin hook warnings](codex-plugin-hooks.md) |

## Change Slopmeister itself

Start with [Contributing](../CONTRIBUTING.md). It is short at the top.

| I want to… | Guide |
|---|---|
| Know which part does what | [Architecture](architecture.md) |
| Know what happens when an agent starts | [The launcher](launcher.md) and [native worker startup](launcher-native.md) |
| Run the tests | [Testing](testing.md) and [Rust tests](testing-rust.md) |
| Test with real agents, or know what runs where | [Session testing](testing-sessions.md) and [testing environments](testing-environments.md) |
| Keep instructions short enough | [Size budgets](budgets.md) |
| Publish a version | [Releases](releases.md) |
| List all tasks | [Taskfile](../Taskfile.yml), or run `task --list-all` |
