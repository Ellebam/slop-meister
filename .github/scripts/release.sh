#!/usr/bin/env bash
# Use a reviewed checkout on the Mac. CI never gets workstation access.
set -euo pipefail
umask 077
# macOS Bash 3.2 can continue after a failed [[ ... ]] under set -e.
export COPYFILE_DISABLE=1 LC_ALL=C
if [[ $# != 3 || ! $3 =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]]; then
    echo 'Usage: release.sh --try main|PR_NUMBER|WORKER_MAIN_SHA SSH_ALIAS  or  release.sh TAG RUN_ID SSH_ALIAS' >&2
    exit 2
fi
host=$3
repo=Ellebam/slop-meister
[[ $(uname -sm) == 'Darwin arm64' ]] || exit 1
worker=
if [[ ${SLOPMEISTER_SECRET_BROKER:-} == 1 && ${SLOPMEISTER_SESSION_WORKSPACE:-} == /* ]]; then
    # The tag form needs the owner's yes for the version. Its own checks below apply to every caller.
    [[ $1 != --try || ($2 =~ ^[0-9a-f]{40}$ &&
        $(git ls-remote --exit-code "https://github.com/$repo.git" refs/heads/main) == "$2"$'\trefs/heads/main') ]] || {
        echo 'Worker trial expected the full commit on GitHub main.' >&2
        exit 1
    }
    worker=1
elif [[ ! -t 0 || -n ${SLOPMEISTER_SECRET_BROKER+x}${SLOPMEISTER_SESSION_WORKSPACE+x}${ORCA_TERMINAL_HANDLE+x} ]]; then
    echo 'Use an operator terminal or a launched worker on the Mac.' >&2
    exit 1
fi
mac=slop-aarch64-apple-darwin
linux=slop-x86_64-unknown-linux-musl
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
route="$HOME/.ssh/slopmeister-remote.conf"
awk -v host="$host" '
    { sub(/#.*/, ""); gsub(/=/, " ") }
    tolower($1) == "include" { invalid = 1 }
    tolower($1) == "host" && $2 == host && NF == 2 { count++ }
    END { exit (invalid || count != 1) }
' "$route" || { echo 'Expected one explicit Host alias in slopmeister-remote.conf.' >&2; exit 1; }
pair=(ssh -F "$route" -o BatchMode=yes -o ForwardAgent=no -o StrictHostKeyChecking=yes
    -o IdentityAgent=none -o IdentitiesOnly=yes -o ControlPath=none -o ClearAllForwardings=yes "$host")
digest() { shasum -a 256 "$1" | cut -d' ' -f1; }
trial=
if [[ $1 == --try ]]; then
    trial=--trial
    linux=slop-x86_64-unknown-linux-gnu
    if [[ $worker ]]; then
        revision=$2
    elif [[ $2 == main ]]; then
        revision=$(git rev-parse --verify 'refs/heads/main^{commit}')
    else
        [[ $2 =~ ^[1-9][0-9]*$ ]] || exit 1
        revision=$(gh pr view "$2" --repo "$repo" --json headRefOid --jq .headRefOid)
        [[ $revision =~ ^[0-9a-f]{40}$ ]] || exit 1
        git fetch --no-tags "https://github.com/$repo.git" "refs/pull/$2/head"
        [[ $(git rev-parse FETCH_HEAD) == "$revision" ]] || exit 1
    fi
    if [[ ! $worker ]]; then
        echo "Build reviewed $revision on both hosts? Build scripts run as your user. Type the first 12 digits."
        read -r answer
        [[ $answer == "${revision:0:12}" ]] || exit 1
    fi
    [[ $revision =~ ^[0-9a-f]{40}$ ]] || exit 1
    git archive "$revision" > "$scratch/source.tar"
    mkdir "$scratch/src"
    tar -xf "$scratch/source.tar" -C "$scratch/src"
    # No signing access, shared build cache or checkout changes in either build.
    remote_env="SLOP_BUILD_COMMIT=$revision"
    remote_build='set -eu
        umask 077
        dir=$(mktemp -d "$HOME/.slop-build.XXXXXXXX")
        trap '\''rm -rf "$dir"'\'' EXIT
        cd "$dir"
        tar -xf -
        version=$(awk -F \" '\''/^channel = / {print $2}'\'' rust-toolchain.toml)
        export PATH="$HOME/.cargo/bin:$HOME/.rustup/toolchains/$version-x86_64-unknown-linux-gnu/bin:$PATH"
        CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked -p slop --target-dir target >&2
        test -f target/debug/slop && test ! -L target/debug/slop
        cat target/debug/slop'
    "${pair[@]}" "export $remote_env; $remote_build" < "$scratch/source.tar" > "$scratch/$linux" &
    build=$!
    (cd "$scratch/src" && env -u SSH_AUTH_SOCK -u OP_SERVICE_ACCOUNT_TOKEN SLOP_BUILD_COMMIT="$revision" CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked -p slop --target-dir target) || { wait "$build" || true; exit 1; }
    wait "$build"
    [[ -f $scratch/src/target/debug/slop && ! -L $scratch/src/target/debug/slop ]] || exit 1
    cp "$scratch/src/target/debug/slop" "$scratch/$mac"
    if [[ ! $worker ]]; then
        echo "Sign trial $revision and install both binaries?"
        (cd "$scratch" && shasum -a 256 "$mac" "$linux")
        read -r -p 'Type sign to continue: ' answer
        [[ $answer == sign ]] || exit 1
    fi
    bash .github/scripts/sign.sh trial "$revision" "$scratch"
else
    tag=$1
    [[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ && $2 =~ ^[1-9][0-9]*$ ]] || exit 1
    revision=$(git rev-parse --verify "refs/tags/$tag^{commit}")
    [[ $(git rev-parse HEAD) == "$revision" && -z $(git status --porcelain) ]] || exit 1
    command -v cargo >/dev/null || { echo 'Expected cargo on PATH for the live check.' >&2; exit 1; }
    awk -v head="## Upgrading to ${tag#v}" '/^## /{on=($0==head);next} on' docs/releases.md > "$scratch/notes.md"
    grep -q '[^[:space:]]' "$scratch/notes.md" || { echo "docs/releases.md has no notes for $tag." >&2; exit 1; }
    # After a rename GitHub forwards reads from the old name. Create the release under the current one.
    repo=$(gh api "repos/$repo" --jq .full_name)
    check_tag() {
        [[ $(gh api "repos/$repo/commits/$tag" --jq .sha) == "$revision" ]] || exit 1
    }
    check_tag
    gh api "repos/$repo/compare/$revision...main" --jq .status | grep -Ex 'ahead|identical'
    gh api "repos/$repo/actions/runs/$2" | jq -e --arg tag "$tag" --arg sha "$revision" '
        .event=="push" and .head_branch==$tag and .head_sha==$sha and
        .path==".github/workflows/slop.yml" and .conclusion=="success"' >/dev/null
    gh run download "$2" --repo "$repo" --name signed-binaries --dir "$scratch"
    (cd "$scratch" && shasum -a 256 "$mac" "$mac.sig" "$linux" "$linux.sig" > checksums)
fi
mac_sha=$(digest "$scratch/$mac")
linux_sha=$(digest "$scratch/$linux")
# Only validated commit hex and fixed literals enter the remote shell.
[[ $revision =~ ^[0-9a-f]{40}$ && $linux_sha =~ ^[0-9a-f]{64}$ && $mac_sha =~ ^[0-9a-f]{64}$ ]] || exit 1
echo "Installing $revision. If interrupted, inspect current on each host before rollback."
tar -C "$scratch" -cf - "$linux" "$linux.sig" | "${pair[@]}" "set -eu
    dir=\$(mktemp -d)
    trap 'rm -rf \"\$dir\"' EXIT
    tar -xf - -C \"\$dir\"
    ~/.local/bin/slop update --signed \"\$dir/$linux\" --revision $revision $trial
    test \"\$(readlink ~/.local/share/slop/current)\" = releases/$linux_sha"
"$HOME/.local/bin/slop" update --signed "$scratch/$mac" --revision "$revision" ${trial:+"$trial"}
[[ $(readlink "$HOME/.local/share/slop/current") == "releases/$mac_sha" ]] || exit 1
echo "Both installed in ${SECONDS}s. Mac $mac_sha Linux $linux_sha"
if [[ -z $trial ]]; then
    SLOP_LINUX_HOST="$host" cargo run --locked -p xtask -- live-starts "$mac_sha" "$linux_sha"
    check_tag
    (cd "$scratch" && shasum -a 256 -c checksums)
    gh release create "$tag" --verify-tag --repo "$repo" --notes-file "$scratch/notes.md" \
        "$scratch/$mac" "$scratch/$mac.sig" "$scratch/$linux" "$scratch/$linux.sig" "$scratch/checksums"
fi
