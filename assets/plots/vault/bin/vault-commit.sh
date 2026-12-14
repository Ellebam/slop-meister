#!/bin/bash
# Scheduled vault commit with a mass-deletion guard and a daily
# git bundle beside the synced vault so the history leaves the machine. See
# docs/vault-version-control.md.
set -uo pipefail
export PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
V="${SLOPMEISTER_VAULT:-$HOME/.slopmeister/vault}"
G="${VAULT_GIT_DIR:-$HOME/.vault-git/obsidian.git}"
LOG="${VAULT_LOG:-$HOME/.vault-git/vault-commit.log}"
LOCK="${VAULT_LOCK:-$HOME/.vault-git/bin/vault-lock.py}"
MAX_DEL_FILES=25
MAX_DEL_PCT=5

g() { git --git-dir="$G" --work-tree="$V" "$@"; }
log() { printf '%s %s\n' "$(date '+%F %T')" "$*" >> "$LOG"; }
notify() {
  [ "${VAULT_NOTIFY:-1}" = 0 ] && return 0
  if [ "$(uname -s)" = Linux ]; then
    notify-send --urgency=critical "Vault commit" "$1" >/dev/null 2>&1 || true
  else
    osascript -e "display notification \"$1\" with title \"Vault commit\"" >/dev/null 2>&1 || true
  fi
}

mac_alias() {
  local LC_ALL=C label='' file="$HOME/.config/slopmeister/host"
  [ -f "$file" ] && [ -r "$file" ] || return 1
  # EOF is expected. A NUL or a 34th byte means the whole file is not a valid alias.
  if IFS= read -r -d '' -n 34 label < "$file"; then
    return 1
  fi
  label=${label%$'\n'}
  [[ $label =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]] || return 1
  printf '%s' "$label"
}

# Launchd keeps no output of this job, so Git's own words and the lock helper's go to the log.
exec 2>>"$LOG"
[ -d "$G" ] || { log "no repository at $G"; exit 0; }
[ -x "$LOCK" ] || { log "no vault lock helper at $LOCK"; exit 0; }
if [ "${SLOPMEISTER_VAULT_LOCKED:-0}" != 1 ]; then
  exec "$LOCK" --git-dir "$G" --kind scheduled -- "$0"
fi
# macOS TCC blocks background processes from synced cloud folders. Git then sees an
# unreadable tree and reports nothing to commit, a silent no-op, so refuse to continue blind.
if ! ls "$V/_system" >/dev/null 2>&1; then
  log "NO ACCESS to the vault, grant Full Disk Access to ~/.vault-git/VaultCommit.app, see docs/vault-history-macos.md"
  notify "No access to the vault. Grant Full Disk Access to VaultCommit.app."
  exit 0
fi

if ! g add -A; then
  log "add failed, Git's message is above, see docs/vault-history-scheduled.md"
  notify "Add failed, see vault-commit.log"; exit 0
fi
if g diff --cached --quiet; then
  log "nothing to commit"
else
  tracked=$(g ls-files | wc -l | tr -d ' ')
  deleted=$(g diff --cached --name-only --diff-filter=D | wc -l | tr -d ' ')
  [ "$tracked" -gt 0 ] || tracked=1
  pct=$(( deleted * 100 / tracked ))
  if [ "$deleted" -gt "$MAX_DEL_FILES" ] || [ "$pct" -gt "$MAX_DEL_PCT" ]; then
    g reset -q
    log "SKIPPED, $deleted deletions ($pct% of $tracked) exceed the guard, inspect with vaultgit status"
    notify "Skipped, $deleted deletions staged. Inspect the vault before committing."
    # Bundle the history already committed even when this snapshot is skipped.
  elif g commit -q -m "Vault snapshot $(date '+%F %H:%M')"; then
    log "committed $(g rev-parse --short HEAD), $(g show --shortstat --format= HEAD | tail -1 | sed 's/^ *//')"
  else
    log "commit failed, Git's message is above, see docs/vault-history-scheduled.md"
    notify "Commit failed, see vault-commit.log"; exit 0
  fi
fi

# Daily bundle, written to a temp name and renamed so the sync never uploads a half-written
# file. It sits in the folder that holds the real vault, the link's own folder is not synced.
bundle_name=vault-history.bundle
case "${SLOPMEISTER_PLATFORM:-$(uname -s)}" in
  darwin|Darwin)
    if ! alias=$(mac_alias); then
      log 'bundle skipped, missing or invalid machine alias in ~/.config/slopmeister/host, see docs/agent-hosts.md'
      notify 'Bundle skipped. Set the local Mac alias. See vault-commit.log.'
      exit 0
    fi
    bundle_name="vault-history-$alias.bundle"
    ;;
esac
BUNDLE_DIR="$(cd -P "$V/.." && pwd)/Backups"
BUNDLE="$BUNDLE_DIR/$bundle_name"

# The bundle is the only copy of the history off this machine. A rebuilt repository must
# never replace it with a shorter one, so every head it holds has to be in a local ref.
# A bundle Git cannot read or that lists no head is kept too, nothing here can tell what it
# held.
holds_bundle_history() {
  local heads sha
  heads=$(g bundle list-heads "$BUNDLE") || return 1
  [ -n "$heads" ] || return 1
  for sha in $(printf '%s\n' "$heads" | cut -d' ' -f1); do
    [ -n "$(g for-each-ref --count=1 --contains "$sha" 2>/dev/null)" ] || return 1
  done
}

mkdir -p "$BUNDLE_DIR"
if [ -f "$BUNDLE" ] && [ -z "$(find "$BUNDLE" -mmin +1380 2>/dev/null)" ]; then
  exit 0
fi
if [ -f "$BUNDLE" ] && ! holds_bundle_history; then
  log "bundle kept, this repository does not hold the history in $BUNDLE, see docs/vault-history-scheduled.md"
  notify "Bundle kept, the repository does not hold its history. See vault-commit.log."
  exit 0
fi
tmp="$BUNDLE_DIR/.$bundle_name.tmp"
if g bundle create "$tmp" --all >/dev/null && mv -f "$tmp" "$BUNDLE"; then
  log "bundle written, $(du -h "$BUNDLE" | cut -f1)"
else
  rm -f "$tmp"
  log "bundle failed, Git's message is above, see docs/vault-history-scheduled.md"
  notify "Bundle failed, see vault-commit.log"
fi
