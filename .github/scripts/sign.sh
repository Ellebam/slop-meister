#!/usr/bin/env bash
# Run only from trusted sources, outside the build processes.
set -euo pipefail
set +x
umask 077
# macOS Bash 3.2 can continue after a failed [[ ... ]] under set -e.
[[ $# == 3 && $1 =~ ^(trial|release)$ && $2 =~ ^[0-9a-f]{40}$ ]] || exit 1
# Each purpose has its own key, so that nothing signed for a trial passes as a release.
item=slop-signing/slop-release-signing
worker=
if [[ $1 == trial ]]; then
    item=Business/slop-trial-signing
    linux=x86_64-unknown-linux-gnu
    [[ $(uname -s) == Darwin ]] || exit 1
    if [[ ${SLOPMEISTER_SECRET_BROKER:-} == 1 && ${SLOPMEISTER_SESSION_WORKSPACE:-} == /* ]]; then
        # Recheck main after both builds, before asking for access.
        main=$(git ls-remote --exit-code https://github.com/Ellebam/ikarus.git refs/heads/main)
        [[ $main == "$2"$'\trefs/heads/main' ]] || { echo 'Trial commit no longer matches GitHub main.' >&2; exit 1; }
        worker=1
    else
        [[ -t 0 && -z ${SLOPMEISTER_SESSION_WORKSPACE+x}${SLOPMEISTER_SECRET_BROKER+x}${ORCA_TERMINAL_HANDLE+x} ]] || exit 1
    fi
else
    linux=x86_64-unknown-linux-musl
    if [[ $(uname -s) == Darwin && -t 0 && -z ${SLOPMEISTER_SESSION_WORKSPACE+x}${SLOPMEISTER_SECRET_BROKER+x}${ORCA_TERMINAL_HANDLE+x} ]]; then
        # The 1Password app asks the owner. An access token would answer instead.
        unset OP_SERVICE_ACCOUNT_TOKEN OP_CONNECT_HOST OP_CONNECT_TOKEN
    else
        [[ ${GITHUB_REF:-} == refs/tags/v* && ${GITHUB_EVENT_NAME:-} == push && $2 == "$GITHUB_SHA" ]] || exit 1
    fi
fi
key="$PWD/crates/slop-setup/src/update/$1.pub"
[[ -s $key ]] || { echo "The public $1 key is missing. See docs/releases.md." >&2; exit 1; }
if [[ $1 == release ]]; then
    # The signing job checks out only this script and the public key.
    mkdir "$3/package"
    if [[ -f LICENSE ]]; then
        cp LICENSE "$3/package/"
    else
        git show "$2:LICENSE" > "$3/package/LICENSE"
    fi
    printf '# Ikarus\n\nRun `./ikarus --version` to check the program.\n\nSee https://github.com/Ellebam/ikarus/blob/%s/docs/releases.md for installation and updates.\n' "$2" > "$3/package/README.md"
    # Keep workstation names and extended attributes out of both archives.
    export COPYFILE_DISABLE=1
    if tar --version | grep -q 'GNU tar'; then
        owner=(--numeric-owner --owner=0 --group=0)
    else
        owner=(--uid 0 --gid 0 --uname root --gname root)
    fi
    for target in aarch64-apple-darwin "$linux"; do
        install -m 755 "$3/ikarus-$target" "$3/package/ikarus"
        tar --format=ustar "${owner[@]}" -czf "$3/ikarus-$target.tar.gz" -C "$3/package" ikarus LICENSE README.md
    done
    rm -r "$3/package"
fi
cd "$3"
[[ ! -e signing.env && ! -L signing.env ]] || exit 1
printf 'SIGNING_KEY="op://%s/private key?ssh-format=openssh"\n' "$item" > signing.env
trap 'rm -f signing.env' EXIT
if [[ $worker ]]; then
    mac=ikarus-aarch64-apple-darwin
    for file in "$mac" "ikarus-$linux"; do
        [[ -f $file && ! -L $file && ! -e $file.sig && ! -L $file.sig ]] || exit 1
    done
    # These arguments also appear on the phone. Check the same bytes after the tap.
    hashes=$(/usr/bin/shasum -a 256 "$mac" "ikarus-$linux")
    printf '%s\n' "$hashes"
    /usr/bin/ssh-agent -t 30 op tier-two --reason "Sign and install Mac and Linux trial $2" \
        --require-home-assistant -- op run --env-file=signing.env -- /bin/bash -euc '
        set +x
        export -n SIGNING_KEY
        printf "%s\n" "$4" | /usr/bin/shasum -a 256 -c -
        printf "%s\n" "$SIGNING_KEY" | /usr/bin/ssh-add -q -t 30 -
        unset SIGNING_KEY
        for target in aarch64-apple-darwin "$3"; do
            file=ikarus-$target
            [[ -f $file && ! -L $file && ! -e $file.sig && ! -L $file.sig ]] || exit 1
            /usr/bin/ssh-keygen -Y sign -f "$2" -n "slop-trial-$target-$1" "$file"
        done
        printf "%s\n" "$4" | /usr/bin/shasum -a 256 -c -
    ' bash "$2" "$key" "$linux" "$hashes"
    exit 0
fi
# An agent scoped to this command lets ssh-keygen use the key without a key file.
/usr/bin/ssh-agent -t 30 /bin/bash -euc '
    op run --env-file=signing.env -- /bin/bash -euc '\''export -n SIGNING_KEY && printf "%s\n" "$SIGNING_KEY" | /usr/bin/ssh-add -q -t 30 -'\''
    for target in aarch64-apple-darwin "$4"; do
        file=ikarus-$target
        [[ -f $file && ! -L $file && ! -e $file.sig && ! -L $file.sig ]] || exit 1
        /usr/bin/ssh-keygen -Y sign -f "$3" -n "slop-$1-$target-$2" "$file"
        if [[ $1 == release ]]; then
            /usr/bin/ssh-keygen -Y sign -f "$3" -n "slop-archive-$target-$2" "$file.tar.gz"
        fi
    done
' bash "$1" "$2" "$key" "$linux"
