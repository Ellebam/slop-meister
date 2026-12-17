#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 || ! $1 =~ ^[0-9a-f]{40}$ ]]; then
    echo "usage: bash .github/scripts/hotfix.sh BASE_COMMIT_SHA" >&2
    exit 2
fi
status=$(git status --porcelain --untracked-files=normal)
if [[ -n $status ]]; then
    echo "Run the hotfix check in a clean checkout." >&2
    exit 1
fi

# Count both sides of moves. Git quotes unusual paths, which fail the allowlist.
changes=$(git diff --no-renames --name-only --no-relative "$1" HEAD --)
crate=
while IFS= read -r path; do
    if [[ ! $path =~ ^crates/(slop(-[a-z]+)?)/src/[a-zA-Z0-9_/-]+\.rs$ ]] ||
        [[ -n $crate && $crate != "${BASH_REMATCH[1]}" ]]; then
        echo "Hotfixes require Rust source changes in one crate. Use a regular PR." >&2
        exit 1
    fi
    crate=${BASH_REMATCH[1]}
done <<< "$changes"

exec cargo test --locked -p "$crate"
