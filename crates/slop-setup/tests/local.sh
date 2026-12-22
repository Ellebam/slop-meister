#!/usr/bin/env bash
# Exercise an installed binary and a real incremental build with isolated links.
set -euo pipefail
umask 077
scratch=$(mktemp -d)
scratch=$(cd "$scratch" && pwd -P)
trap 'rm -rf "$scratch"' EXIT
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
[[ $original_version =~ ^slop\ 1\.1\.0\ \(([0-9a-f]{7}(-dirty)?|unknown)\)$ ]]
refuse "no previous release" --rollback
refuse "select one" --local "$checkout" --rollback
refuse "unsigned builds require" --local "$scratch"
SLOPMEISTER_SECRET_BROKER=1 refuse "outside workers" --local "$checkout" --allow-unsigned
test ! -L "$data/previous"
test "$(digest "$slop")" = "$original"
cp -R crates xtask assets Cargo.toml Cargo.lock rust-toolchain.toml "$checkout/"
cp -R fixtures/minimal-workspace "$checkout/fixtures/"
cp host/dil/bloom.js.gz host/dil/hashes.json "$checkout/host/dil/"
cd "$checkout"
# Embed a throwaway test key only in the isolated verifier. Production must reject it.
ssh-keygen -q -t ed25519 -N '' -f "$scratch/key"
cp "$scratch/key.pub" crates/slop-setup/src/update/release.pub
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
ssh-keygen -Y sign -f "$scratch/key" -n "slop-trial-$target-$revision" "$file"
signed=(--signed "$file" --revision "$revision" --trial)
refuse "signature refused" "${signed[@]}"
installed=$slop
slop="$scratch/verifier"
refuse "signature refused" --signed "$file" --revision "$revision"
refuse "signature refused" --signed "$file" --revision "$(printf '%040d' 0)" --trial
cp "$file" "$scratch/clean"
printf x >> "$file"
refuse "signature refused" "${signed[@]}"
test ! -L "$data/previous"
test "$(digest "$installed")" = "$original"
cp "$scratch/clean" "$file"
"$slop" update "${signed[@]}"
slop=$installed
test "$("$slop" --version)" = "slop 1.0.0-local"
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
rollback=$((SECONDS-start))
links "$original" "$candidate"
test "$(digest "$data/previous/slop")" = "$candidate"
echo "Incremental build and use ${build}s, rollback ${rollback}s"
test "$build" -lt 120 && test "$rollback" -lt 60
