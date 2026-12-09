# Documentation

Start with the [quick start](../README.md#quick-start) to set up a workstation. Then follow the [shop search example](session-walkthrough.md) to see the plan, independent check and testing decision for one task.

## Contents

- [Get something done](#get-something-done)
- [Understand the pieces](#understand-the-pieces)
- [Find a procedure](#find-a-procedure)

## Get something done

| I need to… | Go here |
|---|---|
| Set up a workstation, diagnose a failed launch or tool, or update the tools | Tell an agent in the checkout, the [workstation skill](../src/skills/workstation/SKILL.md) runs it, see the [Quick start](../README.md#quick-start) |
| Command a configured remote host from the Mac or phone | [Remote dispatch](remote-dispatch.md) |
| Launch or resume a worker | [The dispatcher's first run](session-walkthrough.md#prepare-and-dispatch), then [the launcher procedure](../src/skills/plot-session/SKILL.md) |
| Stop, replace or recover a worker after a failed launch | [Launcher recovery](launcher-recovery.md) |
| Install selected home entries, the central policy and the memory switch-off | [Home install](home-install.md) |
| Set up Orca, its phone pairing and what agents may drive in it | [Orca onboarding](orca.md) |
| End or hand back a session | [Harvest](../src/skills/harvest/SKILL.md) |
| Remove a retired workspace or recover failed removal | [Workspace removal](workspace-removal.md) |
| Read or change GitLab issues, epics and merge requests | [GitLab through glab](gitlab.md) |
| Deploy Home Assistant approvals, Grove or the decision board on Linux | [Host services](../host/README.md) |
| Answer agent questions on one private page, also from the phone | [Decision board](board.md) |
| Name the machines of a setup and the one that runs each optional part | [The hosts file](agent-hosts.md#the-hosts-file) |
| Request a secret from an agent session, on either machine | [Secret requests in two tiers](1password-access.md) |
| Pass a secret to a command on another machine over SSH | [Remote secret consumers](1password-remote.md) |
| Sign a worker into a website | [Browser login](browser-login.md) |
| Find a 1Password item by title without reading values | [Item metadata search](1password-access.md#item-metadata) |
| Add a project | [Onboard a project](context-layer.md#onboard-a-project) |
| Prepare project secrets | [1Password integration](1password.md) |
| Run parallel stacks and independent checks | [Slots](slots.md) |
| Release a slot or recover a failed release | [Slot release](slot-release.md) |
| Start a dispatcher from a phone, or recover one after a restart | [Phone access on macOS and Ubuntu](phone-access.md) |
| Run sessions on a second Claude account, or switch and sign in from the phone | [Claude accounts](claude-accounts.md) |
| Set up another agent machine, or learn what every agent machine must do | [Agent machines](agent-hosts.md) |
| Run OpenCode as a worker | [OpenCode](opencode.md) |
| Publish a tested version | [Release maintenance](releases.md) |
| Run the Antigravity CLI (agy) with Gemini as a worker | [Antigravity CLI](agy.md) |
| See how each permission rule reaches agy | [agy rules](agy-rules.md) |
| Change configuration and check it | [Contributing](../CONTRIBUTING.md) |
| Choose checks, read failures or measure QA time | [Testing and evidence](testing.md) |
| Read the size limits the quality check enforces | [Size budgets](budgets.md) |
| Configure consent for Slopmeister and vault reviews | [Review consent](review-consent.md) |
| Maintain affected repository docs and vault knowledge | [Groom](../src/skills/groom/SKILL.md), during work, direct harvest or a scoped request |
| Start with a local vault, then save or recover changes | [Vault setup and history](vault-version-control.md) |
| Add optional Google Drive sync | [Document access and sync](drive-access.md) |
| See what CI runs or record a flaky test | [Test environments](testing-environments.md#flaky-tests) |
| Diagnose scheduled vault history | [Scheduled history](vault-history-scheduled.md) |
| Give the vault history applet access | [macOS vault history access](vault-history-macos.md) |
| Read and file mirrored documents or use Drive in the browser | [Document access](drive-access.md) |
| Find a command | [Taskfile](../Taskfile.yml), or `task --list-all` |

## Understand the pieces

The [review consent](review-consent.md), [issue ownership](issue-claims.md) and [selected service actions](service-actions.md) pages own their approval and recovery contracts. The [App Store Connect read action](service-actions-asc.md) page owns its key, profile and screenshot rules.

| Question | Read |
|---|---|
| Which modules own each command, and what may they import? | [Architecture](architecture.md) |
| What does the worker receive, and who acts on a task? | [Session walkthrough](session-walkthrough.md#what-the-worker-receives) and [project roles](../README.md#who-works-on-a-task) |
| What does each skill do, and who starts it? | [Skills index](skills.md) |
| What happens during a task? | [Session walkthrough](session-walkthrough.md) |
| What rules does a Slopmeister worker load? | [Rendered agreement](../dist/codex/plots/slopmeister.md) |
| What belongs in an issue or kickoff? | [Task briefs](contracts.md) |
| How does a plot find project knowledge? | [Context and ownership](context-layer.md) |
| How do sources become tool-specific files? | [Plot composition](plot-shape.md) |
| What does a launched session receive, and what may it run? | [The launcher](launcher.md) |
| Where are command decisions defined and enforced? | [Permission contract](permissions.md) |
| How are ports and resources kept apart? | [Slots](slots.md) |
| Who owns each part of an agent machine? | [Agent machines](agent-hosts.md) |
| Where are plots and the default, advanced and light models declared? | [Plot declarations](plot-shape.md#declaration) and [default models](../slopmeister/review/defaults.toml) |

## Find a procedure

The [skills index](skills.md) names every procedure, what it does, when it runs and who starts it.

> [!TIP]
> Returning to a task? Read its saved notes, find your step in the [working agreement](../plots/code/plot.md#the-spine), then open its procedure from the [skills index](skills.md). The notes carry the decisions already made.

[Testing environments](testing-environments.md) owns CI, workstation, real-session and temporary-fixture prerequisites.
