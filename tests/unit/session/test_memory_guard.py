"""The Codex memory guard refuses a patch into a private memory folder and nothing else."""

import io
import json

import pytest

from slopmeister.session import memory_guard

FOLDERS = ["~/.claude/projects/*/memory", "~/.codex/memories"]


def patch(*lines):
    return "\n".join(["*** Begin Patch", *lines, "*** End Patch"]) + "\n"


def event(text, cwd, tool="apply_patch"):
    return {"tool_name": tool, "tool_input": {"command": text}, "cwd": str(cwd)}


@pytest.fixture
def home(tmp_path):
    (tmp_path / "home/.codex").mkdir(parents=True)
    (tmp_path / "work").mkdir()
    return tmp_path / "home"


def _denied(ev, folders, home):
    return memory_guard._reason(ev, folders, home) is not None


@pytest.mark.parametrize(
    ("text", "cwd"),
    [
        (patch("*** Add File: ../home/.codex/memories/a.md", "+x"), "work"),
        (patch("*** Update File: /HOME/.claude/projects/p/memory/a.md"), "work"),
        (patch("*** Delete File: home/.codex/memories/deep/a.md"), "."),
        (patch("*** Update File: notes.md", "*** Move to: ../home/.codex/memories/a.md"), "work"),
        (patch("  *** Add File: ../home/.codex/memories/a.md", "+x"), "work"),
        (patch("*** Add File: link/a.md", "+x"), "work"),
    ],
    ids=["relative", "absolute", "delete", "move", "indented", "symlinked-parent"],
)
def test_a_patch_into_a_memory_folder_is_denied(home, text, cwd):
    """Bug: a path form the guard did not resolve wrote into a memory folder unrefused."""
    (home.parent / "work/link").symlink_to(home / ".codex/memories")
    text = text.replace("/HOME", str(home))
    assert _denied(event(text, home.parent / cwd), FOLDERS, str(home))


def _denied(ev, folders, home):
    return memory_guard._reason(ev, folders, home) is not None


@pytest.mark.parametrize(
    "text",
    [
        patch("*** Add File: notes.md", "+~/.codex/memories is only named here"),
        patch("*** Add File: ../home/.codex/memories_old/a.md", "+x"),
        patch("*** Add File: ../home/.claude/projects/memory/a.md", "+x"),
    ],
    ids=["mention", "sibling", "missing-project"],
)
def test_an_ordinary_patch_is_allowed(home, text):
    assert not _denied(event(text, home.parent / "work"), FOLDERS, str(home))


def _denied(ev, folders, home):
    return memory_guard._reason(ev, folders, home) is not None


@pytest.mark.parametrize("program", ["apply_patch", "applypatch"])
def test_a_patch_inside_a_shell_command_is_denied(home, program):
    """Bug: Codex applied a heredoc patch from its shell tool, which reaches the hook as Bash."""
    text = program + " <<'EOF'\n" + patch("*** Add File: ../home/.codex/memories/a.md") + "EOF\n"
    assert _denied(event(text, home.parent / "work", "Bash"), FOLDERS, str(home))


# Shows patch text without applying it, so the header starts a line but no patch program runs.
SHOWN = "cat <<'EOF'\n*** Add File: ../home/.codex/memories/a.md\nEOF\n"


def _denied(ev, folders, home):
    return memory_guard._reason(ev, folders, home) is not None


@pytest.mark.parametrize("text", ["echo hi > notes.md", "cat ~/.codex/memories/a.md", SHOWN])
def test_a_shell_command_without_a_patch_is_allowed(home, text):
    assert not _denied(event(text, home.parent / "work", "Bash"), FOLDERS, str(home))


def test_a_folder_itself_is_not_a_write_inside_it(home):
    text = patch("*** Add File: ../home/.codex/memories", "+x")
    assert not _denied(event(text, home.parent / "work"), FOLDERS, str(home))


def _denied(ev, folders, home):
    return memory_guard._reason(ev, folders, home) is not None


@pytest.mark.parametrize(
    "raw",
    [
        "{ not json",
        "[]",
        json.dumps({"tool_name": "apply_patch", "tool_input": {}, "cwd": "/w"}),
        json.dumps({"tool_name": "apply_patch", "tool_input": {"command": "x"}, "cwd": "w"}),
    ],
    ids=["invalid", "not-an-object", "no-patch", "relative-cwd"],
)
def test_an_unreadable_event_is_denied(home, monkeypatch, capsys, raw):
    """Bug: an event the guard could not read let the write through."""
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setattr("sys.stdin", io.StringIO(raw))
    memory_guard.main(FOLDERS)
    decision = json.loads(capsys.readouterr().out)["hookSpecificOutput"]
    assert decision["permissionDecision"] == "deny"


def test_another_tool_and_an_allowed_patch_print_nothing(home, monkeypatch, capsys):
    monkeypatch.setenv("HOME", str(home))
    for raw in ({"tool_name": "exec_command"}, event(patch("*** Add File: a.md"), home)):
        monkeypatch.setattr("sys.stdin", io.StringIO(json.dumps(raw)))
        memory_guard.main(FOLDERS)
    assert capsys.readouterr().out == ""


def test_a_linked_store_is_guarded_by_its_real_path(tmp_path):
    """Bug: a patch naming the real folder behind a linked ~/.codex slipped past the guard."""
    home, store = tmp_path / "home", tmp_path / "elsewhere/codex"
    (store / "memories").mkdir(parents=True)
    home.mkdir()
    (home / ".codex").symlink_to(store)
    text = patch(f"*** Add File: {store}/memories/a.md", "+x")
    assert _denied(event(text, tmp_path), FOLDERS, str(home))


def test_a_differently_cased_folder_is_denied(home):
    """Bug: on a case-insensitive macOS volume ~/.codex/Memories is the memory folder itself."""
    text = patch("*** Add File: ../home/.Codex/Memories/a.md", "+x")
    assert _denied(event(text, home.parent / "work"), FOLDERS, str(home))


def test_a_linked_memory_folder_is_guarded_where_it_points(tmp_path):
    """Bug: a patch naming the real place of a linked project memory folder was allowed."""
    home, real = tmp_path / "home", tmp_path / "elsewhere/memory"
    real.mkdir(parents=True)
    (home / ".claude/projects/p").mkdir(parents=True)
    (home / ".claude/projects/p/memory").symlink_to(real)
    text = patch(f"*** Add File: {real}/a.md", "+x")
    assert _denied(event(text, tmp_path), FOLDERS, str(home))


def _denied(ev, folders, home):
    return memory_guard._reason(ev, folders, home) is not None


@pytest.mark.parametrize(
    "cmd",
    [
        "glab api --method GET projects/1/pipelines",
        "glab api -X GET --hostname git.example projects/1/merge_requests/1/discussions",
        "glab api -X GET projects/1/pipelines | jq 'keys'",
        "glab api -X GET projects/1/jobs | grep -F failed",
        "glab ci get -p 123",
        "glab ci get --branch main --output json",
    ],
)
def test_safe_gitlab_api_reads_are_allowed(home, cmd):
    """Bug: Codex blanket-denied routine GitLab API or pipeline reads or piped jq 'keys'."""
    assert not _denied(event(cmd, home, "Bash"), FOLDERS, str(home))


@pytest.mark.parametrize(
    "cmd",
    [
        "glab api projects/1/variables",
        "glab api -X GET projects/1/variables",
        "glab api --hostname git.example -X GET projects/1/variables",
        "glab api --method GET projects/1/access_tokens",
        "glab api -X GET projects/1/%76ariables",
        "glab api graphql -f query='{ currentUser { id } }'",
        "sh -c 'glab api projects/1/variables'",
        "GITLAB_HOST=git.example glab api projects/1/triggers",
        "glab 'api' 'projects/1/secure_files'",
        "glab ci get --with-variables",
        "glab ci get -p 123 --with-variables",
        "glab pipe get --with-variables",
        "glab pipeline get --with-variables",
        "glab 'ci' get --with-variables",
        "sh -c 'glab ci get -b main --with-variables'",
    ],
)
def test_gitlab_api_secret_routes_are_denied(home, monkeypatch, capsys, cmd):
    """Bug: relaxing blanket glab api denials in Codex let GitLab credential endpoints through."""
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setattr("sys.stdin", io.StringIO(json.dumps(event(cmd, home, "Bash"))))
    memory_guard.main(FOLDERS)
    decision = json.loads(capsys.readouterr().out)["hookSpecificOutput"]
    assert decision["permissionDecision"] == "deny"
    assert "GitLab API" in decision["permissionDecisionReason"]


def test_gitlab_secret_tokens_and_memory_paths_match_permission_contract():
    """Bug: memory_guard's token or memory-folder list drifted from src/permissions.toml."""
    from slopmeister.paths import ROOT
    from slopmeister.render.settings import permission_contract

    contract = permission_contract(ROOT / "src/permissions.toml")
    glab = next(entry for entry in contract["command"] if entry["prefix"] == "glab api")
    ci_entries = [
        entry
        for entry in contract["command"]
        if entry["prefix"] in memory_guard.GITLAB_CI_GET_PREFIXES
    ]
    assert set(memory_guard.GITLAB_SECRET_TOKENS) == set(glab["deny_tokens"])
    assert {entry["prefix"] for entry in ci_entries} == set(memory_guard.GITLAB_CI_GET_PREFIXES)
    for entry in ci_entries:
        assert set(memory_guard.GITLAB_CI_GET_TOKENS) == set(entry["deny_tokens"])
    assert tuple(contract["private_memory"]["paths"]) == memory_guard.PRIVATE_MEMORY_PATHS


@pytest.mark.parametrize(
    "cmd",
    [
        "defaults write -g AppleLanguages -array de",
        "defaults write -globalDomain AppleLanguages -array de",
        "defaults write NSGlobalDomain AppleLanguages -array de",
        'defaults write "/sim/Library/Preferences/.GlobalPreferences" AppleLanguages -array de',
        "defaults write /sim/.GlobalPreferences.plist AppleLanguages -array de",
        "defaults delete -g",
        "defaults delete -g AppleLanguages",
        "defaults delete /sim/.GlobalPreferences AppleLanguages",
        "defaults -currentHost write -g AppleLanguages -array de",
        "defaults -host mymac write -g AppleLanguages -array de",
        "/usr/bin/defaults write -g AppleLanguages -array de",
        "sh -c 'defaults write -g AppleLanguages -array de'",
        "echo " + "$(x " * 2000,
    ],
)
def test_host_global_defaults_writes_are_denied_with_simctl_hint(home, monkeypatch, capsys, cmd):
    """Bug: host-side defaults writes on global preferences modify host macOS user settings."""
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setattr("sys.stdin", io.StringIO(json.dumps(event(cmd, home, "Bash"))))
    memory_guard.main(FOLDERS)
    decision = json.loads(capsys.readouterr().out)["hookSpecificOutput"]
    assert decision["permissionDecision"] == "deny"
    assert "xcrun simctl spawn <udid> defaults write -g" in decision["permissionDecisionReason"]


@pytest.mark.parametrize(
    "cmd",
    [
        "xcrun simctl spawn 1234 defaults write -g AppleLanguages -array de",
        "xcrun simctl spawn booted defaults delete -g AppleLanguages",
        "defaults",
        "defaults -host",
        "defaults write",
        "defaults read -g AppleLanguages",
        "defaults read /sim/.GlobalPreferences AppleLanguages",
        "defaults write com.example.app Locale de",
        "defaults -host box.GlobalPreferences write com.example.app Locale de",
        "echo write -g AppleLanguages",
    ],
)
def test_simctl_defaults_and_defaults_reads_are_allowed(home, cmd):
    assert not _denied(event(cmd, home, "Bash"), FOLDERS, str(home))


def test_secret_run_guard_refuses_global_defaults_and_recursion(tmp_path, monkeypatch):
    from slopmeister.session import secret_approval, secret_run

    rules = tmp_path / secret_run.RULES
    rules.parent.mkdir(parents=True)
    rules.write_text(json.dumps({"permissions": {"deny": []}}))
    monkeypatch.setenv(secret_approval.WORKSPACE, str(tmp_path))
    for blocked in (
        ["defaults", "write", "/sim/.GlobalPreferences", "AppleLanguages"],
        ["/usr/bin/defaults", "write", "-g", "AppleLanguages"],
        ["sh", "-c", "echo " + "$(x " * 2000],
    ):
        with pytest.raises(ValueError, match="xcrun simctl spawn <udid> defaults write -g") as err:
            secret_run.guard(blocked, "run")
        assert "also inside op run" in str(err.value)
    secret_run.guard(["xcrun", "simctl", "spawn", "1", "defaults", "write", "-g", "k"], "run")
