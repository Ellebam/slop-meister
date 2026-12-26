#!/bin/sh
# The release fills in its own tag, commit and public signer.
_ikarus_install() {
    set -eu
    umask 077
    fail() { printf '%s\n' "$1" >&2; exit 1; }
    case $(uname -sm) in
        'Darwin arm64') target=aarch64-apple-darwin ;;
        'Linux x86_64') target=x86_64-unknown-linux-musl ;;
        *) fail 'Ikarus supports only Apple silicon Macs and x86-64 Linux.' ;;
    esac
    case ${HOME-} in
        /*) ;;
        *) fail 'Set HOME to your home directory first.' ;;
    esac
    for tool in curl tar gzip awk ssh-keygen; do
        command -v "$tool" >/dev/null || fail "Install $tool before installing Ikarus."
    done
    command -v sha256sum >/dev/null || command -v shasum >/dev/null ||
        fail 'Install sha256sum or shasum before installing Ikarus.'
    digest() {
        if command -v sha256sum >/dev/null; then
            sha256sum < "$1"
        else
            shasum -a 256 < "$1"
        fi
    }
    tmp=$(mktemp -d "$HOME/.ikarus.XXXXXXXX") || exit 1
    trap 'rm -rf "$tmp"' EXIT
    trap 'exit 1' HUP INT TERM
    cd "$tmp"
    from=https://github.com/Ellebam/ikarus/releases/download/@TAG@
    revision=@REVISION@
    fetch() {
        curl -qfsL --proto-redir '=https' -o "$1" "$from/$1" ||
            fail 'The Ikarus download failed or was incomplete.'
    }
    archive=ikarus-$target.tar.gz
    fetch checksums
    fetch "$archive"
    fetch "$archive.sig"
    expected=$(awk -v file="$archive" '$2 == file { print $1 }' checksums)
    actual=$(digest "$archive")
    [ "${actual%% *}" = "$expected" ] || fail 'The Ikarus archive has the wrong checksum.'
    cat > signers <<'SIGNER'
@SIGNER@
SIGNER
    ssh-keygen -Y verify -q -I slop -f signers -n "slop-archive-$target-$revision" \
        -s "$archive.sig" < "$archive" >/dev/null 2>&1 || fail 'The Ikarus archive signature is invalid.'
    tar -xOzf "$archive" ikarus > ikarus 2>/dev/null || fail 'The Ikarus archive is incomplete.'
    chmod 755 ikarus

    local_dir=$HOME/.local
    bin=$local_dir/bin
    root=$local_dir/share/slop
    link=../share/slop/current/slop
    for dir in "$local_dir" "$bin" "$local_dir/share" "$root" "$root/releases"; do
        [ ! -L "$dir" ] || fail 'The Ikarus installation path contains a symbolic link.'
    done
    if [ -L "$root/current" ]; then
        if [ -e "$bin/ikarus" ] || [ -L "$bin/ikarus" ]; then
            case $(readlink "$bin/ikarus") in
                "$link"|"$root/current/slop") ;;
                *) fail 'An existing command blocks the Ikarus installation.' ;;
            esac
        fi
        fetch "ikarus-$target.sig"
        mv "ikarus-$target.sig" ikarus.sig
        ./ikarus update --signed "$tmp/ikarus" --revision "$revision"
    else
        for path in "$root/current" "$root/previous" "$bin/slop" "$bin/ikarus"; do
            [ ! -e "$path" ] && [ ! -L "$path" ] || fail 'An existing file blocks the Ikarus installation.'
        done
        hash=$(digest ikarus)
        release=releases/${hash%% *}
        [ ! -e "$root/$release" ] && [ ! -L "$root/$release" ] ||
            fail 'An existing release directory blocks the first install of Ikarus.'
        mkdir -p "$bin" "$root/releases"
        mkdir "$root/$release"
        mv ikarus "$root/$release/slop"
        ln -s "$release" "$root/current"
        ln -s "$link" "$bin/slop"
        ln -s "$link" "$bin/ikarus"
    fi
    "$bin/ikarus" --version
    printf '%s\n' 'Add ~/.local/bin to your PATH to run ikarus from any directory.'
}

# A partial download must never start the install.
_ikarus_install
