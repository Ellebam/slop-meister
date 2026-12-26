#!/bin/sh
# Re-arm bot monitoring after reboot and surface a reset only when the bot is protected.
set -eu

dir="${CLAUDE_PROJECT_DIR:-$PWD}"
slop="$HOME/.local/bin/slop"
[ -x "$slop" ] || exit 0
cd "$dir" || exit 0
case "${1:-}" in
  watch)
    [ -f .slopmeister-tmp/worker-watch/roster.json ] || exit 0
    "$slop" worker watch-ensure >/dev/null 2>&1 || true
    ;;
  compact)
    # A protected bot returns status 1 with the reason on stdout.
    out="$("$slop" redispatch bot --workspace "$PWD" 2>/dev/null)" || [ "$?" -eq 1 ] || exit 0
    case "$out" in
      *'"action": "protected"'*|*'"action":"protected"'*)
        retry='run slop redispatch bot'
        if [ "$(command -v ikarus)" -ef "$slop" ] && grep -qF '"Bash(ikarus ' .claude/settings.json 2>/dev/null; then
          retry='run ikarus redispatch bot'
        fi
        printf 'Bot compaction count passed the limit (> 20). At the end of a turn with no unanswered owner question, %s --workspace "$PWD" --questions-clear.\n' "$retry"
        ;;
    esac
    ;;
esac
