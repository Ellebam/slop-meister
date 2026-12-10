#!/usr/bin/env bash
set -euo pipefail

# This identity is snapshot-only. Never inherit the dispatcher's SSH configuration or agent.
if [ "$(uname -s)" != Darwin ]; then
  echo 'Ikarus sender requires macOS' >&2
  exit 1
fi
ikarus_root=$(cd -- "$(dirname -- "$0")" && pwd)
ikarus_key="$HOME/.ssh/ikarus-sender"
if [ ! -f "$ikarus_key" ] || [ -L "$ikarus_key" ]; then echo 'Sender key unavailable' >&2; exit 1; fi
ikarus_owner_mode=$(/usr/bin/stat -f '%u %Lp' "$ikarus_key")
case "$ikarus_owner_mode" in "$(id -u) 600"|"$(id -u) 400") ;; *) echo 'Sender key permissions refused' >&2; exit 1 ;; esac
read -r ikarus_expected_type ikarus_expected_key _ < "$ikarus_root/sender.pub"
read -r ikarus_actual_type ikarus_actual_key _ <<< "$(/usr/bin/ssh-keygen -y -P '' -f "$ikarus_key")"
if [ "$ikarus_actual_type $ikarus_actual_key" != "$ikarus_expected_type $ikarus_expected_key" ]; then
  echo 'Sender identity differs from the approved public key' >&2
  exit 1
fi
ikarus_node=/opt/homebrew/bin/node
if [ ! -x "$ikarus_node" ]; then ikarus_node=/usr/local/bin/node; fi
exec "$ikarus_node" "$ikarus_root/collect.mjs" --continuous
