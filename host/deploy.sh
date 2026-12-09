#!/usr/bin/env bash
# Deploys one host part to the one machine its hosts.json group names, from reviewed bytes only.
# Usage: host/deploy.sh <part> <playbook> <variable prefix> <target variable> <archive path>...
# The play receives <prefix>_archive, <prefix>_archive_sha256, <prefix>_revision and <target variable>.
set -eu
part=$1 playbook=$2 prefix=$3 target=$4
shift 4
archive_paths=("$@")
: "${HOST_INVENTORY:?Set HOST_INVENTORY to your hosts file}"
: "${HOST_SETTINGS:?Set HOST_SETTINGS to your non-secret settings file}"
unset TAR_OPTIONS
revision=$(git rev-parse --verify --end-of-options "$HOST_REVISION^{commit}")
inputs=(host taskfiles Taskfile.yml pyproject.toml uv.lock uv.toml .python-version)
if ! git diff --quiet --no-ext-diff "$revision" -- "${inputs[@]}" ||
  ! git diff --cached --quiet --no-ext-diff "$revision" -- "${inputs[@]}"; then
  echo 'Host deployment inputs must match HOST_REVISION' >&2; exit 1
fi
# Ansible also loads variable files that Git ignores, beside the playbooks and in the roles.
untracked=$(git ls-files --others --exclude-standard -- "${inputs[@]}"
  git ls-files --others -- host/ansible)
test -z "$untracked" || {
  echo 'Host deployment inputs must match HOST_REVISION; untracked input found' >&2; exit 1;
}
mkdir -p host/.scratch
scratch=$(mktemp -d "$PWD/host/.scratch/$part.XXXXXXXX")
trap 'rm -rf "$scratch"' EXIT
git archive --format=tar "$revision" -- "${archive_paths[@]}" > "$scratch/runtime.tar"
checksum=$(sha256sum "$scratch/runtime.tar" | cut -d ' ' -f 1)
# The play escalates as root, so the client's own reader picks its one machine and Ansible
# targets only that machine, from the bytes the reader checked.
git show "$revision:slopmeister/session/hosts.py" > "$scratch/hosts.py"
# Ansible reads host_vars and group_vars beside its inventory, so the checked copy stays there.
# Another account that could change or replace the settings, the hosts file, those variables
# or a folder above them could choose the machine of the root play.
checked=$(python3 - "$part" "$HOST_INVENTORY" "$HOST_SETTINGS" "$scratch/settings.yml" \
  "$scratch/hosts.py" <<'PYTHON'
import grp, os, pwd, runpy, stat, sys, tempfile
part, inventory, settings, copy, reader = sys.argv[1:6]
# Ansible looks beside the folder the kernel opens, so a link followed by .. is resolved first.
folder = os.path.realpath(os.path.dirname(os.path.join(os.getcwd(), inventory)))
me = pwd.getpwuid(os.getuid()).pw_name

def others(gid):
    # Group write is safe in a user's private group, which holds no other account.
    try:
        members = set(grp.getgrgid(gid).gr_mem)
    except KeyError:
        return True
    members |= {user.pw_name for user in pwd.getpwall() if user.pw_gid == gid}
    return bool(members - {me})

def verify(path, last):
    info = os.lstat(path)
    shared = info.st_mode & 0o002 or info.st_mode & 0o020 and others(info.st_gid)
    # Others cannot rename what they do not own in a sticky folder above an input.
    if stat.S_ISLNK(info.st_mode) or not last and info.st_mode & stat.S_ISVTX:
        shared = False
    if info.st_uid not in (os.getuid(), 0) or shared:
        sys.exit(f"{part}:deploy: FAIL another account can write {path}, see docs/agent-hosts.md")
    return info

def check(item):
    # Resolve the path as the kernel does, so each folder and link on the way is checked.
    pending = os.path.join(os.getcwd(), item).split("/")
    current, hops = "/", 0
    verify(current, False)
    while pending:
        part = pending.pop(0)
        if part in ("", "."):
            continue
        if part == "..":
            current = os.path.dirname(current)
            continue
        path = os.path.join(current, part)
        if not stat.S_ISLNK(verify(path, not any(p not in ("", ".") for p in pending)).st_mode):
            current = path
            continue
        hops += 1
        if hops > 40:
            raise OSError(f"too many links in {item}")
        target = os.readlink(path)
        pending = target.split("/") + pending
        if target.startswith("/"):
            current = "/"

try:
    for item in (inventory, settings, folder):
        check(item)
    def fail(error):
        raise error

    for part in ("host_vars", "group_vars"):
        variables = os.path.join(folder, part)
        # A link without a target is checked too, since another account may create its target.
        if not os.path.lexists(variables):
            continue
        check(variables)
        for top, _, files in os.walk(variables, onerror=fail, followlinks=True):
            for item in (top, *(os.path.join(top, name) for name in files)):
                check(item)
    # Ansible folds .. before it follows a link, so it reads a private copy of the checked bytes.
    # The reviewed reader opens only a regular file, since a named pipe would hold the deploy.
    with runpy.run_path(reader)["regular"](settings) as source, open(copy, "xb") as target:
        target.write(source.read())
    handle, path = tempfile.mkstemp(".json", f".{part}-hosts.", folder)
except (OSError, ValueError) as error:
    sys.exit(f"{part}:deploy: FAIL {error}")
os.close(handle)
print(path)
PYTHON
)
trap 'rm -rf "$scratch" "$checked"' EXIT
alias=$(python3 - "$part" "$scratch/hosts.py" "$HOST_INVENTORY" "$checked" <<'PYTHON'
import runpy, sys
from pathlib import Path
part, reader, inventory, checked = sys.argv[1:5]
try:
    found = runpy.run_path(reader)["named"](Path(inventory), part, Path(checked))
except (OSError, ValueError) as error:
    sys.exit(f"{part}:deploy: FAIL {error}")
if found is None:
    sys.exit(f"{part}:deploy: FAIL the hosts file names no machine for {part}")
print(found)
PYTHON
)
# JSON keeps a checkout path with spaces in one value, where key=value would split it.
payload=$(python3 -c 'import json,sys; print(json.dumps(dict(zip(sys.argv[1::2], sys.argv[2::2]))))' \
  "${prefix}_archive" "$scratch/runtime.tar" "${prefix}_archive_sha256" "$checksum" \
  "${prefix}_revision" "$revision" "$target" "$alias")
# Where Ansible reads the file differently from the reader, it selects no machine and fails.
# A file it cannot parse would otherwise leave only its implicit localhost.
ANSIBLE_HOST_PATTERN_MISMATCH=error ANSIBLE_INVENTORY_ANY_UNPARSED_IS_FAILED=true \
  uv run --locked --group host ansible-playbook -i "$checked" \
    -e "@$scratch/settings.yml" -e "$payload" "$playbook"
