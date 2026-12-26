#!/usr/bin/env bash
# Use a reviewed checkout on the Mac. CI never gets workstation access.
set -euo pipefail
umask 077
# macOS Bash 3.2 can continue after a failed [[ ... ]] under set -e.
export COPYFILE_DISABLE=1 LC_ALL=C GH_HOST=github.com
case "${1-} $#" in
    '--try 3' | '--publish 3' | '--publish 4') host=$3 ;;
    '--build 3' | '--sign 2') host=none ;;
    *) host= ;;
esac
if [[ ! $host =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]]; then
    echo 'Usage: release.sh --try main|PR_NUMBER|WORKER_MAIN_SHA SSH_ALIAS
       release.sh --publish TAG SSH_ALIAS RUN_ID, for files that GitHub signed
       release.sh --build TAG RUN_ID, then --sign TAG by the owner, then --publish TAG SSH_ALIAS' >&2
    exit 2
fi
repo=Ellebam/ikarus
[[ $(uname -sm) == 'Darwin arm64' ]] || exit 1
worker=
if [[ ${SLOPMEISTER_SECRET_BROKER:-} == 1 && ${SLOPMEISTER_SESSION_WORKSPACE:-} == /* ]]; then
    [[ $1 != --sign ]] || { echo 'Only the owner signs a release, in their own terminal.' >&2; exit 1; }
    # Publishing needs the release order for the version. The checks below apply to every caller.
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
mac=ikarus-aarch64-apple-darwin
linux=ikarus-x86_64-unknown-linux-musl
# A worker's TMPDIR is in the home folder, and the program keeps the paths of its build.
scratch=/tmp
[[ $1 == --build ]] || scratch=${TMPDIR:-/tmp}
scratch=$(mktemp -d "${scratch%/}/ikarus-release.XXXXXXXX")
trap 'rm -rf "$scratch"' EXIT
route="$HOME/.ssh/slopmeister-remote.conf"
[[ $1 == --build || $1 == --sign ]] || awk -v host="$host" '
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
    linux=ikarus-x86_64-unknown-linux-gnu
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
        dir=$(mktemp -d "$HOME/.ikarus-build.XXXXXXXX")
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
    tag=$2 signed_run=${4-}
    stop() { echo "$1" >&2; exit 1; }
    [[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || stop 'Expected a tag like v1.2.3.'
    # An empty number must not select the files of our own Mac.
    [[ $# != 4 || $signed_run =~ ^[1-9][0-9]*$ ]] || stop 'Expected the number of the tag run.'
    revision=$(git rev-parse -q --verify "refs/tags/$tag^{commit}") || stop "This checkout has no tag $tag."
    changes=$(git status --porcelain) && [[ -z $changes && $(git rev-parse HEAD) == "$revision" ]] ||
        stop "Use a clean checkout at $tag."
    [[ $1 == --sign ]] || command -v cargo >/dev/null || stop 'Expected cargo on PATH.'
    awk -v head="## Upgrading to ${tag#v}" '/^## /{on=($0==head);next} on' docs/releases.md > "$scratch/notes.md"
    grep -q '[^[:space:]]' "$scratch/notes.md" || stop "docs/releases.md has no notes for $tag."
    [[ -z $(gh config get api_host -h github.com) ]] || stop 'Unset api_host of github.com in the GitHub CLI.'
    # After a rename GitHub forwards reads from the old name. Create the release under the current one.
    repo=$(gh api "repos/$repo" --jq .full_name)
    check_tag() {
        local red place
        [[ $(gh api "repos/$repo/commits/tags/$tag" --jq .sha) == "$revision" ]] || stop "$tag names another commit on GitHub."
        place=$(gh api "repos/$repo/compare/$revision...main" --jq .status) &&
            [[ $place == ahead || $place == identical ]] || stop "$tag is not on main."
        # A run that GitHub signed is green as a whole, also after a repeated job.
        [[ -z $signed_run ]] || return 0
        # A green test here would hide a fault that GitHub found. A dropped job is only cancelled.
        red=$(gh api "repos/$repo/commits/$revision/check-runs?check_name=mac&filter=all&per_page=100" --jq \
            'any(.check_runs[]; .conclusion == "failure" or .conclusion == "timed_out")' --paginate) &&
            [[ $red == *false* && $red != *true* ]] || stop 'A mac job of this commit failed on GitHub.'
    }
    check_tag
    # The three parts share this folder. The record names what was tested and both files.
    stage="$HOME/.local/state/ikarus/release/$tag"
    record() {
        printf 'version %s\ncommit %s\nmac test passed\n' "${tag#v}" "$revision"
        (cd "$1" && shasum -a 256 "$mac" "$linux")
    }
    check_record() {
        local file now
        for file in record "$mac" "$linux"; do
            [[ -f $1/$file && ! -L $1/$file ]] || stop "$file of $tag is missing or is a link."
        done
        now=$(record "$1") && [[ $now == "$(cat "$1/record")" ]] ||
            stop "The files in $stage are not the tested ones of $revision."
    }
    if [[ $1 == --build ]]; then
        [[ ! -e $stage && ! -L $stage ]] || stop "$stage exists. Delete it to build again."
        [[ $3 =~ ^[1-9][0-9]*$ ]] || stop 'Expected the number of the tag run.'
        [[ $(gh api "repos/$repo/actions/runs/$3" --jq '[.event, .head_branch, .head_sha, .path] | join(" ")') == \
            "push $tag $revision .github/workflows/slop.yml" ]] || stop "Run $3 is no build of $tag."
        # The jobs behind mac are skipped without a Mac, so the whole run can be red.
        [[ $(gh api "repos/$repo/actions/runs/$3/jobs?per_page=100" --jq '[.jobs[] |
            select(.name == "dependencies" or .name == "build") | .conclusion] | join(" ")') == 'success success' ]] ||
            stop "The jobs dependencies and build of run $3 are not both green."
        gh run download "$3" --repo "$repo" --name "binary-${linux#ikarus-}" --dir "$scratch/files"
        git -c advice.detachedHead=false clone -q --branch "$tag" "$PWD" "$scratch/src"
        [[ $(git -C "$scratch/src" rev-parse HEAD) == "$revision" ]] || stop 'The clone has another commit.'
        # The same conditions as in mac-local.sh, but the home path must stay out of the file. So Cargo gets
        # its own folder, and the sources of the standard library, if installed, get another name.
        rust=$(cd "$scratch/src" && rustc --print sysroot) && [[ $rust == /* ]] || stop 'Expected rustc on PATH.'
        (umask 022 && cd "$scratch/src" && exec env -u GH_TOKEN -u GITHUB_TOKEN -u SSH_AUTH_SOCK \
            -u OP_SERVICE_ACCOUNT_TOKEN -u OP_CONNECT_HOST -u OP_CONNECT_TOKEN -u CARGO_TARGET_DIR \
            -u SLOP_BUILD_COMMIT -u RUSTFLAGS -u GH_HOST GIT_CONFIG_GLOBAL=/dev/null CARGO_HOME="$scratch/cargo" \
            CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$rust=/rust" \
            TARGET="${mac#ikarus-}" CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 bash .github/scripts/mac-job.sh) \
            < /dev/null || stop 'The Mac test is red.'
        [[ -f $scratch/src/$mac && ! -L $scratch/src/$mac ]] || stop 'The Mac test left no program.'
        [[ -f $scratch/files/$linux && ! -L $scratch/files/$linux ]] || stop "Run $3 left no Linux program."
        cp "$scratch/src/$mac" "$scratch/files/$mac"
        record "$scratch/files" > "$scratch/files/record"
        # macOS calls a computer without a fixed name "Mac" or "localhost". That tells nothing about anybody.
        printf '%s\n' "$(id -un)" "$(id -F 2>/dev/null)" "$(hostname -s)" \
            "$(scutil --get LocalHostName 2>/dev/null)" "$(scutil --get ComputerName 2>/dev/null)" |
            grep . | grep -vixE 'mac|localhost' | sort -u > "$scratch/names" || stop 'This computer tells no name to search for.'
        # A user can have the name of the GitHub owner. Its public forms in the source, such as owner/tool, are no leak.
        user=$(id -un) version=${tag#v}
        { git grep -hIoiE "(https://([[:alnum:]_.:-]*/)+)?${user//./\\.}[/.][[:alnum:]_.-]+" "$revision" ||
            (($? == 1)); } | sort -ur > "$scratch/public"
        # Exits 0 only when the file has neither the home path nor one of the names.
        search='sub text { open(my $in, "<:raw", $_[0]) or exit 1; local $/; <$in> }
            $_ = text($ARGV[0]);
            exit 1 if !length || /\Q$ENV{HOME}\E/i;
            for my $form (split /\n/, text($ARGV[1])) {
                # After a slash, owner/tool belongs to an address or path that is not in the source.
                my $start = $form =~ m{^https://} ? "" : "(?<!/)";
                s/$start\Q$form\E/ /gi;
            }
            for my $name (split /\n/, decode("UTF-8", text($ARGV[2]))) {
                my $any = join "", map {
                    "(?:" . join("|", map { quotemeta encode("UTF-8", $_) } $_, lc, uc) . ")"
                } split //, $name;
                exit 1 if /$any/;
            }'
        for file in "$mac" "$linux"; do
            grep -aqE "(^|[^0-9.])${version//./\\.} \(${revision:0:7}\)" "$scratch/files/$file" || stop "$file is no build of $tag."
            perl -MEncode -e "$search" "$scratch/files/$file" "$scratch/public" "$scratch/names" ||
                stop "$file contains the home path or the name of this user or computer."
        done
        check_tag
        check_record "$scratch/files"
        mkdir -p "${stage%/*}"
        # Only one of two builds at the same time gets the folder. A stop now would leave half of it.
        trap '' HUP INT TERM
        mkdir "$stage" || stop "$stage exists. Delete it to build again."
        trap 'rm -rf "$scratch" "$stage"' EXIT
        mv "$scratch/files"/* "$stage"
        check_record "$stage"
        trap 'rm -rf "$scratch"' EXIT
        cat "$stage/record"
        echo "Built in ${SECONDS}s. Now the owner runs: cd $(printf %q "$PWD") && bash .github/scripts/release.sh --sign $tag"
        exit 0
    fi
    if [[ $1 == --sign ]]; then
        check_record "$stage"
        [[ ! -e $stage/$mac.sig || ! -e $stage/$linux.sig ]] || stop "$tag is already signed."
        # The key signs a private copy, so a later change in the shared folder never gets a signature.
        cp "$stage/record" "$stage/$mac" "$stage/$linux" "$scratch"
        check_record "$scratch"
        cat "$scratch/record"
        read -r -p 'Type sign to continue: ' answer
        [[ $answer == sign ]] || exit 1
        bash .github/scripts/sign.sh release "$revision" "$scratch" || stop 'Nothing is signed.'
        check_record "$scratch"
        check_tag
        mv "$scratch/$mac.sig" "$scratch/$linux.sig" "$scratch/"ikarus-*.tar.gz{,.sig} "$stage"
        echo "Signed. Close this terminal. A worker can publish $tag now."
        exit 0
    fi
    if [[ $signed_run ]]; then
        [[ $(gh api "repos/$repo/actions/runs/$signed_run" --jq '[.event, .head_branch, .head_sha, .path, .conclusion] | join(" ")') == \
            "push $tag $revision .github/workflows/slop.yml success" ]] || stop "Run $signed_run is no green build of $tag."
        gh run download "$signed_run" --repo "$repo" --name signed-binaries --dir "$scratch/files" ||
            stop "Run $signed_run has no signed files. GitHub keeps them for seven days."
        for file in "$mac" "$mac.sig" "$linux" "$linux.sig"; do
            [[ -f $scratch/files/$file && ! -L $scratch/files/$file ]] || stop "$file of run $signed_run is missing or is a link."
            mv "$scratch/files/$file" "$scratch"
        done
    else
        check_record "$stage"
        [[ -f $stage/$mac.sig && ! -L $stage/$mac.sig && -f $stage/$linux.sig && ! -L $stage/$linux.sig ]] ||
            stop "The owner has not signed $tag with regular signature files."
        cp "$stage/record" "$stage/$mac" "$stage/$mac.sig" "$stage/$linux" "$stage/$linux.sig" "$scratch"
        check_record "$scratch"
    fi
    printf 'slop %s\n' "$(cat crates/slop-setup/src/update/release.pub)" > "$scratch/signers"
    for file in "$mac" "$linux"; do
        ssh-keygen -Y verify -q -f "$scratch/signers" -I slop -n "slop-release-${file#ikarus-}-$revision" \
            -s "$scratch/$file.sig" < "$scratch/$file" || stop "The signature of $file is wrong."
    done
    archives=$stage
    [[ -z $signed_run ]] || archives="$scratch/files"
    for file in "$mac" "$linux"; do
        for part in "$file.tar.gz" "$file.tar.gz.sig"; do
            [[ -f $archives/$part && ! -L $archives/$part ]] || stop "Missing archive or signature for $file."
            cp "$archives/$part" "$scratch"
        done
        ssh-keygen -Y verify -q -f "$scratch/signers" -I slop -n "slop-archive-${file#ikarus-}-$revision" \
            -s "$scratch/$file.tar.gz.sig" < "$scratch/$file.tar.gz" || stop "The signature of $file.tar.gz is wrong."
        tar -xOzf "$scratch/$file.tar.gz" ikarus | cmp - "$scratch/$file" || stop "The archive differs from $file."
    done
    sed -e "s/@TAG@/$tag/" -e "s/@REVISION@/$revision/" -e "/^@SIGNER@$/r $scratch/signers" -e '/^@SIGNER@$/d' \
        .github/scripts/install.sh > "$scratch/install.sh"
    (cd "$scratch" && shasum -a 256 "$mac"{,.sig,.tar.gz,.tar.gz.sig} "$linux"{,.sig,.tar.gz,.tar.gz.sig} install.sh > checksums)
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
    # Without the trap a stop ends only this script, and gh publishes unseen.
    echo "Publishing $tag. Do not stop this step. After an error look at the release on GitHub first."
    trap '' HUP INT TERM
    gh release create "$tag" --verify-tag --repo "$repo" --notes-file "$scratch/notes.md" \
        "$scratch/$mac"{,.sig,.tar.gz,.tar.gz.sig} "$scratch/$linux"{,.sig,.tar.gz,.tar.gz.sig} \
        "$scratch/install.sh" "$scratch/checksums"
fi
