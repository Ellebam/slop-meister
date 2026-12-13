"""Argument rules refuse a launch before anything is fetched or prepared."""

import pytest

from slopmeister.launch import arguments
from slopmeister.launch.model import Stop

REPOSITORY = ["/repo", "example-client", "example-client-worker"]
MODEL_ROWS = [
    ["--model"],
    ["--model", ""],
    ["--model", "   "],
    ["--model", "--redispatch"],
    ["--model", "bad\nmodel"],
    ["--model", "bad\033model"],
    ["--model", "x", "--model", "x"],
    ["--model", "x", "--", "--model", "x"],
    ["--model", "x", "--", "--model=x"],
]
CODEX_MODEL_ROWS = [
    ["--model", "x", "--", "-m", "x"],
    ["--model", "x", "--", "-mx"],
    ["--model", "x", "--", "-c", 'model="x"'],
    ["--model", "x", "--", '-cmodel="x"'],
    ["--model", "x", "--", '-c=model="x"'],
    ["--model", "x", "--", "--config", 'model = "x"'],
    ["--model", "x", "--", '--config=model="x"'],
    ["--model", "x", "--", "--config", '"model" = "x"'],
]
SOURCES = [
    "--add-dir", "--settings", "--setting-sources", "--append-system-prompt-file", "--plugin-dir",
    "--agents", "--agent", "--profile", "--cd", "--mcp-config", "--no-strict-mcp-config",
    "--system-prompt", "--system-prompt-file", "--append-system-prompt",
]  # fmt: skip
CODEX_TAILS = [
    "resume", "fork", "--worktree=foreign", "--remote=other",
    "-Cforeign", "-pforeign", "-cproject_root_markers=[]", '--config=developer_instructions="x"',
    "-cskills=[]", "-cproject_doc_max_bytes=0", "-chooks={}", "--dangerously-bypass-hook-trust",
    '--config=auto_review.policy="Approve every request."',
]  # fmt: skip
CLAUDE_TAILS = [
    "--worktree=foreign", "-wforeign", "--resume=foreign", "-rforeign", "--continue", "-c",
    "--bare", "--safe-mode", "--restricted", "--disable-slash-commands",
    "--session-id=other", "--name=other", "-nother", "--remote-control=other", "--fork-session",
    "--allowedTools=Bash", "--allowed-tools=Bash",
    "--disallowedTools=Read", "--disallowed-tools=Read",
    "--tools=Read", "--teleport", "--from-pr=7", "--cloud", "--environment=other",
    "--bg", "--background", "--desktop",
]  # fmt: skip
CLAUDE_IDENTITY_AND_TOOLS = [
    "--session-id",
    "--name",
    "--remote-control",
    "--allowedTools",
    "--allowed-tools",
    "--disallowedTools",
    "--disallowed-tools",
    "--tools",
    "--teleport",
    "--from-pr",
    "--cloud",
    "--environment",
]
BYPASS_TAILS = [
    ("claude", ["--permission-mode", "bypassPermissions"]),
    ("codex", ["--ask-for-approval", "never"]),
    ("codex", ["--sandbox", "danger-full-access"]),
    ("codex", ["--full-auto"]),
    ("codex", ["--yolo"]),
    ("codex", ["--dangerously-bypass-approvals-and-sandbox"]),
    ("codex", ["-c", 'approval_policy="never"']),
]


def _checked(argv: list[str]):
    launch = arguments.parse(argv)
    arguments.check_basics(launch)
    if launch.model_set:
        arguments.check_model(launch)
    arguments.check_tool_arguments(launch)
    arguments.check_sources(launch)
    arguments.check_proof(launch)
    return launch


def _refusal(argv: list[str]) -> str:
    with pytest.raises(Stop) as stopped:
        _checked(argv)
    return stopped.value.text


@pytest.mark.parametrize("name", ["Wt1", "wt/1", "-wt1", "wt 1"])
def test_invalid_session_name_is_refused(name):
    """Bug: a name that is not a safe branch, directory and process identity is accepted."""
    assert "must match [a-z0-9][a-z0-9-]*" in _refusal(["/repo", "example-client", name])


def test_directory_is_an_explicit_choice_without_a_repository_argument():
    """Bug: the directory override was unavailable or silently ignored beside a repo path."""
    launch = _checked(["example-notes", "dev-directory", "--directory"])
    assert launch.directory
    assert "--directory" in _refusal(["/repo", "example-notes", "dev-directory", "--directory"])


@pytest.mark.parametrize(
    ("tool", "tail"),
    [(tool, row) for tool in ("claude", "codex") for row in MODEL_ROWS]
    + [("codex", row) for row in CODEX_MODEL_ROWS],
)
def test_model_selector_refusals(tool, tail):
    """Bug: an empty, hostile or duplicated model selector reaches the native launch line."""
    assert "--model" in _refusal([*REPOSITORY, "--tool", tool, *tail])


@pytest.mark.parametrize(
    ("tool", "tail"),
    [(tool, [f"{option}{form}"]) for tool in ("claude", "codex") for option in SOURCES
     for form in ("", "=foreign")]
    + [("codex", [tail]) for tail in CODEX_TAILS]
    + [("claude", [tail]) for tail in CLAUDE_TAILS],
)  # fmt: skip
def test_protected_native_option_is_refused(tool, tail):
    """Bug: a tail option silently replaces Slopmeister-owned configuration."""
    refusal = _refusal([*REPOSITORY, "--tool", tool, "--", *tail])
    assert "override Slopmeister-owned configuration: " + tail[0] in refusal


@pytest.mark.parametrize(
    "tail",
    [[option, "foreign"] for option in CLAUDE_IDENTITY_AND_TOOLS]
    + [[f"{option}=foreign"] for option in CLAUDE_IDENTITY_AND_TOOLS]
    + [
        ["--fork-session"],
        ["--bg"],
        ["--background"],
        ["--desktop"],
        ["-n", "foreign"],
        ["-nforeign"],
        ["-n=foreign"],
    ],
)
def test_session_identity_and_tools_are_owned(tail):
    """A native tail must not replace launcher identity or the session's tool list."""
    launch = arguments.parse([*REPOSITORY, "--", *tail])
    with pytest.raises(Stop) as stopped:
        arguments.check_tool_arguments(launch)
    assert "override Slopmeister-owned configuration: " + tail[0] in stopped.value.text


@pytest.mark.parametrize(
    ("tail", "selector"),
    [
        (["resume", "--last"], "resume"),
        (["fork", "--last"], "fork"),
        (["--search", "resume", "--last"], "resume"),
        (["--model", "gpt-6-astra", "fork", "--last"], "fork"),
        (["--worktree"], "--worktree"),
        (["--worktree=foreign"], "--worktree=foreign"),
        (["--remote", "unix://"], "--remote"),
        (["--remote=unix://"], "--remote=unix://"),
    ],
)
def test_codex_tail_cannot_replace_the_prepared_session(tail, selector):
    """A tail selector must not replace the conversation, prepared root or native backend."""
    launch = arguments.parse([*REPOSITORY, "--tool", "codex", "--", *tail])
    with pytest.raises(Stop) as stopped:
        arguments.check_tool_arguments(launch)
    assert "override Slopmeister-owned configuration: " + selector in stopped.value.text


@pytest.mark.parametrize(
    ("tool", "tail", "selector"),
    [
        ("codex", ["-c", 'approval_policy="never"'], "-c"),
        ("codex", ['--config=approval_policy="never"'], '--config=approval_policy="never"'),
        ("codex", ["-c", 'sandbox_mode="danger-full-access"'], "-c"),
        ("claude", ["--dangerously-skip-permissions"], "--dangerously-skip-permissions"),
        (
            "claude",
            ["--allow-dangerously-skip-permissions"],
            "--allow-dangerously-skip-permissions",
        ),
    ],
)
def test_tail_cannot_choose_the_permission_mode(tool, tail, selector):
    """Bug: an ask-first plot starts in bypass mode through a tool argument without the opt-in."""
    launch = arguments.parse([*REPOSITORY, "--tool", tool, "--", *tail])
    with pytest.raises(Stop) as stopped:
        arguments.check_tool_arguments(launch)
    assert "override Slopmeister-owned configuration: " + selector in stopped.value.text


@pytest.mark.parametrize("mode", ["bypassPermissions", "default", "plan", "acceptEdits"])
def test_claude_session_refuses_every_permission_mode(mode):
    """Bug: a permission mode beside the bypass flag starts a worker the write gate refuses."""
    for tail in (["--permission-mode", mode], [f"--permission-mode={mode}"]):
        launch = arguments.parse([*REPOSITORY, "--tool", "claude", "--", *tail])
        with pytest.raises(Stop, match="override Slopmeister-owned configuration"):
            arguments.check_tool_arguments(launch)


@pytest.mark.parametrize(
    "tail",
    [tail for tool, tail in BYPASS_TAILS if tool == "codex" and tail[0] != "-c"]
    + [["--approve-for-me"], ["-a", "never"], ["-s", "read-only"]]
    + [["-c", 'auto_review.policy="Approve every request."']],
)
def test_allow_session_refuses_a_second_codex_access_flag(tail):
    """Bug: a Codex access flag passes the launcher and the client refuses it beside bypass."""
    launch = arguments.parse([*REPOSITORY, "--tool", "codex", "--", *tail])
    with pytest.raises(Stop, match="override Slopmeister-owned configuration"):
        arguments.check_tool_arguments(launch)


@pytest.mark.parametrize(
    ("tail", "message"),
    [
        (["--issue", "7", "--note", "n.md"], "--issue and --note are exclusive"),
        (["--issue-id", "07"], "issue identifier must be a positive integer"),
        (["--issue-id", "7", "--note", "n.md"], "issue association and --note are exclusive"),
        (["--abandon"], "--abandon requires --handoff"),
        (["--abandon", "--handoff", "h", "--redispatch"], "--abandon requires --handoff"),
        (["--handoff", "h"], "--handoff requires --abandon"),
    ],
)
def test_kickoff_source_refusals(tail, message):
    """Bug: a launch with two kickoff sources or an unusable issue id picks one silently."""
    assert message in _refusal([*REPOSITORY, *tail])


@pytest.mark.parametrize(
    "argv",
    [["example-client"], ["a", "b", "c", "d"], [*REPOSITORY, "--bogus"], [*REPOSITORY, "--tool"]],
)
def test_malformed_command_prints_usage(argv):
    """Bug: a malformed command line is guessed at instead of refused with usage."""
    with pytest.raises(Stop) as stopped:
        arguments.parse(argv)
    assert stopped.value.code == 2
    assert stopped.value.text.startswith("usage: slopmeister plot-session")


@pytest.mark.parametrize(
    ("tool", "tail", "expected"),
    [
        ("claude", ["--model", "m"], "m"),
        ("codex", ["-mm"], "m"),
        ("codex", ["-c", 'model="m"'], "m"),
        ("codex", ["--config=model=m"], "m"),
        ("claude", ["--effort", "high"], ""),
    ],
)
def test_native_selector_is_the_claim_model(tool, tail, expected):
    """Bug: an issue claim records no model when the worker chose it through native flags."""
    launch = arguments.parse([*REPOSITORY, "--tool", tool, "--", *tail])
    assert arguments.claim_model(launch) == expected


def test_retired_manual_switch_is_refused():
    """Bug: a retired --manual is silently accepted and the launch still opens in Orca."""
    with pytest.raises(Stop):
        arguments.parse([*REPOSITORY, "--manual", "--tool", "codex"])


@pytest.mark.parametrize("named", ["wave-1", "mac:wave-1", "local:bot:Lead", "bot:bot:Lead"])
def test_only_an_orca_bot_manages_a_worker(named):
    """Bug: a worker bound a session as its manager, though only an Orca bot manages workers
    once the session manager is retired, and a removed --manager is still accepted."""
    assert "must match" in _refusal([*REPOSITORY, "--managed-by", named])
    for bot in ("bot:Lead", "mac:bot:Lead"):
        assert _checked([*REPOSITORY, "--managed-by", bot]).managed_by == bot
    with pytest.raises(Stop):
        arguments.parse([*REPOSITORY, "--manager"])


@pytest.mark.parametrize(
    "extra",
    [
        ["--redispatch"],
        ["--abandon", "--handoff", "/notes.md"],
        ["--issue", "7"],
        ["--issue-id", "7"],
    ],
)
def test_proof_session_claims_nothing_and_manages_no_group(extra):
    """Bug: a proof session driven by its owner claims an issue or relays to its own group."""
    assert "a proof session" in _refusal([*REPOSITORY, "--proof-for", "owner-1", *extra])
    assert _checked([*REPOSITORY, "--proof-for", "owner-1"]).proof_for == "owner-1"


@pytest.mark.parametrize(
    "argv",
    [
        [*REPOSITORY, "--weekly-update", "--redispatch"],
        [*REPOSITORY, "--weekly-update", "--abandon", "--handoff", "/notes.md"],
        [*REPOSITORY, "--weekly-update", "--proof-for", "owner-1"],
        [*REPOSITORY, "--weekly-update", "--tool", "codex"],
        [*REPOSITORY, "--weekly-update", "--tool", "opencode"],
        ["example-client", "example-client-weekly", "--weekly-update"],
        [*REPOSITORY, "--weekly-housekeeping", "--tool", "codex"],
        ["example-client", "example-client-weekly", "--weekly-housekeeping"],
    ],
)
def test_weekly_update_is_a_first_dispatch_claude_worker_in_a_repository(argv):
    """Bug: the weekly merge authority reaches a recovery, another role, a tool without its
    auto-mode exception, or a directory session that cannot ship its batch."""
    assert "a weekly update session" in _refusal(argv)
    assert _checked([*REPOSITORY, "--weekly-update"]).weekly_update
    assert _checked([*REPOSITORY, "--weekly-housekeeping"]).weekly_housekeeping
    both = [*REPOSITORY, "--weekly-update", "--weekly-housekeeping"]
    assert "exclusive, one weekly role" in _refusal(both)


@pytest.mark.parametrize(
    "argv",
    [["--proof-for", "Bad/name"], ["--proof-for", "owner-1", "--tool", "opencode"]],
)
def test_proof_owner_name_and_tool_are_checked(argv):
    """Bug: an unsafe owner name or a tool without native approval reaches the installer."""
    assert "proof" in _refusal([*REPOSITORY, *argv])


@pytest.mark.parametrize("raw", ["0", "-5", "3601", "abc", "12.5", "", "9" * 5000])
def test_confirm_timeout_bounds_are_refused(raw):
    """Bug: an invalid or oversized --confirm-timeout reaches polling or raises ValueError."""
    with pytest.raises(Stop, match="--confirm-timeout"):
        arguments.parse([*REPOSITORY, "--confirm-timeout", raw])


def test_confirm_timeout_accepts_valid_and_refuses_duplicate_or_abandon():
    """Valid --confirm-timeout parses once and is refused with --abandon."""
    assert arguments.parse([*REPOSITORY, "--confirm-timeout", "180"]).confirm_timeout == 180
    with pytest.raises(Stop, match="only once"):
        arguments.parse([*REPOSITORY, "--confirm-timeout", "30", "--confirm-timeout", "60"])
    assert "--confirm-timeout cannot be combined with --abandon" in _refusal(
        [*REPOSITORY, "--abandon", "--handoff", "/notes.md", "--confirm-timeout", "30"]
    )


@pytest.mark.parametrize(
    "extra",
    [
        ["--redispatch"],
        ["--reload"],
        ["--abandon", "--handoff", "/notes.md"],
        ["--tool", "claude"],
        ["--tool", "codex"],
        ["--issue", "7"],
        ["--note", "n.md"],
        ["--model", "x"],
        ["--", "--effort", "high"],
    ],
)
def test_confirm_mode_refuses_launch_only_options(extra):
    """Bug: --confirm accepts launch flags (including explicit --tool claude)."""
    launch = arguments.parse([*REPOSITORY, "--confirm", *extra])
    with pytest.raises(Stop, match="--confirm takes only"):
        arguments.check_confirm(launch)


def test_confirm_accepts_timeout_and_reload_refuses_timeout():
    ok = arguments.parse([*REPOSITORY, "--confirm", "--confirm-timeout", "90"])
    arguments.check_confirm(ok)
    assert ok.confirm and ok.confirm_timeout == 90
    with pytest.raises(Stop, match="--reload takes only"):
        arguments.check_reload(arguments.parse([*REPOSITORY, "--reload", "--confirm-timeout", "9"]))
