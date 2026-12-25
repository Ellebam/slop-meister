#!/bin/sh
# Fills a new folder with everything that a test session starts with, as plain files to edit.
set -eu
to=${1:?"name a new folder"}
binary=${2:-$(command -v ikarus)}
if [ -e "$to" ]; then
  echo "$to exists. Name a new folder, so that no edit is lost." >&2
  exit 1
fi
[ -d dist/claude/skills ] || { echo "Run ikarus render first." >&2; exit 1; }
mkdir -p "$to/bin"
cp dist/claude/CLAUDE.md "$to/CLAUDE.md"
cp dist/claude/plots/example-app.md "$to/system.md"
cp -R dist/claude/skills "$to/skills"
cp -R evals/shell "$to/shell"
cp "$binary" "$to/bin/ikarus"
# Hooks run outside the fence of a test, and the fence sets the permissions.
# The launcher gives a session the newer bash of Homebrew, see crates/slop-session/src/clients/command.rs.
shell=
for path in /opt/homebrew/bin/bash /usr/local/bin/bash; do
  [ -n "$shell" ] || [ ! -x "$path" ] || shell=$path
done
jq --arg shell "$shell" 'del(.hooks, .permissions) | if $shell == "" then . else .env.CLAUDE_CODE_SHELL = $shell end' \
  dist/claude/settings.json > "$to/settings.json"
