# Codex plugin hook warnings

`Codex UserPromptSubmit hook failed: plugin contents changed; hook approval required` (also with another event name) comes from Codex, not Slopmeister or Orca. Codex ties plugin hook approval to a hash of the plugin folder and skips changed hooks until approved again. The [home install](home-install.md) hooks in `~/.codex/hooks.json` keep running.

During `task home:install`, Codex launches and `host-meter` runs, Slopmeister re-approves enabled hooks (and new events) of plugins that already have a saved approval in that Codex home, using Codex's own `config/batchWrite` and printing one line per approval. Never-approved plugins and turned-off hooks stay untouched, and a plugin event with a turned-off hook always needs manual approval after an update.

The risk is that harmful code in an update to an already-approved plugin runs with your user rights without manual review. Turn off a hook in Codex `/hooks` to stop that hook, or disable or remove the plugin with `codex plugin remove <plugin>@<marketplace>` to stop automatic approval for the plugin.

If a hook stays blocked, `bin/slopmeister workstation doctor` (`codex:plugin-hooks`) names the plugin, event, command and home. Run `codex` (`CODEX_HOME=<path>` if named), choose **Review hooks** (never **Trust all and continue**), press `t` or remove the plugin, then start a new chat because open chats keep old approvals.
