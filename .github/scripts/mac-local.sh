#!/usr/bin/env bash
# Replaces a mac job that GitHub dropped at least twice, on your own Mac. See docs/testing.md.
# Run a reviewed copy of main, never the copy of the tested change.
#   look      ends with 0 when there is news for the bot, else with 1. Starts no test.
#   seen      prints the news once: "run SHA", "wait SHA REASON" or a fault of the looks
#   run SHA   tests that head merged with main and reports it to GitHub
# MAC_LOCAL_STATE is a private folder. MAC_LOCAL_FREE is the full path of a program that runs its
# arguments and keeps the computer for them, or ends with 75 when the computer is busy.
set -euo pipefail

repo=Ellebam/slop-meister
free=${MAC_LOCAL_FREE:?}
umask 077
mkdir -p "${MAC_LOCAL_STATE:?}"
cd "$MAC_LOCAL_STATE"
export GIT_CONFIG_GLOBAL=/dev/null GH_PROMPT_DISABLED=1

# A command substitution forgets set -e, so the functions below pass each failure on themselves.
api() { gh api "repos/$repo/$1" "${@:2}"; }

# Prints "SHA RUN" for main and each finished pull request whose newest build is completed and red.
heads() {
    local main pulls runs
    main=$(api commits/main --jq .sha) || return
    pulls=$(api 'pulls?state=open&base=main&per_page=100' --jq '.[] | select(.draft == false and
        .head.repo.id == .base.repo.id and (.head.ref | startswith("hotfix/") | not)) | .head.sha') || return
    runs=$(api 'actions/workflows/slop.yml/runs?per_page=100' --jq '.workflow_runs[] |
        [.head_sha, .event, .head_branch, .id, .status, .conclusion // "none"] | @tsv') || return
    # The awk of macOS takes no line break in -v.
    pulls=$pulls awk -F '\t' -v main="$main" '
        BEGIN { n = split(ENVIRON["pulls"], list, "\n"); for (i = 1; i <= n; i++) open[list[i]] = 1 }
        ($2 == "push" && $3 == "main" && $1 == main) || ($2 == "pull_request" && $1 in open) {
            if (!seen[$1 $2]++ && $5 == "completed" && $6 == "failure") print $1, $4 }' <<< "$runs"
}

# Prints "SECONDS-SINCE-THE-DROP TESTS-JOB MAC-JOB VERDICT" for a build whose mac job was dropped.
# Only the verdict "ready" lets our Mac replace the job.
judge() {
    local jobs age tests failed ids id notes red given drops=0 base tree
    jobs=$(api "actions/runs/$2/jobs?filter=all&per_page=100" --jq '
        def newest(n): [.jobs[] | select(.name == n)] | max_by(.run_attempt);
        [.jobs[] | select(.name == "mac")] as $mac |
        # A job that a later attempt only copied has no runner ID at all.
        ([$mac[] | select(.conclusion == "cancelled" and .runner_id == 0)] | sort_by(.run_attempt)) as $drops |
        select(newest("build").conclusion == "success" and newest("tests").conclusion == "failure" and
            ($drops | length) > 0 and all($mac[]; .status == "completed" and .conclusion != "success")) |
        [(now - ($drops[-1].completed_at | fromdateiso8601) | floor), newest("tests").id,
            any($mac[]; .conclusion != "cancelled" or (.runner_id // 0) > 0), $drops[].id] | join(" ")') || return
    [[ -n $jobs ]] || return 0
    read -r age tests failed ids <<< "$jobs"
    for id in $ids; do
        notes=$(api "check-runs/$id/annotations" --jq '.[].message') || return
        [[ $notes != *'not acquired by Runner'* ]] || drops=$((drops + 1))
    done
    # The last try counts here. A build that a person or a newer push stopped has another note.
    [[ $notes == *'not acquired by Runner'* ]] || return 0
    # This finds every try in every build of the same commit.
    red=$(api "commits/$1/check-runs?check_name=mac&filter=all&per_page=100" --jq \
        'any(.check_runs[]; .conclusion == "failure" or .conclusion == "timed_out")') || return
    given=$(api "commits/$1/status?per_page=100" --jq \
        'any(.statuses[]; .context == "mac-local" and .state == "success")') || return
    [[ -d git ]] || git init -q --bare git || return
    git -C git fetch -q "https://github.com/$repo.git" +main:refs/heads/main "$1" || return
    base=main tree=$1
    if [[ $(git -C git rev-parse main) == "$1" ]]; then base=$1^1
    else tree=$(git -C git merge-tree --write-tree main "$1") || tree=; fi
    if [[ $failed$red == *true* ]]; then id+=' failed-before'
    elif [[ $given == true ]]; then id+=' status-set'
    elif ((drops < 2)); then id+=' one-try'
    elif [[ -z $tree ]]; then id+=' conflict'
    elif touches_git "$base" "$tree" >&2; then id+=' touches-git'
    else id+=' ready'; fi
    echo "$age $tests $id"
}

# The only place that decides whether a change touches Git. It prints each place. In the program a
# changed function counts when it calls git, in tests only a changed line that calls git itself.
# A failure counts as touching Git.
touches_git() {
    printf '*.rs diff=rust\n*.sh diff=bash\n' > attributes
    ! git -C git -c core.attributesFile="$PWD/attributes" -c core.quotePath=false diff -W --no-renames \
        --no-ext-diff --no-color --src-prefix=a/ --dst-prefix=b/ "$1" "$2" -- ':!*.md' |
        awk '/^diff --git / { hunk = 0; file = $NF; sub(/^b\//, "", file); rust = file ~ /\.rs$/
                test = file ~ /(^|\/)tests?(\/|\.rs$)|\.test\.|^fixtures\/|testkit/; next }
            /^@@ / { hunk = 1; next }
            !hunk || (test && /^ /) || /^.[ \t]*(\/\/|#)/ { next }
            /["\047`]git["\047`]/ || /(^|[^A-Za-z0-9_])(run_)?git(_[a-z]+)*\(/ ||
                ((!rust || test) && /(^|[^A-Za-z0-9_.\/-])git +(-[cC] |[a-z])/) { hit = 1; print file ": " substr($0, 1, 100) }
            END { exit hit }'
}

# "run" holds the process ID and the start time of a run, because a restart uses numbers again.
started() { LC_ALL=C TZ=UTC ps -o lstart= -p "$1"; }
running() { [[ -s run && $(sed 1d run) == "$(started "$(head -n 1 run)")" ]]; }

look() {
    local fails list line sha id age verdict
    fails=$(cat fails 2> /dev/null || echo 0)
    echo $((fails + 1)) > fails
    if ((fails >= 12)); then
        echo "the last $fails looks failed" >> news
    else
        # A run whose shell was killed leaves its clone.
        if [[ -d work ]] && ! running && "$free" true; then rm -rf work run; fi
        list=$(heads)
        while read -r sha id; do
            [[ -n $sha ]] || continue
            line=$(judge "$sha" "$id")
            read -r age _ _ verdict <<< "$line"
            # A red run comes only once. The bot can still start another one.
            [[ -n $age && ! -e $sha.red ]] || continue
            if [[ $verdict == ready ]]; then
                if "$free" true; then
                    # Read news comes again after 30 minutes, because the run can have found a busy computer.
                    if [[ -z $(find "$sha.said" -mmin -30 2> /dev/null) ]] && ! grep -qsx "run $sha" news; then
                        echo "run $sha" >> news
                        touch "$sha.said"
                    fi
                    continue
                fi
                verdict=busy
            fi
            if ((age >= 3600)) && [[ ! -e $sha.wait && ($verdict != busy || ! -e $sha.log) ]]; then
                touch "$sha.wait"
                echo "wait $sha $verdict" >> news
            fi
        done <<< "$list"
    fi
    echo 0 > fails
    # Orca can lose a wake, so unread news wakes again after 30 minutes.
    [[ -s news && (news -nt woke || -z $(find woke -mmin -30)) ]] || return 1
    touch woke
}

# Prints all that must be the same before and after a run: main, the build and its jobs.
snapshot() {
    local list id line
    list=$(heads) && id=$(sed -n "s/^$1 //p" <<< "$list") && [[ -n $id ]] && line=$(judge "$1" "$id") &&
        echo "$(git -C git rev-parse main) $id ${line#* }"
}

run() {
    # The trap at the end runs after this function, so job is not local.
    local sha=$1 before tests after commit versions code; job=
    [[ $sha =~ ^[0-9a-f]{40}$ ]] || { echo "expected a full commit" >&2; return 2; }
    # The test of a killed run can still use the clone. The look at the computer can take long, so it
    # comes first and another run that started meanwhile is seen.
    if ! "$free" true || running; then echo "the computer is busy" >&2; return 75; fi
    # Of two runs that start together the last one stays.
    printf '%s\n%s\n' $$ "$(started $$)" > "run.$$" && mv "run.$$" run
    before=$(snapshot "$sha") || { echo "GitHub shows no dropped build for this head" >&2; return 1; }
    [[ $before == *' ready' ]] || { echo "refused: ${before##* }" >&2; return 1; }
    [[ $(head -n 1 run) == "$$" ]] || { echo "the computer is busy" >&2; return 75; }
    trap 'set +e; if [[ -n $job ]]; then kill -- "-$job"; wait "$job"; fi 2> /dev/null; rm -rf work run' EXIT
    trap 'exit 1' HUP INT TERM
    rm -rf work
    git clone -q --no-checkout git work
    git -C work checkout -q --detach "${before%% *}"
    git -C work -c user.name=mac-local -c user.email=mac-local@localhost merge -q --no-ff --no-edit "$sha"
    commit=$(git -C work rev-parse --short=8 HEAD)
    # The job gets its own process group, so the end of this shell can end all of it.
    set -m
    # Only macOS has sw_vers, so any other computer ends red here.
    (umask 022; cd work && sw_vers && exec env -u GH_TOKEN -u GITHUB_TOKEN -u SSH_AUTH_SOCK TARGET=aarch64-apple-darwin \
        CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 "$free" bash .github/scripts/mac-job.sh) \
        < /dev/null > "$sha.log" 2>&1 &
    job=$!
    set +m
    wait "$job" || {
        code=$?
        if ((code == 75)); then rm "$sha.log"; else touch "$sha.red"; fi
        echo "no status, the run ended with $code (75 is a busy computer), log $PWD/$sha.log" >&2
        return "$code"
    }
    job=
    after=$(snapshot "$sha") || after=
    [[ $after == "$before" ]] || { echo "no status: main, the head or the build changed" >&2; return 1; }
    # A part of the job runs with the Git of the system.
    versions=$({ git version; PATH=/usr/bin:/bin git version; } | cut -d ' ' -f 3 | sort -u | paste -sd / -)
    api "statuses/$sha" --silent -f state=success -f context=mac-local -f description="Mac job passed locally on \
$commit, macOS $(sw_vers -productVersion), Git $versions, $(date -u '+%F %H:%M') UTC"
    read -r _ _ tests _ <<< "$before"
    api "actions/jobs/$tests/rerun" --silent -X POST
    echo "mac-local is set for $sha and the job tests runs again"
}

case ${1-} in
    look) look ;;
    seen) if [[ -e news ]]; then mv news news.read && rm -f woke && cat news.read; fi ;;
    run) run "${2-}" ;;
    *) echo "usage: mac-local.sh look | seen | run SHA" >&2; exit 2 ;;
esac
