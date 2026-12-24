#!/usr/bin/env bash
# Replaces a mac job that GitHub dropped, on your own Mac. See docs/testing.md.
# Run a reviewed copy of main, never the copy of the tested change.
#   look      ends with 0 when there is news for the bot, else with 1. Starts no test.
#   seen      prints the news once: "run SHA", "wait SHA REASON" or a fault of the looks
#   run SHA   tests that head merged with main and reports it to GitHub
# MAC_LOCAL_STATE is a private folder. MAC_LOCAL_FREE is the full path of a program that runs its
# arguments and keeps the computer for them, or ends with 75 when the computer is busy.
set -euo pipefail
# File 9 is the lock of a run. One that the caller left open would make every look find a busy computer.
exec 9>&-

repo=Ellebam/ikarus
free=${MAC_LOCAL_FREE:?}
umask 077
mkdir -p "${MAC_LOCAL_STATE:?}"
cd "$MAC_LOCAL_STATE"
export GIT_CONFIG_GLOBAL=/dev/null GH_PROMPT_DISABLED=1
# A look during a run fetches main too, so each command has its own branch for it.
# Only a full name is safe, because Git takes a tag before a branch of the same name.
main=refs/heads/main-${1-}

# A command substitution forgets set -e, so the functions below pass each failure on themselves.
# Nothing but the program that keeps the computer may inherit file 9, the lock of a run.
api() { gh api "repos/$repo/$1" "${@:2}" 9>&-; }

# Prints "SHA RUN" for main and each finished pull request whose newest build is completed and red.
heads() {
    local list sha event branch runs
    list=$(api commits/main --jq '.sha + " push main"') || return
    list+=$'\n'$(api 'pulls?state=open&base=main&per_page=100' --jq '.[] | select(.draft == false and
        .head.repo.id == .base.repo.id and (.head.ref | startswith("hotfix/") | not)) |
        .head.sha + " pull_request " + .head.ref' --paginate) || return
    while read -r sha event branch; do
        [[ -n $sha ]] || continue
        runs=$(api "actions/workflows/slop.yml/runs?head_sha=$sha&event=$event&per_page=100" --jq '.workflow_runs[] |
            select(.head_repository.id == .repository.id) |
            [.head_branch, .id, .status, .conclusion // "none"] | @tsv' --paginate) || return
        # A draft, a fork or a hotfix can hold the same commit, so the branch must be the same too, as text.
        awk -F '\t' -v sha="$sha" -v branch="$branch" '$1 "" == branch "" {
            if ($3 == "completed" && $4 == "failure") print sha, $2
            exit }' <<< "$runs"
    done <<< "$list" | awk '!seen[$1]++'
}

# Prints "SECONDS-SINCE-THE-DROP TESTS-JOB MAC-JOB VERDICT" for a build whose mac job was dropped.
# Only the verdict "ready" lets our Mac replace the job.
judge() {
    local jobs age tests failed id notes red given
    jobs=$(api "actions/runs/$2/jobs?filter=all&per_page=100" --jq '.jobs[]' --paginate | jq -rs '
        def newest(n): [.[] | select(.name == n)] | max_by(.run_attempt);
        [.[] | select(.name == "mac")] as $mac |
        # A job that a later attempt only copied has no runner ID at all.
        ([$mac[] | select(.conclusion == "cancelled" and .runner_id == 0)] | sort_by(.run_attempt)) as $drops |
        select(newest("build").conclusion == "success" and newest("tests").conclusion == "failure" and
            ($drops | length) > 0 and all($mac[]; .status == "completed" and .conclusion != "success")) |
        [(now - ($drops[-1].completed_at | fromdateiso8601) | floor), newest("tests").id,
            any($mac[]; .conclusion != "cancelled" or (.runner_id // 0) > 0), $drops[-1].id] | join(" ")') || return
    [[ -n $jobs ]] || return 0
    read -r age tests failed id <<< "$jobs"
    # The last try counts here. A build that a person or a newer push stopped has another note.
    notes=$(api "check-runs/$id/annotations" --jq '.[].message') || return
    [[ $notes == *'not acquired by Runner'* ]] || return 0
    # This finds every try in every build of the same commit, with one line for each page.
    red=$(api "commits/$1/check-runs?check_name=mac&filter=all&per_page=100" --jq \
        'any(.check_runs[]; .conclusion == "failure" or .conclusion == "timed_out")' --paginate) || return
    given=$(api "commits/$1/status?per_page=100" --jq \
        'any(.statuses[]; .context == "mac-local" and .state == "success")' --paginate) || return
    [[ -d git ]] || git init -q --bare git || return
    git -C git fetch -q "https://github.com/$repo.git" "+refs/heads/main:$main" "$1" || return
    if [[ $failed$red == *true* ]]; then id+=' failed-before'
    elif [[ $given == *true* ]]; then id+=' status-set'
    elif ! git -C git merge-tree --write-tree "$main" "$1" > /dev/null; then id+=' conflict'
    else id+=' ready'; fi
    echo "$age $tests $id"
}

# Only one run or clean-up at a time. The system frees the lock when this shell ends, also after a kill.
# macOS has no flock command, but perl can lock the open file 9 of this shell.
hold() { [[ ! -L lock ]] && exec 9>> lock && perl -e 'use Fcntl ":flock"; open my $f, ">&=", 9 or die; exit !flock $f, LOCK_EX | LOCK_NB'; }

look() {
    local fails list line sha id age verdict
    fails=$(cat fails 2> /dev/null || echo 0)
    echo $((fails + 1)) > fails
    if ((fails >= 12)); then
        echo "the last $fails looks failed" >> news
    else
        # A run whose shell was killed leaves its clone.
        if [[ -d work ]]; then (if hold && "$free" true 9>&-; then rm -rf work; fi); fi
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
                elif (($? == 75)); then verdict=busy
                else verdict="free-failed"; fi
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
        [[ -n $line ]] && echo "$(git -C git rev-parse "$main") $id ${line#* }"
}

run() {
    # The trap at the end runs after this function, so job is not local.
    local sha=$1 before tests after commit versions code; job=
    [[ $sha =~ ^[0-9a-f]{40}$ ]] || { echo "expected a full commit" >&2; return 2; }
    # The test of a killed run can still use the clone, and then the computer is not free.
    # A missing program is no red test, so it is named here. The free program can set another PATH for the job.
    hold || { echo "the computer is busy with another run" >&2; return 75; }
    "$free" bash -c 'code=0; for p; do command -v "$p" > /dev/null || { echo "not in the PATH: $p" >&2; code=69; }; done
        exit "$code"' bash cargo rustc rustdoc node npm 9>&- || {
        code=$?
        echo "nothing started, MAC_LOCAL_FREE ended with $code (69 is a missing program, 75 a busy computer)" >&2
        return "$code"
    }
    before=$(snapshot "$sha" 9>&-) || { echo "GitHub shows no dropped build for this head" >&2; return 1; }
    [[ $before == *' ready' ]] || { echo "refused: ${before##* }" >&2; return 1; }
    trap 'set +e; if [[ -n $job ]]; then kill -- "-$job"; wait "$job"; fi 2> /dev/null; rm -rf work' EXIT
    trap 'exit 1' HUP INT TERM
    {
        rm -rf work
        git clone -q --no-checkout git work
        git -C work checkout -q --detach "${before%% *}"
        git -C work -c user.name=mac-local -c user.email=mac-local@localhost merge -q --no-ff --no-edit "$sha"
        commit=$(git -C work rev-parse --short=8 HEAD)
    } 9>&-
    # The job gets its own process group, so the end of this shell can end all of it.
    set -m
    # Any other computer than a Mac ends red here. The program that keeps the computer keeps the lock too,
    # but nothing that the test leaves running does.
    (umask 022; cd work && [[ $(uname) == Darwin ]] && sw_vers && exec env -u GH_TOKEN -u GITHUB_TOKEN -u SSH_AUTH_SOCK TARGET=aarch64-apple-darwin \
        CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 "$free" bash -c 'exec bash .github/scripts/mac-job.sh 9>&-') \
        < /dev/null > "$sha.log" 2>&1 &
    job=$!
    set +m
    wait "$job" || {
        code=$?
        if ((code == 75)); then rm "$sha.log"; else touch "$sha.red"; fi
        echo "no status, the run ended with $code (75 is a busy computer), log $PWD/$sha.log" >&2
        return "$code"
    }
    # Ends what a green test left running, also when it ignores the usual signal.
    kill -KILL -- "-$job" 2> /dev/null || true
    job=
    # A part of the job runs with the Git of the system.
    versions=$({ git version; PATH=/usr/bin:/bin git version; } 9>&- | cut -d ' ' -f 3 | sort -u | paste -sd / -)
    versions="macOS $(sw_vers -productVersion), Git $versions, $(date -u '+%F %H:%M') UTC"
    # GitHub takes no status that depends on its state, so nothing stands between this check and the status.
    after=$(snapshot "$sha" 9>&-) || after=
    [[ $after == "$before" ]] || { echo "no status: main, the head or the build changed" >&2; return 1; }
    api "statuses/$sha" --silent -f state=success -f context=mac-local \
        -f description="Mac job passed locally on $commit, $versions"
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
