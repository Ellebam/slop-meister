#!/usr/bin/env bash
# Exercise an installed binary and a real incremental build with isolated links.
set -euo pipefail
umask 077
scratch=$(mktemp -d)
scratch=$(cd "$scratch" && pwd -P)
# The agent socket below HOME or TMPDIR has a short path limit on macOS.
agent=$(mktemp -d /tmp/slop-agent.XXXXXX)
trap 'rm -rf "$scratch" "$agent"' EXIT
repo=$PWD
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME="$scratch/home" CARGO_PROFILE_DEV_DEBUG=0
unset CARGO_TARGET_DIR
data="$HOME/.local/share/slop"
slop="$HOME/.local/bin/slop"
checkout="$scratch/local source"
digest() {
    shasum -a 256 "$1" | cut -d' ' -f1
}
refuse() {
    if "$slop" update "${@:2}" 2>"$scratch/error"; then
        echo "Unexpected update success" >&2
        exit 1
    fi
    grep -F "$1" "$scratch/error"
}
links() {
    test "$(readlink "$data/current")" = "releases/$1"
    test "$(readlink "$data/previous")" = "releases/$2"
}
original=$(digest "$1")
prior="$data/releases/$original/slop"
mkdir -p "$(dirname "$prior")" "$HOME/.local/bin" "$checkout/host/dil" "$checkout/fixtures"
cp "$1" "$prior"
chmod 755 "$prior"
ln -s "releases/$original" "$data/current"
ln -s ../share/slop/current/slop "$slop"
original_version=$("$slop" --version)
[[ $original_version =~ ^slop\ 1\.2\.0\ \(([0-9a-f]{7}(-dirty)?|unknown)\)$ ]]
refuse "no previous release" --rollback
refuse "select one" --local "$checkout" --rollback
refuse "unsigned builds require" --local "$scratch"
SLOPMEISTER_SECRET_BROKER=1 refuse "outside workers" --local "$checkout" --allow-unsigned
test ! -L "$data/previous"
test "$(digest "$slop")" = "$original"
cp -R crates xtask assets LICENSE Cargo.toml Cargo.lock rust-toolchain.toml "$checkout/"
cp -R fixtures/minimal-workspace "$checkout/fixtures/"
cp host/dil/bloom.js.gz host/dil/hashes.json "$checkout/host/dil/"
cd "$checkout"
# Embed throwaway keys only in the isolated verifier. Production must reject them.
no_trial="signature refused"
[[ -s crates/slop-setup/src/update/trial.pub ]] || no_trial="this build has no key for trials"
for purpose in trial release; do
    ssh-keygen -q -t ed25519 -N '' -f "$scratch/$purpose"
    cp "$scratch/$purpose.pub" "crates/slop-setup/src/update/$purpose.pub"
done
cargo build --locked -p slop --bin slop
cp target/debug/slop "$scratch/verifier"
source_file=crates/slop/src/main.rs
sed 's/\.version(env!("SLOP_VERSION"))/.version("1.0.0-local")/' "$source_file" > "$scratch/source"
mv "$scratch/source" "$source_file"
start=$SECONDS
cargo build --locked -p slop --bin slop
file="$checkout/target/debug/slop"
revision=0123456789abcdef0123456789abcdef01234567
case $(uname -sm) in
    "Darwin arm64") target=aarch64-apple-darwin ;;
    "Linux x86_64") target=x86_64-unknown-linux-gnu ;;
    *) exit 2 ;;
esac
release_target=${target/%gnu/musl}
sign() {
    rm -f "$file.sig"
    ssh-keygen -q -Y sign -f "$scratch/$1" -n "$2-$revision" "$file"
}
released=(--signed "$file" --revision "$revision")
signed=("${released[@]}" --trial)
sign release "slop-release-$release_target"
refuse "signature refused" "${released[@]}"
sign trial "slop-trial-$target"
refuse "$no_trial" "${signed[@]}"
installed=$slop
slop="$scratch/verifier"
# Neither key can sign for the other purpose, whatever the signature says about itself.
sign trial "slop-release-$release_target"
refuse "signature refused" "${released[@]}"
refuse "signature refused" "${signed[@]}"
sign release "slop-trial-$target"
refuse "signature refused" "${signed[@]}"
refuse "signature refused" "${released[@]}"
# Sign a release with the script of the tag build. Only `op` is a stand-in.
mkdir "$scratch/bin" "$scratch/stage"
cat > "$scratch/bin/op" <<'EOF'
#!/bin/sh
set -eu
[ "$1 $2 $3" = "run --env-file=signing.env --" ]
grep -qFx 'SIGNING_KEY="op://slop-signing/slop-release-signing/private key?ssh-format=openssh"' signing.env
shift 3
SIGNING_KEY=$(cat "$DISPOSABLE")
export SIGNING_KEY
exec "$@"
EOF
chmod 700 "$scratch/bin/op"
for name in aarch64-apple-darwin x86_64-unknown-linux-musl; do cp "$file" "$scratch/stage/ikarus-$name"; done
sign_release() {
    env HOME="$agent" TMPDIR="$agent" PATH="$scratch/bin:$PATH" DISPOSABLE="$scratch/$1" GITHUB_REF=refs/tags/v0.0.0 \
        GITHUB_EVENT_NAME=push GITHUB_SHA="$revision" \
        bash "$repo/.github/scripts/sign.sh" release "$revision" "$scratch/stage"
}
if sign_release trial; then echo "Signed a release with the trial key" >&2; exit 1; fi
test -z "$(find "$scratch/stage" -name '*.sig')"
sign_release release
# First install and repeat from a local release, then update through the installed command.
(
    export HOME="$scratch/first"
    mkdir "$HOME"
    cd "$scratch/stage"
    archive=ikarus-$release_target.tar.gz
    tar -xOzf "$archive" LICENSE | cmp - "$repo/LICENSE"
    tar -xOzf "$archive" README.md | grep -q Ikarus
    shasum -a 256 "$archive" > checksums
    printf 'slop %s\n' "$(cat "$scratch/release.pub")" > signers
    sed -e 's|^    from=.*|    from="file://$STAGE"|' -e "s/@REVISION@/$revision/" \
        -e '/^@SIGNER@$/r signers' -e '/^@SIGNER@$/d' "$repo/.github/scripts/install.sh" > install.sh
    STAGE="$PWD" sh install.sh
    STAGE="$PWD" sh install.sh
    test "$("$HOME/.local/bin/ikarus" --version)" = "ikarus 1.0.0-local"
    ssh-keygen -q -Y sign -f "$scratch/release" -n "slop-release-$release_target-$revision" "$scratch/verifier"
    "$HOME/.local/bin/ikarus" update --signed "$scratch/verifier" --revision "$revision"
    data="$HOME/.local/share/slop"
    links "$(digest "$scratch/verifier")" "$(digest "$file")"
)
"$slop" update --signed "$scratch/stage/ikarus-$release_target" --revision "$revision"
links "$(digest "$file")" "$original"
"$slop" update --rollback
links "$original" "$(digest "$file")"
sign trial "slop-trial-$target"
refuse "signature refused" "${released[@]}"
refuse "signature refused" --signed "$file" --revision "$(printf '%040d' 0)" --trial
cp "$file" "$scratch/clean"
printf x >> "$file"
refuse "signature refused" "${signed[@]}"
links "$original" "$(digest "$scratch/clean")"
test "$(digest "$installed")" = "$original"
cp "$scratch/clean" "$file"
"$slop" update "${signed[@]}"
slop=$installed
test "$("$slop" --version)" = "slop 1.0.0-local"
test "$("$HOME/.local/bin/ikarus" --version)" = "ikarus 1.0.0-local"
build=$((SECONDS-start))
candidate=$(digest "$slop")
test "$candidate" != "$original"
links "$candidate" "$original"
echo 'compile_error!("fixture");' > "$source_file"
if cargo build --locked -p slop --bin slop 2>"$scratch/error"; then exit 1; fi
grep -F fixture "$scratch/error"
links "$candidate" "$original"
cp "$prior" "$scratch/prior"
echo damaged > "$prior"
refuse "invalid release link" --rollback
links "$candidate" "$original"
cp "$scratch/prior" "$prior"
test "$(digest "$prior")" = "$original"
start=$SECONDS
"$slop" update --rollback
test "$("$slop" --version)" = "$original_version"
test "$("$HOME/.local/bin/ikarus" --version)" = "${original_version/#slop/ikarus}"
rollback=$((SECONDS-start))
links "$original" "$candidate"
test "$(digest "$data/previous/slop")" = "$candidate"
echo "Incremental build and use ${build}s, rollback ${rollback}s"
test "$build" -lt 120 && test "$rollback" -lt 60
