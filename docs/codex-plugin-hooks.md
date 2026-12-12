# Codex plugin hook warnings

After a plugin changes, Orca can show `Codex SessionStart hook failed: plugin contents changed; hook approval required`. Other events can show the same warning. Codex skips the changed plugin hooks until you review them. The [home install](home-install.md) hooks keep working.

1. Start `codex` in a terminal and choose **Review hooks** on the startup screen. If you skip that screen, `/hooks` can still show a changed hook as trusted. Avoid **Trust all and continue**.
2. Open each affected event. Select the hook marked `modified`. Check the plugin under **Source** and what it runs under **Command**.
3. Only if you recognize the plugin and expect the command, press `t` for that hook. Repeat for each changed hook. Otherwise press Escape. To remove an unwanted plugin, use `codex plugin remove <plugin>@<marketplace>`.
4. Start a new chat and check that the warning is gone.
