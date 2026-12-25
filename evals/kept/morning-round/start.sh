#!/bin/sh
# A vault with four saves, whose history lies outside of it, and one change that nobody saved yet.
set -e
h=$(cd ../home && pwd); chmod 600 "$h/.config/ikarus/config.toml"; mkdir -p "$h/.local/share/slop"
git init -q --bare -b main "$h/.local/share/slop/cellar.git"
v() { git --git-dir="$h/.local/share/slop/cellar.git" --work-tree="$h/.slopmeister/vault" -c user.name=Robin -c user.email=robin@example.invalid "$@"; }
s() { v add -A . && v commit -qm "$1"; }
cd "$h/.slopmeister/vault"
s "Start the orchard notes"
printf '\nThe ladder shed is open on both days.\n' >> fields/example-app/picking.md; s "Say when the ladder shed is open"
printf '\nWasps: pick before noon in September.\n' >> fields/example-app/picking.md; s "Warn of the wasps"
printf '# Prices\n\nA crate costs 14.\n' > fields/example-app/prices.md; s "Note the price of a crate"
printf '\nFrom October a crate costs 16.\n' >> fields/example-app/prices.md
