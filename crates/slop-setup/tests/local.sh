#!/usr/bin/env bash
# Exercise an installed binary and a real incremental build with isolated links.
set -euo pipefail
umask 077
scratch=$(mktemp -d)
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
test "$("$slop" --version)" = "slop 1.0.0"
refuse "no previous release" --rollback
refuse "select one" --local "$checkout" --rollback
refuse "expected a local slop checkout" --local "$scratch"
test ! -L "$data/previous"
test "$(digest "$slop")" = "$original"
cp -R crates xtask assets Cargo.toml Cargo.lock rust-toolchain.toml "$checkout/"
cp -R fixtures/minimal-workspace "$checkout/fixtures/"
cp host/dil/bloom.js.gz host/dil/hashes.json "$checkout/host/dil/"
cd "$checkout"
cargo build --locked -p slop --bin slop
source_file=crates/slop/src/main.rs
sed 's/\.version(env!("CARGO_PKG_VERSION"))/.version("1.0.0-local")/' "$source_file" > "$scratch/source"
mv "$scratch/source" "$source_file"
start=$SECONDS
"$slop" update --local "$checkout"
test "$("$slop" --version)" = "slop 1.0.0-local"
build=$((SECONDS-start))
candidate=$(digest "$slop")
test "$candidate" != "$original"
links "$candidate" "$original"
echo 'compile_error!("fixture");' > "$source_file"
refuse "local build failed" --local "$checkout"
links "$candidate" "$original"
cp "$prior" "$scratch/prior"
echo damaged > "$prior"
refuse "invalid release link" --rollback
links "$candidate" "$original"
cp "$scratch/prior" "$prior"
test "$(digest "$prior")" = "$original"
start=$SECONDS
"$slop" update --rollback
test "$("$slop" --version)" = "slop 1.0.0"
rollback=$((SECONDS-start))
links "$original" "$candidate"
test "$(digest "$data/previous/slop")" = "$candidate"
echo "Incremental build and use ${build}s, rollback ${rollback}s"
test "$build" -lt 120 && test "$rollback" -lt 60
