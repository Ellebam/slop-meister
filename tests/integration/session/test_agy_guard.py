"""The agy guard refuses a shell command that a rendered deny names and allows every other one."""

import io
import json
import subprocess
import tomllib

import pytest

from slopmeister.paths import ROOT
from slopmeister.session import agy_guard

RENDERED = json.loads((ROOT / "dist/agy/settings.json").read_bytes())


def event(line):
    return {"toolCall": {"name": "run_command", "args": {"CommandLine": line}}, "stepIdx": 1}


@pytest.fixture
def home(tmp_path):
    settings = tmp_path / agy_guard.SETTINGS
    settings.parent.mkdir(parents=True)
    settings.write_text(json.dumps(RENDERED))
    return tmp_path


@pytest.mark.parametrize(
    "line",
    [
        "echo agy-plain",
        "printf 'a\\nb\\n' | wc -l",
        "gh pr merge 12 --squash",
        "gh pr merge",
        "git status && git log -1",
        "gh pr mergeable-check",
        "op reader --version",
        "git log -1 --format='%h > %s' 2>/dev/null",
        "dotnet --version && done-check",
        "pkill -f agy-probe",
        "gh api repos/o/r/issues | grep -F title",
        "gh api --method GET repos/o/r/issues --jq '.[].title'",
        "gh api -X GET repos/o/r/pulls -f state=open",
        "gh api -X GET repos/o/r/pulls -if state=open",
        "glab ci get -p 123",
        "glab api --method GET projects/1/pipelines",
        "op desktop -- env",
    ],
)
def test_an_allowed_command_runs(home, line):
    """Bug: agy asks or refuses before a plain, API or judged command, so a worker or bot waits."""
    assert agy_guard.decision(event(line), str(home)) == {"decision": "allow"}


@pytest.mark.parametrize(
    ("line", "rule"),
    [
        ("gh auth login --help", "command(gh auth login)"),
        ("echo x | gh auth login", "command(gh auth login)"),
        ("true && gh auth token", "command(gh auth token)"),
        ("echo $(gh  auth   token)", "command(gh auth token)"),
        ("python3 /x/service-actions/jira-write/entry.py --issue 1", "regex:.*/service-actions"),
        ("GH_PAGER= gh auth token", "command(gh auth token)"),
        ("cd /x && env GH_X=1 gh auth token", "command(gh auth token)"),
        ('gh auth "login" --help', "command(gh auth login)"),
        ("if true; then gh auth login; fi", "command(gh auth login)"),
        ("while true; do gh auth token; done", "command(gh auth token)"),
        ("gh auth login>/dev/null", "command(gh auth login)"),
        ("gh auth 2>/dev/null login", "command(gh auth login)"),
        ("gh auth \\\nlogin", "command(gh auth login)"),
        ("gh pr merge 1 --admin", "command(gh pr merge * --admin*)"),
        (
            "az repos pr update --status completed --bypass-policy true",
            "command(az repos pr update --status completed --b*)",
        ),
        ("glab mr create --fill -y", "command(glab mr create --fill*)"),
        ("gh api --method POST repos/o/r/issues", "gh\\ api"),
        ("glab ci get --with-variables", "command(glab ci get --with-variables*)"),
        ("glab ci get -p 123 --with-variables", "command(glab ci get * --with-variables*)"),
        ("glab pipe get --with-variables", "command(glab pipe get --with-variables*)"),
        ("glab pipeline get --with-variables", "command(glab pipeline get --with-variables*)"),
    ],
)
def test_a_denied_command_is_refused_with_its_rule(home, line, rule):
    """Bug: agy ignores the settings deny list and runs a forbidden secret or prompt command."""
    answer = agy_guard.decision(event(line), str(home))
    assert answer["decision"] == "deny"
    assert rule in answer["reason"]


def test_apply_patch_allows_workspace_and_refuses_private_memory(home):
    """Bug: blanket apply_patch deny blocked normal workspace patches in agy, while private
    memory folders still need targeted protection like Codex's memory_guard."""
    work = home / "work"
    work.mkdir()
    (home / ".codex/memories").mkdir(parents=True)
    ok = "apply_patch <<'EOF'\n*** Begin Patch\n*** Update File: notes.md\n*** End Patch\nEOF\n"
    bad = (
        "apply_patch <<'EOF'\n*** Begin Patch\n"
        "*** Add File: ../home/.codex/memories/a.md\n*** End Patch\nEOF\n"
    )
    bad_abs = (
        f"apply_patch <<'EOF'\n*** Begin Patch\n"
        f"*** Add File: {home}/.codex/memories/a.md\n*** End Patch\nEOF\n"
    )
    assert agy_guard.decision(in_folder(ok, work), str(home)) == {"decision": "allow"}
    assert agy_guard.decision(in_folder(bad_abs, work), str(home))["decision"] == "deny"
    assert agy_guard.decision(event(bad), str(home))["decision"] == "deny"


@pytest.mark.parametrize(
    "line",
    [
        "glab api --method GET projects/1/pipelines",
        "glab api -X GET --hostname git.example projects/1/merge_requests/1/discussions",
        "glab api -X GET projects/1/pipelines | jq 'keys'",
    ],
)
def test_safe_gitlab_api_reads_run(home, line):
    """Bug: agy blanket-denied routine GitLab API GET reads that Claude allowed."""
    assert agy_guard.decision(event(line), str(home)) == {"decision": "allow"}


@pytest.mark.parametrize(
    "line",
    [
        "glab api projects/1/variables",
        "glab api -X GET projects/1/variables",
        "glab api --hostname git.example -X GET projects/1/triggers",
        "glab api -X GET projects/1/%76ariables",
        "glab api graphql -f query='{ currentUser { id } }'",
        "sh -c 'glab api projects/1/access_tokens'",
    ],
)
def test_gitlab_api_secret_routes_are_refused(home, line):
    """Bug: a GitLab credential endpoint read returns secret values outside op."""
    answer = agy_guard.decision(event(line), str(home))
    assert answer["decision"] == "deny"
    assert "command(glab api" in answer["reason"]


def test_an_operator_deny_in_the_global_file_is_refused(home):
    settings = home / agy_guard.SETTINGS
    data = json.loads(settings.read_text())
    data["permissions"]["deny"].append("command(rm -rf)")
    settings.write_text(json.dumps(data))
    assert agy_guard.decision(event("rm -rf /tmp/x"), str(home))["decision"] == "deny"


@pytest.mark.parametrize(
    "raw",
    ["not json", "[]", json.dumps({"toolCall": {"args": {}}}), json.dumps(event(5))],
    ids=["invalid", "not-an-object", "no-command", "not-a-string"],
)
def test_an_unreadable_event_is_denied(home, monkeypatch, capsys, raw):
    """Bug: an event the guard could not read let the command through."""
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setattr("sys.stdin", io.StringIO(raw))
    agy_guard.main()
    assert json.loads(capsys.readouterr().out)["decision"] == "deny"


@pytest.mark.parametrize("content", [None, "{}", '{"permissions": {"deny": [1]}}'])
def test_a_missing_or_invalid_settings_file_denies(tmp_path, content):
    """Bug: without a readable deny list the guard allowed every command."""
    if content is not None:
        settings = tmp_path / agy_guard.SETTINGS
        settings.parent.mkdir(parents=True)
        settings.write_text(content)
    assert agy_guard.decision(event("echo x"), str(tmp_path))["decision"] == "deny"


def test_the_launcher_answers_deny_when_the_guard_cannot_start(tmp_path):
    """Bug: a guard that failed to import printed nothing, and agy ran the command."""
    launcher = ROOT / "plots/home/bin/slopmeister-prompt"
    result = subprocess.run(
        [launcher, "agy-guard"],
        input=json.dumps(event("echo x")),
        capture_output=True,
        text=True,
        env={"HOME": str(tmp_path), "PATH": "/usr/bin:/bin"},
        check=False,
    )
    assert result.returncode == 0
    assert json.loads(result.stdout)["decision"] == "deny"


SEND = "/Applications/Orca.app/Contents/Resources/bin/orca terminal send --terminal t --text hi"
CLOSE = "/usr/bin/orca-ide terminal close --terminal t"


def in_folder(line, cwd):
    return {**event(line), "cwd": str(cwd)}


@pytest.fixture
def bot(home):
    folder = home / agy_guard.BOTS / "example"
    (folder / "notes").mkdir(parents=True)
    return folder


@pytest.mark.parametrize(
    "line",
    [SEND, CLOSE, f"echo x && {SEND}"],
)
@pytest.mark.parametrize("sub", ["", "notes"])
def test_a_bot_home_types_into_its_workers_terminals(home, bot, line, sub):
    """Bug: a bot on agy could not answer its worker's prompt or send it a command."""
    assert agy_guard.decision(in_folder(line, bot / sub), str(home)) == {"decision": "allow"}


@pytest.mark.parametrize(
    "cwd",
    ["worktree", "bots", "escape", "link", "gone", "relative", "number", None],
)
def test_terminal_input_outside_a_bot_home_is_refused(home, bot, cwd):
    """Bug: a launched worker or an unknown folder typed into another agent's terminal."""
    worktree = home / "worktree"
    worktree.mkdir()
    (bot / "link").symlink_to(worktree)
    folders = {
        "worktree": str(worktree),
        "bots": str(home / agy_guard.BOTS),
        "escape": f"{bot}/../../../worktree",
        "link": str(bot / "link"),
        "gone": str(home / agy_guard.BOTS / "gone"),
        "relative": ".orca/bots/example",
        "number": 5,
    }
    answer = agy_guard.decision({**event(SEND), "cwd": folders.get(cwd)}, str(home))
    assert answer["decision"] == "deny"
    assert f"command({' '.join(SEND.split()[:3])})" in answer["reason"]


@pytest.mark.parametrize(
    ("line", "rule"),
    [
        ("gh auth token", "command(gh auth token)"),
        ("glab api projects/1/variables", "command(glab api *variables*)"),
        (SEND, "command(regex:.*orca terminal send.*)"),
    ],
)
def test_every_other_deny_holds_in_a_bot_home(home, bot, line, rule):
    """Bug: the bot home exception lifted a deny beyond terminal_input prefixes."""
    settings = home / agy_guard.SETTINGS
    data = json.loads(settings.read_text())
    data["permissions"]["deny"].append("command(regex:.*orca terminal send.*)")
    settings.write_text(json.dumps(data))
    answer = agy_guard.decision(in_folder(line, bot), str(home))
    assert answer["decision"] == "deny"
    assert rule in answer["reason"]


def test_the_lifted_rules_are_the_contracts_terminal_input():
    """Bug: a renamed terminal_input prefix left the bot refused or lifted an unrelated rule."""
    contract = tomllib.loads((ROOT / "src/permissions.toml").read_text())
    prefixes = {
        prefix
        for entry in contract["command"]
        if entry.get("terminal_input")
        for prefix in entry["prefixes"]
    }
    assert set(agy_guard.TERMINAL_INPUT) == prefixes
    assert {f"command({p})" for p in prefixes} <= set(RENDERED["permissions"]["deny"])


def test_a_worker_cannot_borrow_a_bot_home_through_the_command_folder(home, bot):
    """Bug: a worker named a bot home as its command's own folder and typed into a terminal."""
    worker = in_folder(SEND, home)
    worker["toolCall"]["args"]["Cwd"] = str(bot)
    answer = agy_guard.decision(worker, str(home))
    assert answer["decision"] == "deny"
    assert f"command({' '.join(SEND.split()[:3])})" in answer["reason"]


def test_session_denies_add_to_the_global_list(home):
    """Bug: a deny plot's Git rules reach agy only as settings, which agy does not apply, so a
    worker pushes or commits without the operator's order."""
    session = json.dumps(["command(git push)", "command(git commit)"])
    for line in ("git push origin x", "cd /w && git commit -m x", "gh auth token"):
        assert agy_guard.decision(event(line), str(home), session)["decision"] == "deny", line
    assert agy_guard.decision(event("git status"), str(home), session) == {"decision": "allow"}
    assert agy_guard.decision(event("git push"), str(home)) == {"decision": "allow"}


@pytest.mark.parametrize(
    "session",
    ["", "not json", '"command(git push)"', "[1]", "{}", '["command(git push)", "read_file(/x)"]'],
)
def test_an_unreadable_session_list_is_denied(home, session):
    """Bug: a damaged session list silently drops the plot's Git denies."""
    answer = agy_guard.decision(event("git status"), str(home), session)
    assert answer["decision"] == "deny"
    assert "cannot check" in answer["reason"]


HELPER = "python3 *.claude/skills/deliver/scripts/deliver.py"
PUSH = json.dumps(
    [f"command({rule})" for rule in ("git push", "git -C * push", "git -C * push *", HELPER)]
    + [f"command({HELPER} *)"]
)


@pytest.mark.parametrize(
    "line",
    [
        'git -C "/w/Clone (work)/wt" push origin x',
        "git -C '/w/Clone (work)/wt' push",
        r"git -C /w/Clone\ \(work\)/wt push",
        'python3 "/w/Clone (work)/wt/.claude/skills/deliver/scripts/deliver.py" push-only',
        'echo "$(git push)"',
        "echo \"$(git -C '/w/Clone (work)/wt' push)\"",
        "echo \"`python3 '/w/Clone (work)/wt/.claude/skills/deliver/scripts/deliver.py'`\"",
        'echo "$(git -C "/w/Clone (work)/wt" push)"',
        r'echo "`git -C \"/w/Clone (work)/wt\" push`"',
    ],
)
def test_a_quoted_path_with_parentheses_is_checked_whole(home, line):
    """Bug: a worktree below a folder such as `Clone (work)` let a push through, because the
    parentheses inside the quoted path split the command before it was matched."""
    assert agy_guard.decision(event(line), str(home), PUSH)["decision"] == "deny", line
    controls = ('git -C "/w/Clone (work)/wt" status', 'echo "$(git -C "/w/a (b)" status)"')
    for control in (*controls, 'git log --grep "(push)"', 'echo "a (b) c"'):
        assert agy_guard.decision(event(control), str(home), PUSH) == {"decision": "allow"}


@pytest.mark.parametrize(
    "line",
    [
        'cat <(git -C "/w/Clone (work)/wt" push)',
        'git -C "/w/R&D/wt" push',
        r"git -C /w/R\&D/wt push",
        'git -C "/w/a;b" "push"',
        'git -C "$(pwd)" push origin x',
        "git -C `pwd` push",
        'python3 "/w/R&D/.claude/skills/deliver/scripts/deliver.py" --push-only',
        "echo \"$(git -C '/w/R&D/wt' push)\"",
        'echo "$(git -C "$(pwd)" push)"',
        "echo \"`git -C '/w/R&D/wt' push`\"",
        "echo \"$(python3 '/w/R&D/.claude/skills/deliver/scripts/deliver.py' push-only)\"",
        "cat <<EOF\nit's\nEOF\ngit push",
        "# it's done\ngit push",
        r"echo $'a\'b'; git push",
        "$'git' push",
        'bash -c "cd /w && git -C /w/wt push"',
        "sh -c 'git push'",
        "sudo -u x bash -lc 'git push'",
        'GIT_SSH_COMMAND="ssh -i key" git push',
        "git &>/dev/null push",
        "sh -c -- 'git push'",
        "sh -o errexit -c 'git push'",
        "echo $(case x in x) git push;; esac)",
    ],
)
def test_a_substitution_or_quoted_separator_stays_in_its_command(home, line):
    """Bug: a separator in a quoted path, a path from a substitution or a process substitution
    split a push into parts that no rule matched, also inside a quoted substitution."""
    assert agy_guard.decision(event(line), str(home), PUSH)["decision"] == "deny", line
    controls = ('git -C "$(pwd)" status', 'git -C "/w/R&D/wt" status', "cat <(git log)")
    for control in (
        *controls,
        'echo "x; y" | grep push',
        "echo $((1 + 2))",
        'echo "git push"',
        "bash -c 'git status'",
    ):
        assert agy_guard.decision(event(control), str(home), PUSH) == {"decision": "allow"}


def test_a_line_too_deep_to_read_is_denied(home):
    """Bug: a line nested past the recursion limit crashes the guard instead of answering."""
    answer = agy_guard.decision(event("echo " + "$(x " * 2000), str(home), PUSH)
    assert answer["decision"] == "deny" and "RecursionError" in answer["reason"]
