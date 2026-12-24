#!/bin/sh
# Run a full test in the queue of `slop spine gate`, with both places. A gate that stood in it holds them for its test.
set -eu
if [ "$(uname)" != Linux ] || [ -n "${SLOP_FULL_TEST:-}${GITHUB_ACTIONS:-}" ] || ! command -v flock >/dev/null; then
  exec "$@"
fi
state="$HOME/.local/state/slop"
one="$state/full-test-1.lock" two="$state/full-test-2.lock"
for file in "$state/full-test.lock" "$one" "$two"; do
  if [ -L "$file" ]; then
    echo "The full test does not start, because $file is a link. Look where it leads and remove it." >&2
    exit 1
  fi
done
(umask 077 && mkdir -p "$state" && : >>"$state/full-test.lock" && : >>"$one" && : >>"$two")
for file in "$state/full-test.lock" "$one" "$two"; do
  if ! flock -n "$file" true; then
    # An ended test leaves its name in a file that nobody holds.
    names=$(for place in "$one" "$two"; do
      flock -n "$place" true || echo "$(sed -n 's/.*"test":"\([^"]*\)".*/\1/p' "$place")"
    done | grep . | sort -u | paste -sd, -)
    echo "Waiting for a place. Running now: ${names:-another full test}." >&2
    break
  fi
done
# When this process was killed during the wait, its number $3 is gone and the test does not start.
# A killed gate leaves its test on record. Only the next gate may end it, so this script starts nothing beside it.
run='
kill -0 "$3" 2>/dev/null || exit 143
for place in "$1" "$2"; do
  # Somebody can have changed the file during the wait.
  if [ -L "$place" ] || [ "$(stat -c "%h %u" "$place")" != "1 $(id -u)" ]; then
    echo "The full test does not start, because $place is a link or not your own file." >&2
    exit 1
  fi
  old=$(sed -n "s/.*\"group\":\[\([0-9]*\),\"\([0-9]*\)\"\].*/\1 \2/p" "$place")
  if [ -n "$old" ] && [ "${old#* }" = "$(sed "s/.*) //" "/proc/${old% *}/stat" 2>/dev/null | cut -d" " -f20)" ]; then
    echo "The test of a killed gate still runs as process group ${old% *}. The next slop spine gate ends it. Then start this again." >&2
    exit 1
  fi
done
echo "{\"test\":\"task test:portable\"}" | tee "$1" >"$2" || exit 1
shift 3
exec "$@"'
# The command can take a build lock and start this script again without waiting for itself.
SLOP_FULL_TEST=1 exec flock -o "$state/full-test.lock" flock -o "$one" flock -o "$two" \
  sh -c "$run" full-test.sh "$one" "$two" "$$" "$@"
