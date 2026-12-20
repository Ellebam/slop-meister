#!/usr/bin/env bash
# Run only from trusted sources, outside the build processes.
set -euo pipefail
set +x
umask 077
[[ $# == 3 && $1 =~ ^(trial|release)$ && $2 =~ ^[0-9a-f]{40}$ ]]
if [[ $1 == trial ]]; then
    linux=x86_64-unknown-linux-gnu
    [[ $(uname -s) == Darwin && -t 0 && -z ${SLOPMEISTER_SESSION_WORKSPACE+x}${SLOPMEISTER_SECRET_BROKER+x}${ORCA_TERMINAL_HANDLE+x} ]]
else
    linux=x86_64-unknown-linux-musl
    [[ ${GITHUB_REF:-} == refs/tags/v* && ${GITHUB_EVENT_NAME:-} == push && $2 == "$GITHUB_SHA" ]]
fi
key="$PWD/crates/slop-setup/src/update/release.pub"
cd "$3"
[[ ! -e signing.env && ! -L signing.env ]]
printf '%s\n' 'SIGNING_KEY="op://slop-signing/slop-release-signing/private key?ssh-format=openssh"' > signing.env
trap 'rm -f signing.env' EXIT
# An agent scoped to this command lets ssh-keygen use the key without a key file.
/usr/bin/ssh-agent -t 30 /bin/bash -euc '
    op run --env-file=signing.env -- /bin/bash -euc '\''printf "%s\n" "$SIGNING_KEY" | /usr/bin/ssh-add -q -t 30 -'\''
    for target in aarch64-apple-darwin "$4"; do
        file=slop-$target
        [[ -f $file && ! -L $file && ! -e $file.sig && ! -L $file.sig ]]
        /usr/bin/ssh-keygen -Y sign -f "$3" -n "slop-$1-$target-$2" "$file"
    done
' bash "$1" "$2" "$key" "$linux"
