#!/usr/bin/env bash
# Take a made-up home from one release to the next and back, with the commands that docs/releases.md shows.
# usage: upgrade.sh OLD [NEW]
# OLD and NEW are published versions such as 1.1.0. Without NEW the commit of this checkout is built with a throwaway
# release key, because only the owner signs with the real one. KEEP=folder saves that build. A folder like it works as OLD
# or NEW, but such a run says nothing about the published file.
set -euo pipefail
umask 077
[[ $# -ge 1 && $# -le 2 ]] || { sed -n '3,6p' "$0" >&2; exit 2; }
old=$1 new=${2:-}
repo=$(cd "$(dirname "$0")/../../.." && pwd -P)
work=$(mktemp -d "${SLOP_TEST_ROOT:-${TMPDIR:-/tmp}}/slop-upgrade.XXXXXX")
work=$(cd "$work" && pwd -P)
home=$work/home log=$work/log bad=0 worker=
mkdir "$home" "$log" "$work/tools" "$work/tmp" "$work/state"
stop() {
    [[ -z $worker ]] || kill "$worker" 2>/dev/null || true
    if [[ -n ${INSPECT:-} ]]; then echo "left $work"; else rm -rf "$work"; fi
}
trap stop EXIT
say() { printf '\n== %s\n' "$*"; }
pass() { printf 'ok    %s\n' "$1"; }
fail() { printf 'FAULT %s\n' "$1"; bad=$((bad + 1)); }
# check TEXT COMMAND... reports a wrong result and goes on, because one run shall show every fault.
check() {
    local text=$1
    shift
    if "$@" >"$log/last" 2>&1; then pass "$text"; else
        fail "$text"
        sed 's/^/      /' "$log/last" | head -20
    fi
}
refused() {
    local text=$1 reason=$2
    shift 2
    if "$@" >"$log/last" 2>&1; then fail "$text (was accepted)"; elif grep -qF "$reason" "$log/last"; then
        pass "$text: $(grep -F "$reason" "$log/last" | head -1)"
    else
        fail "$text (other reason)"
        sed 's/^/      /' "$log/last" | head -20
    fi
}

# Nothing of the real account reaches the made-up home.
node=$(dirname "$(command -v node)")
name=slopmeister-demo
ws=$home/demo/.worktrees/$name
clean=(env -i "HOME=$home" USER=demo LANG=C TERM=dumb "TMPDIR=$work/tmp" GIT_CONFIG_NOSYSTEM=1
    "PATH=$home/.local/bin:$work/tools:$node:/usr/bin:/bin:/usr/sbin")
orca=("CLAUDE_CONFIG_DIR=$home/.claude" "PLOT_SESSION_ORCA=$work/tools/orca" "PLOT_SESSION_STATE_DIR=$work/state"
    "TEST_WS=$ws" TEST_TOOL=claude "TEST_ORCA=$repo/fixtures/session/launch.cjs")
inside() { (cd "$home" && "${clean[@]}" "$@"); }
session() { (cd "$home" && "${clean[@]}" "${orca[@]}" "TEST_MODEL=${model:-}" "TEST_PID=$worker" "$@"); }
program() { printf '#!/bin/sh\n%s\n' "$2" >"$work/tools/$1"; chmod 755 "$work/tools/$1"; }
for tool in gh glab az rclone tailscale ssh op codex agy opencode docker; do program "$tool" 'exit 1'; done
program claude '[ "$1" = agents ] && echo "[]"; exit 0'
program pgrep 'exit 1'
for tool in cargo rustc task npm; do program "$tool" 'exit 0'; done
program orca 'exec node "$TEST_ORCA" "$@"'
program lsof '[ -f "$PLOT_SESSION_STATE_DIR/live" ] && printf "p%s\ncclaude\nn%s\n" "$TEST_PID" "$TEST_WS"; exit 0'

# The text block below a word of the guide, exactly as a reader copies it.
block() {
    awk -v word="$1" 'index($0, word) {s=1} s && /^```sh/ {f=1; next} f && /^```$/ {exit} f' "$repo/docs/releases.md"
}
hash() { shasum -a 256 "$1" | cut -d' ' -f1; }
# Each file with its mode and content, each link with its target.
list() {
    (cd "$home" && find . \( -type f -o -type l \) -print | LC_ALL=C sort | while IFS= read -r path; do
        if [[ -L $path ]]; then printf '%s\tlink %s\n' "$path" "$(readlink "$path")"
        elif [[ -r $path ]]; then printf '%s\t%s %s\n' "$path" "$(ls -ld "$path" | cut -c1-10)" "$(hash "$path")"
        else printf '%s\tunreadable\n' "$path"; fi
    done) >"$log/$1"
}
# changed BEFORE AFTER prints the paths that differ.
changed() { diff "$log/$1" "$log/$2" | sed -n 's/^\([<>]\) \([^	]*\).*/\1 \2/p' | sort -k2 | uniq; }

# Downloads and checks a published version. Sets file, commit and dir as the guide does.
fetch() {
    block '## Install or update from a release' | sed "s/^version=.*/version=$1/" >"$log/fetch.sh"
    grep -qx "version=$1" "$log/fetch.sh"
    # shellcheck source=/dev/null
    (cd "$work" && TMPDIR=$work/tmp && export TMPDIR && set +eu && . "$log/fetch.sh" >"$log/fetch" 2>&1
        [[ -n $file ]] && printf 'file=%q commit=%q dir=%q\n' "$file" "$commit" "$dir") >"$log/fetched" ||
        { cat "$log/fetch"; return 1; }
    eval "$(cat "$log/fetched")"
    grep -F 'Good "slop-release-' "$log/fetch"
}
case $(uname -sm) in
    'Darwin arm64') target=aarch64-apple-darwin ;;
    'Linux x86_64') target=x86_64-unknown-linux-musl ;;
    *) echo 'no release for this system' >&2; exit 2 ;;
esac
build() {
    local copy=$work/source
    dir=$work/new commit=$(git -C "$repo" rev-parse HEAD) file=ikarus-$target
    mkdir "$copy" "$dir"
    git -C "$repo" archive "$commit" | tar -x -C "$copy"
    # Only the public key in this copy differs. The program and its check are the ones of the commit.
    ssh-keygen -q -t ed25519 -N '' -C '' -f "$work/key"
    cp "$work/key.pub" "$copy/crates/slop-setup/src/update/release.pub"
    (cd "$copy" && SLOP_BUILD_COMMIT=$commit CARGO_PROFILE_DEV_DEBUG=0 CARGO_TARGET_DIR=$work/target \
        cargo build --locked -p slop --bin slop)
    cp "$work/target/debug/slop" "$dir/$file"
    cp "$work/key.pub" "$dir/release.pub"
    echo "$commit" >"$dir/commit"
    ssh-keygen -q -Y sign -f "$work/key" -n "slop-release-$target-$commit" "$dir/$file"
    rm -rf "$work/key" "$copy" "$work/target"
    [[ -z ${KEEP:-} ]] || { mkdir -p "$KEEP" && cp -R "$dir/." "$KEEP/"; }
}
# take NAME VALUE gets a program and says where it is from. The files of 1.1.0 have the first name of the program.
take() {
    if [[ -z $2 ]]; then build && echo "$1 is a build of $commit with a throwaway release key"
    elif [[ -d $2 ]]; then
        dir=$(cd "$2" && pwd -P) commit=$(cat "$2/commit") file=ikarus-$target
        [[ -f $dir/$file ]] || file=slop-$target
        echo "$1 is an own build of $commit with a throwaway release key"
    else fetch "$2" && echo "$1 is the published file of $2, commit $commit"; fi
}

say "Get both programs"
take OLD "$old"
old_file=$dir/$file old_commit=$commit
take NEW "$new"
new_file=$dir/$file new_commit=$commit
old_hash=$(hash "$old_file") new_hash=$(hash "$new_file")
[[ $old_hash != "$new_hash" ]]
same_key=$(cmp -s "${old_file%/*}/release.pub" "${new_file%/*}/release.pub" && echo yes || echo no)

say "A person sets up the old version by the guide"
git config --file "$home/.gitconfig" user.name Demo
git config --file "$home/.gitconfig" user.email demo@example.test
mkdir -p "$home/.claude/skills/mine" "$home/.claude/projects/-home-demo-shop" "$home/.codex/sessions/2026/12/01" \
    "$home/.codex/rules" "$home/.config/slop/overlay/bots" "$home/.config/slopmeister"
cat >"$home/.claude/settings.json" <<'JSON'
{"theme":"dark","env":{"MY_OWN":"1"},"permissions":{"allow":["Bash(make test)"],"deny":["Bash(rm -rf /srv/demo)"]},
"hooks":{"PostToolUse":[{"matcher":"Edit","hooks":[{"type":"command","command":"echo my-own-hook"}]}]}}
JSON
printf 'model_verbosity = "low"\n\n[tui]\nnotifications = false\n' >"$home/.codex/config.toml"
printf 'prefix_rule(pattern=["make", "test"], decision="allow")\n' >"$home/.codex/rules/mine.rules"
printf -- '---\nname: mine\ndescription: My own skill.\n---\nMy own skill.\n' >"$home/.claude/skills/mine/SKILL.md"
printf '{"type":"user","sessionId":"s1","message":{"content":"an old chat"}}\n' >"$home/.claude/projects/-home-demo-shop/s1.jsonl"
printf '{"type":"session_meta","payload":{"id":"s2"}}\n' >"$home/.codex/sessions/2026/12/01/rollout-s2.jsonl"
printf 'permissions.mode = "full"\n' >"$home/.config/slop/config.toml"
printf 'mac\n' >"$home/.config/slop/host"
printf 'You run the shop.\n' >"$home/.config/slop/overlay/bots/shop.md"
cat >"$home/.config/slop/overlay/bots.toml" <<'TOML'
version = 1
global = "plots/home/global.md"
shared = "plots/home/orca/bots/bot.md"

[[bots]]
name = "shopbot"
host = "mac"
role = "manager"
plots = []
skills = ["board", "plot-session"]
tool = "claude"
model = "default"
job = "bots/shop.md"
TOML
bot=$home/.orca/bots/shopbot-123
mkdir -p "$bot/skills/own" "$bot/memory"
printf '{"name":"shopbot","id":"123","skillProjects":[]}\n' >"$bot/bot.json"
printf 'Describe shopbot here' >"$bot/SOUL.md"
printf 'The shop opens at nine.\n' >"$bot/memory/notes.md"
printf -- '---\nname: own\ndescription: A skill of this bot.\n---\nOwn.\n' >"$bot/skills/own/SKILL.md"
block '**First install.**' >"$log/first.sh"
(cd "${old_file%/*}" && "${clean[@]}" "file=${old_file##*/}" bash "$log/first.sh")
# A release that knows the name ikarus must answer to it as soon as it is selected.
knows() { (exec -a ikarus "$home/.local/share/slop/current/slop" --version) 2>/dev/null | grep -q '^ikarus '; }
# The guide of an older release made no link of that name.
knows || rm -f "$home/.local/bin/ikarus"
# The guide: preview, then install. The preview asks a person to review some changes and prints a number to accept them.
current() { inside bash -c 'cd ~/.local/share/slop/current && ./slop install "$@"' _ "$@"; }
number() { grep -oE -- '--adopt [0-9a-f]+' "$1" | head -1 | cut -d' ' -f2; }
setup() {
    current --diff >"$log/$1.diff" 2>&1 && current >"$log/$1.install" 2>&1 || { cat "$log/$1".*; return 1; }
}
# The number counts only for a fresh preview.
accept() { current --diff >"$log/accept" && current --adopt "$(number "$log/accept")"; }
check "home files of the old version" setup old
check "take the reviewed changes too" accept

# A person changes installed files after the setup too.
printf '\nMy own last line.\n' >>"$home/.claude/CLAUDE.md"
printf '\nMy own job line.\n' >>"$bot/SOUL.md"

say "A session starts with the old version and keeps working"
inside git init -q -b main demo
inside git -C demo commit -q --allow-empty -m init
launch() { printf 'Mode: freeform\n\nCheck it.\n' | session slop --json launch demo slopmeister "$name" "$@"; }
sleep 1000 &
worker=$!
model=$(launch --tool claude --preflight | jq -r .result.worker.model)
check "launch" launch --tool claude --confirm-timeout 5
kill "$worker"
state=$home/demo/.git/worktrees/$name/slopmeister-config/state.json
printf 'My notes.\n' >"$ws/$name-NOTES.md"
printf 'half done\n' >"$ws/work.txt"
[[ $(jq -r .release "$state") == "$old_hash" ]]
# The session asks its own guard, the one its settings name, all the time. Each answer is one line.
guard=$(jq -r '[.hooks.PreToolUse[].hooks[].command][0]' "$ws/.codex/hooks.json")
[[ $guard == *"releases/$old_hash/slop"* ]]
ask() {
    printf '{"session_id":"s","cwd":"%s","hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"%s"}}' "$ws" "$1" |
        (cd "$ws" && "${clean[@]}" "${orca[@]}" "SLOPMEISTER_SESSION_WORKSPACE=$ws" sh -c "$guard" 2>&1)
}
# The guard lets a harmless command pass without a word and refuses one that changes settings of the whole system.
answer() {
    local quiet loud
    quiet=$(ask 'git status') && loud=$(ask 'defaults write -g Demo 1') || { echo "no answer"; return; }
    if [[ -z $quiet && $loud == *'"deny"'* ]]; then echo right; else echo "wrong $quiet $loud"; fi
}
check "its guard answers" test "$(answer)" = right
(while :; do answer; sleep 0.2; done >"$log/answers") &
worker=$!
release_of() { jq -r .release "$state"; }

# What belongs to the person. None of it may differ after a step that changes only the program.
own=(.claude/settings.json .claude/CLAUDE.md .claude/skills/mine/SKILL.md .claude/projects/-home-demo-shop/s1.jsonl
    .codex/config.toml .codex/rules/mine.rules .codex/sessions/2026/12/01/rollout-s2.jsonl .config/slop/config.toml
    .config/slop/host .config/slop/overlay/bots.toml .config/slop/overlay/bots/shop.md .orca/bots/shopbot-123/bot.json
    .orca/bots/shopbot-123/SOUL.md .orca/bots/shopbot-123/memory/notes.md .orca/bots/shopbot-123/skills/own/SKILL.md
    "demo/.worktrees/$name/$name-NOTES.md" "demo/.worktrees/$name/work.txt")
shared=' (\.claude/settings\.json|\.codex/config\.toml)$'
owned() { (cd "$home" && for path in "${own[@]}"; do printf '%s %s\n' "$(hash "$path")" "$path"; done); }
owned >"$log/own"
same() { owned | diff "$log/own" -; }
# New home files may add to the two files that both share. The person's own entries must still stand there.
entries() {
    jq -e '.theme == "dark" and .env.MY_OWN == "1" and (.permissions.allow | index("Bash(make test)") != null)
        and (.permissions.deny | index("Bash(rm -rf /srv/demo)") != null)
        and ([.hooks.PostToolUse[].hooks[].command] | index("echo my-own-hook") != null)' "$home/.claude/settings.json" &&
        grep -Fx 'model_verbosity = "low"' "$home/.codex/config.toml" &&
        grep -Fx 'notifications = false' "$home/.codex/config.toml" &&
        diff <(grep -vE "$shared" "$log/own") <(owned | grep -vE "$shared")
}
selected() { [[ $(readlink "$home/.local/share/slop/current") == "releases/$1" && $(hash "$home/.local/bin/slop") == "$1" ]]; }
# Every hook of the home must work with the selected program. Many hide their errors, so the test takes that part away.
hooks() {
    local command out
    jq -r '.hooks[][].hooks[].command | sub(" *>/dev/null 2>&1(; exit 0)?$"; "") | @base64' \
        "$home/.claude/settings.json" | sort -u >"$log/commands"
    jq -r '.. | .command? // empty | @base64' "$home/.gemini/config/hooks.json" | sort -u >>"$log/commands"
    [[ -s $log/commands ]] || return 1
    while IFS= read -r command; do
        command=$(base64 -d <<<"$command")
        out=$(printf '{"session_id":"s","cwd":"%s","hook_event_name":"Stop","toolCall":{"name":"run_command","args":%s}}' \
            "$home" '{"CommandLine":"git status"}' |
            inside env "SLOPMEISTER_SESSION_WORKSPACE=$ws" sh -c "$command" 2>&1) ||
            { echo "failed: $command: $out"; return 1; }
        case $out in *unrecognized* | *Usage:* | *'did not run'* | *'"deny"'*) echo "$command: $out"; return 1 ;; esac
    done <"$log/commands"
}
# Version 1.1.0 does not know the check of agy at the end of a turn. The notes say to remove that entry.
leftover() {
    local file=$home/.gemini/config/hooks.json
    hooks >/dev/null && return
    check "agy has the leftover entry" jq -e 'has("slopmeister-turn-end")' "$file"
    jq 'del(.["slopmeister-turn-end"])' "$file" >"$log/agy" && cat "$log/agy" >"$file"
}
# What a step changed, without the program files of the releases.
shown() {
    changed "$1" "$2" | grep -v '\./\.local/share/slop/releases/' |
        sed 's|\(/slop/dist\)/.*|\1/... (texts of the new program)|; s/^/      /' | uniq || true
}

# When the old program made the switch, the name is missing. The notes give the command that brings it.
bring() {
    if knows && [[ ! -L $home/.local/bin/ikarus ]]; then
        check "slop install .local/bin/ikarus" inside slop install .local/bin/ikarus
    fi
    names
}
names() {
    knows || return 0
    check "ikarus starts it" inside ikarus --version
}

say "A changed file is refused"
cp "$new_file" "$work/changed" && printf x >>"$work/changed"
# A download is not executable before the guide says so, and that step stays untouched.
install -m 700 "$new_file" "$work/program"
cp "$new_file.sig" "$work/changed.sig"
printf 'slop %s\n' "$(cat "${new_file%/*}/release.pub")" >"$work/signers"
guide() { ssh-keygen -Y verify -f "$work/signers" -I slop -n "slop-release-$target-$new_commit" -s "$1.sig" <"$1"; }
check "the check of the guide takes the right file" guide "$new_file"
refused "the check of the guide, one byte more" 'incorrect signature' guide "$work/changed"
refused "the new program asked for its own file with one byte more" 'signature refused' \
    inside "$work/program" update --signed "$work/changed" --revision "$new_commit"
cp "$old_file" "$work/changed-old" && printf x >>"$work/changed-old"
cp "$old_file.sig" "$work/changed-old.sig"
refused "the old program asked for its own file with one byte more" 'signature refused' \
    inside slop update --signed "$work/changed-old" --revision "$old_commit"
[[ $same_key == yes ]] || refused "the old program asked for a build with another key" 'signature refused' \
    inside slop update --signed "$new_file" --revision "$new_commit"
check "still the old version" selected "$old_hash"
check "no file of the person differs" same

if [[ $same_key == yes ]]; then
    say "The old program updates itself, without the new file as a helper"
    check "update by the old program" inside slop update --signed "$new_file" --revision "$new_commit"
    sed 's/^/      /' "$log/last"
    check "new version selected" selected "$new_hash"
    bring
    check "way back" inside slop update --rollback
    check "old version selected" selected "$old_hash"
fi

say "Update by the guide, while the session runs"
list before
block '**Update.**' >"$log/update.sh"
check "update" bash -c 'cd "$1" && shift && exec "$@"' _ "${new_file%/*}" "${clean[@]}" "file=${new_file##*/}" "commit=$new_commit" bash "$log/update.sh"
sed 's/^/      /' "$log/last"
list updated
check "new version selected" selected "$new_hash"
names
check "no file of the person differs" same
echo "      changed paths:"
shown before updated
check "the session keeps its old program" test "$(release_of)" = "$old_hash"
check "a restart keeps the old program" launch --redispatch --confirm-timeout 5
check "it still names the old program" test "$(release_of)" = "$old_hash"

say "Home files of the new version"
check "preview and install" setup new
grep -v '^  ' "$log/new.diff" | sed 's/^/      /'
list installed
check "own entries still there" entries
check "every hook starts" hooks
echo "      changed paths:"
shown updated installed

say "The session takes the new version"
check "restart with --upgrade" launch --redispatch --upgrade --confirm-timeout 5
check "it names the new program" test "$(release_of)" = "$new_hash"

say "The way back"
list ahead
check "slop update --rollback" inside slop update --rollback
sed 's/^/      /' "$log/last"
list back
check "old version selected" selected "$old_hash"
knows || check "the name ikarus is gone" test ! -L "$home/.local/bin/ikarus"
names
check "own entries still there" entries
leftover
check "every hook starts with the old program" hooks
echo "      changed paths:"
shown ahead back
check "the session keeps the new program" test "$(release_of)" = "$new_hash"
check "home files of the old version" setup back
grep -v '^  ' "$log/back.diff" | sed 's/^/      /'
check "own entries still there" entries
check "every hook starts" hooks
check "the session goes back with --upgrade" launch --redispatch --upgrade --confirm-timeout 5
check "it names the old program" test "$(release_of)" = "$old_hash"
check "a second rollback selects the new version again" inside slop update --rollback
check "new version selected" selected "$new_hash"
bring

kill "$worker" && wait "$worker" 2>/dev/null || true
worker=
count=$(wc -l <"$log/answers" | tr -d ' ')
check "the running session asked its guard $count times, always the right answer" test "$(sort -u "$log/answers")" = right
say "Result: $bad faults"
[[ $bad == 0 ]]
