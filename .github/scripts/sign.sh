#!/usr/bin/env bash
# Run only from trusted sources, outside the build processes.
set -euo pipefail
set +x
umask 077
# macOS Bash 3.2 can continue after a failed [[ ... ]] under set -e.
[[ $# == 3 && $1 =~ ^(trial|release)$ && $2 =~ ^[0-9a-f]{40}$ ]] || exit 1
vault=slop-signing
if [[ $1 == trial ]]; then
    linux=x86_64-unknown-linux-gnu
    [[ $(uname -s) == Darwin ]] || exit 1
    if [[ ${SLOPMEISTER_SECRET_BROKER:-} == 1 && ${SLOPMEISTER_SESSION_WORKSPACE:-} == /* ]]; then
        # Recheck main after both builds, before asking for access.
        main=$(git ls-remote --exit-code https://github.com/Ellebam/slop-meister.git refs/heads/main)
        [[ $main == "$2"$'\trefs/heads/main' ]] || { echo 'Trial commit no longer matches GitHub main.' >&2; exit 1; }
        vault=Business
    else
        [[ -t 0 && -z ${SLOPMEISTER_SESSION_WORKSPACE+x}${SLOPMEISTER_SECRET_BROKER+x}${ORCA_TERMINAL_HANDLE+x} ]] || exit 1
    fi
else
    linux=x86_64-unknown-linux-musl
    [[ ${GITHUB_REF:-} == refs/tags/v* && ${GITHUB_EVENT_NAME:-} == push && $2 == "$GITHUB_SHA" ]] || exit 1
fi
key="$PWD/crates/slop-setup/src/update/release.pub"
cd "$3"
[[ ! -e signing.env && ! -L signing.env ]] || exit 1
printf 'SIGNING_KEY="op://%s/slop-release-signing/private key?ssh-format=openssh"\n' "$vault" > signing.env
trap 'rm -f signing.env' EXIT
if [[ $vault == Business ]]; then
    mac=slop-aarch64-apple-darwin
    for file in "$mac" "slop-$linux"; do
        [[ -f $file && ! -L $file && ! -e $file.sig && ! -L $file.sig ]] || exit 1
    done
    # These arguments also appear on the phone. Check the same bytes after the tap.
    hashes=$(/usr/bin/shasum -a 256 "$mac" "slop-$linux")
    printf '%s\n' "$hashes"
    /usr/bin/ssh-agent -t 30 op tier-two --reason "Sign and install Mac and Linux trial $2" \
        --require-home-assistant -- op run --env-file=signing.env -- /bin/bash -euc '
        set +x
        export -n SIGNING_KEY
        printf "%s\n" "$4" | /usr/bin/shasum -a 256 -c -
        printf "%s\n" "$SIGNING_KEY" | /usr/bin/ssh-add -q -t 30 -
        unset SIGNING_KEY
        for target in aarch64-apple-darwin "$3"; do
            file=slop-$target
            [[ -f $file && ! -L $file && ! -e $file.sig && ! -L $file.sig ]] || exit 1
            /usr/bin/ssh-keygen -Y sign -f "$2" -n "slop-trial-$target-$1" "$file"
        done
        printf "%s\n" "$4" | /usr/bin/shasum -a 256 -c -
    ' bash "$2" "$key" "$linux" "$hashes"
    exit 0
fi
# An agent scoped to this command lets ssh-keygen use the key without a key file.
/usr/bin/ssh-agent -t 30 /bin/bash -euc '
    op run --env-file=signing.env -- /bin/bash -euc '\''printf "%s\n" "$SIGNING_KEY" | /usr/bin/ssh-add -q -t 30 -'\''
    for target in aarch64-apple-darwin "$4"; do
        file=slop-$target
        [[ -f $file && ! -L $file && ! -e $file.sig && ! -L $file.sig ]] || exit 1
        /usr/bin/ssh-keygen -Y sign -f "$3" -n "slop-$1-$target-$2" "$file"
    done
' bash "$1" "$2" "$key" "$linux"
