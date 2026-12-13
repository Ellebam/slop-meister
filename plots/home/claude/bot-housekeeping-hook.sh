#!/bin/sh
# Bot housekeeping hook for Claude Code bot folders.
# Replaces per-turn LLM calls to worker_status.py watch (reboot re-arm) and
# context_redispatch.py bot (post-compaction check past 20 compactions).
set -eu

mode="${1:-}"
dir="${CLAUDE_PROJECT_DIR:-$PWD}"
scripts="$HOME/.slopmeister/checkout/dist/claude/skills/plot-session/scripts"

case "$mode" in
  watch)
    [ -f "$dir/.slopmeister-tmp/worker-watch/roster.json" ] || exit 0
    [ -f "$scripts/worker_status.py" ] || exit 0
    (cd "$dir" && python3 "$scripts/worker_status.py" watch-ensure >/dev/null 2>&1) || true
    ;;
  compact)
    [ -f "$scripts/context_redispatch.py" ] || exit 0
    out="$(python3 "$scripts/context_redispatch.py" bot --workspace "$dir" 2>/dev/null || true)"
    case "$out" in
      *'"action": "protected"'*|*'"action":"protected"'*)
        printf 'Bot compaction count passed the limit (> 20). At the end of a turn with no unanswered owner question, run python3 %s/context_redispatch.py bot --workspace %s --questions-clear.\n' "$scripts" "$dir"
        ;;
    esac
    ;;
esac
exit 0
