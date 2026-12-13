"""A managed worker gets its manager bot from its host's Orca bot list, never from text."""

import json
import shlex
import sys

import pytest

from tests.integration.launch.helpers import declare, executable, launch, machine, reported, target

ROUTE = "SLOPMEISTER_PROMPT_ROUTE=bot:Scout"
# An Orca for this host and its paired hosts, answering each read from the test's own listing.
# Like the real one, a read without --environment goes to this host, which an inherited paired
# selector would move.
FAKE_ORCA = f"""#!{sys.executable}
import json, os, sys
args = sys.argv[1:]
host = args[args.index("--environment") + 1] if "--environment" in args else "local"
hosts = json.loads(os.environ.get("FAKE_HOSTS", "{{}}"))
def done(result):
    print(json.dumps({{"ok": True, "result": result}}))
def refuse(code):
    print(json.dumps({{"ok": False, "error": {{"code": code}}}}))
if host == "local" and "ORCA_ENVIRONMENT" in os.environ:
    refuse("invalid_argument")
elif host not in hosts:
    refuse("environment_not_found")
elif args[:2] == ["bot", "list"]:
    # This host's list also carries its paired hosts' bots, marked with their server.
    paired = [
        {{"name": name, "server": {{"name": on, "on": on}}}}
        for on, names in hosts[host].get("paired", {{}}).items() for name in names
    ]
    rows = [{{"name": name}} for name in hosts[host].get("bots", [])] + hosts[host].get("rows", [])
    done({{"bots": rows + paired}})
else:
    refuse("unexpected")
"""


def orca(tmp_path, plots, **hosts: dict) -> dict:
    """Launcher environment with the fake Orca serving these hosts."""
    fake = executable(tmp_path / "fake-orca", FAKE_ORCA)
    return {
        "PLOT_DECLARATIONS": str(plots),
        "PLOT_SESSION_ORCA": str(fake),
        "FAKE_HOSTS": json.dumps(hosts),
    }


def routed(output: str, route: str = ROUTE) -> bool:
    """Whether the saved launch line gives the client the manager route."""
    with open(reported(output, "command file")) as saved:
        return route in shlex.split(saved.read().splitlines()[-1])


def replaced_by_lead(tmp_path):
    """A worker first managed by bot:Scout, then redispatched with --managed-by bot:Lead."""
    world = machine(tmp_path)
    plots = declare(tmp_path / "plots-declared", "example-app", "committed", commit="allow")
    repo = target(tmp_path / "repo")
    env = orca(tmp_path, plots, local=BOTH)
    launch(
        world, str(repo), "example-app", "example-app-worker", "--managed-by", "bot:Scout", **env
    )
    # A live saved route is still replaced.
    replaced = launch(
        world,
        str(repo),
        "example-app",
        "example-app-worker",
        "--redispatch",
        "--managed-by",
        "bot:Lead",
        **env,
    )
    assert routed(replaced.stdout, SECOND)
    state = repo / ".git/worktrees/example-app-worker/slopmeister-config/state.json"
    assert json.loads(state.read_text())["manager_run"] == "bot:Lead"
    return world, repo, plots, state


BOTH = {"bots": ["Scout", "Lead"]}
SECOND = "SLOPMEISTER_PROMPT_ROUTE=bot:Lead"


def test_redispatch_replaces_a_live_route_and_keeps_the_new_one(tmp_path):
    """Bug: a new --managed-by on redispatch was refused or overwritten by the saved route."""
    world, repo, plots, _ = replaced_by_lead(tmp_path)
    kept = launch(
        world,
        str(repo),
        "example-app",
        "example-app-worker",
        "--redispatch",
        **orca(tmp_path, plots, local=BOTH),
    )
    assert routed(kept.stdout, SECOND) and "not live" not in kept.stderr


def test_redispatch_skips_a_removed_bot_and_stops_when_orca_is_silent(tmp_path):
    """Bug: a redispatched worker kept mailing its prompts to a bot that no longer exists, and a
    bot row without its name dropped a live manager's route."""
    world, repo, plots, state = replaced_by_lead(tmp_path)
    # The bot is gone: the prompt waits in the worker's terminal, and the route stays saved.
    gone = orca(tmp_path, plots, local={"bots": ["Scout"]})
    skipped = launch(world, str(repo), "example-app", "example-app-worker", "--redispatch", **gone)
    assert "saved manager route bot:Lead is not live" in skipped.stderr
    assert not routed(skipped.stdout, SECOND)
    assert json.loads(state.read_text())["manager_run"] == "bot:Lead"
    # Orca not answering, or a row without its name or no object, proves nothing, so the
    # redispatch stops and keeps the route.
    worker = (str(repo), "example-app", "example-app-worker", "--redispatch")
    for rows in (None, {"bots": ["Scout", None]}, {"bots": ["Scout"], "rows": [None]}):
        unknown = {"local": rows} if rows else {}
        refused = launch(world, *worker, ok=None, **orca(tmp_path, plots, **unknown))
        assert refused.returncode != 0
        assert "Orca did not show saved manager route bot:Lead" in refused.stderr
        assert json.loads(state.read_text())["manager_run"] == "bot:Lead"
    taken = launch(
        world,
        str(repo),
        "example-app",
        "example-app-worker",
        "--redispatch",
        "--managed-by",
        "bot:Scout",
        **gone,
    )
    assert routed(taken.stdout)


def test_redispatch_binds_an_unmanaged_worker_to_a_bot(tmp_path):
    """Bug: a bot redispatched its worker, but the launcher refused --managed-by, so the
    new session's prompts went to the operator."""
    world = machine(tmp_path)
    plots = declare(tmp_path / "plots-declared", "example-app", "committed", commit="allow")
    repo = target(tmp_path / "repo")
    env = orca(tmp_path, plots, local={"bots": ["Scout"]})
    launch(world, str(repo), "example-app", "example-app-worker", **env)
    bound = launch(
        world,
        str(repo),
        "example-app",
        "example-app-worker",
        "--redispatch",
        "--managed-by",
        "bot:Scout",
        **env,
    )
    route = "SLOPMEISTER_PROMPT_ROUTE=bot:Scout"
    assert routed(bound.stdout, route)
    state = repo / ".git/worktrees/example-app-worker/slopmeister-config/state.json"
    assert json.loads(state.read_text())["manager_run"] == "bot:Scout"
    again = launch(world, str(repo), "example-app", "example-app-worker", "--redispatch", **env)
    assert routed(again.stdout, route)


@pytest.mark.parametrize(
    ("reviewer", "waits"),
    [
        ((), False),
        (("-c", 'approvals_reviewer="user"'), True),
        (("-c", 'approvals_reviewer="user"', "-c", "approvals_reviewer=auto_review"), False),
    ],
)
def test_codex_hook_waits_for_the_manager_only_where_a_person_answers(tmp_path, reviewer, waits):
    """Bug: the hook runs before Codex's automatic reviewer, so a route held every action."""
    world = machine(tmp_path)
    plots = declare(tmp_path / "plots-declared", "example-app", "committed", commit="allow")
    repo = target(tmp_path / "repo")
    result = launch(
        world,
        str(repo),
        "example-app",
        "example-app-worker",
        "--tool",
        "codex",
        "--managed-by",
        "bot:Scout",
        "--",
        *reviewer,
        **orca(tmp_path, plots, local={"bots": ["Scout"]}),
    )
    assert routed(result.stdout) is waits


@pytest.mark.parametrize(
    ("named", "saved", "refusal"),
    [
        ("bot:Scout", "bot:Scout", None),
        ("laptop:bot:Dispatcher", "laptop:bot:Dispatcher", None),
        # Bug: a bot on a paired host could not take its worker by its bare name.
        ("bot:Dispatcher", "laptop:bot:Dispatcher", None),
        (
            "bot:Nobody",
            None,
            "--managed-by bot:Nobody: no Orca bot named Nobody on this host or a paired one",
        ),
        ("bot:Twin", None, "paired Orcas desktop, laptop each list a bot named Twin"),
        # The combined list still shows a bot its own host no longer lists.
        ("bot:Ghost", None, "no Orca bot named Ghost on paired Orca 'laptop'"),
        (
            "laptop:bot:Scout",
            None,
            "--managed-by laptop:bot:Scout: no Orca bot named Scout on paired Orca 'laptop'",
        ),
        ("lab:bot:Dispatcher", None, "environment_not_found"),
        ("bot:Sel fie", None, "no Orca bot named Sel fie on this host or a paired one"),
        ("bot:Sel:fie", None, "--managed-by 'bot:Sel:fie' must match"),
        ("bot:-flag", None, "--managed-by 'bot:-flag' must match"),
        ("local:bot:Scout", None, "--managed-by 'local:bot:Scout' must match"),
        ("bot:bot:Scout", None, "--managed-by 'bot:bot:Scout' must match"),
        # A session no longer manages a worker, on this host or a paired one.
        ("mgr-1", None, "--managed-by 'mgr-1' must match"),
        ("laptop:mgr-1", None, "--managed-by 'laptop:mgr-1' must match"),
    ],
)
def test_worker_takes_a_bot_manager_only_from_its_hosts_bot_list(tmp_path, named, saved, refusal):
    """A bot runs a wave, so its workers' prompts must reach that bot and no other,
    from this host or a paired one."""
    world = machine(tmp_path)
    plots = declare(tmp_path / "plots-declared", "example-app", "committed", commit="allow")
    repo = target(tmp_path / "repo")
    local = {
        "bots": ["Scout"],
        "paired": {"laptop": ["Dispatcher", "Twin", "Ghost"], "desktop": ["Twin"]},
    }
    laptop = {"bots": ["Dispatcher", "Twin"], "paired": {"agent-host": ["Scout"]}}
    bots = orca(tmp_path, plots, local=local, laptop=laptop, **{"desktop": {"bots": ["Twin"]}})
    # An inherited paired-host selector must not move this host's lookup to another host.
    bots["ORCA_ENVIRONMENT"] = "elsewhere"
    result = launch(
        world,
        str(repo),
        "example-app",
        "example-app-worker",
        "--managed-by",
        named,
        ok=None,
        **bots,
    )
    if refusal:
        assert result.returncode != 0 and refusal in result.stderr
        assert not (repo / ".worktrees/example-app-worker").exists()
        return
    assert result.returncode == 0, result.stderr
    state = repo / ".git/worktrees/example-app-worker/slopmeister-config/state.json"
    assert json.loads(state.read_text())["manager_run"] == saved
    route = f"SLOPMEISTER_PROMPT_ROUTE={saved}"
    assert routed(result.stdout, route)
    again = launch(world, str(repo), "example-app", "example-app-worker", "--redispatch", **bots)
    assert routed(again.stdout, route) and "not live" not in again.stderr


def test_a_nameless_local_row_never_hands_the_route_to_a_paired_bot(tmp_path):
    """A row without its name may be the named manager on this host, so a paired bot of that name
    must not take the route."""
    world = machine(tmp_path)
    plots = declare(tmp_path / "plots-declared", "example-app", "committed", commit="allow")
    repo = target(tmp_path / "repo")
    local = {"bots": ["Scout"], "rows": [{}], "paired": {"laptop": ["Reviewer"]}}
    bots = orca(tmp_path, plots, local=local, laptop={"bots": ["Reviewer"]})
    result = launch(
        world,
        str(repo),
        "example-app",
        "example-app-worker",
        "--managed-by",
        "bot:Reviewer",
        ok=None,
        **bots,
    )
    assert result.returncode != 0
    refusal = "--managed-by bot:Reviewer: Orca did not list its bots: unreadable_reply"
    assert refusal in result.stderr
    assert not (repo / ".worktrees/example-app-worker").exists()


@pytest.mark.parametrize(
    ("named", "saved", "refusal"),
    [
        (
            "bot:Build | Manager",
            "bot:8a94d1db-2183-4bd3-abdf-4ff3af615b50",
            None,
        ),
        (
            "bot:8a94d1db-2183-4bd3-abdf-4ff3af615b50",
            "bot:8a94d1db-2183-4bd3-abdf-4ff3af615b50",
            None,
        ),
        (
            "bot:ba1d1540-5ad4-4aa4-8c44-f7578e3bb698",
            "bot:ba1d1540-5ad4-4aa4-8c44-f7578e3bb698",
            None,
        ),
        ("bot:Remote | Bot", "laptop:bot:1111aaaa-2222-4333-8444-555566667777", None),
        (
            "bot:Dup | Bot",
            None,
            "multiple Orca bots match 'Dup | Bot', pass bot:<id> instead "
            "(bot:9a111111-1111-4111-8111-111111111111, bot:a2222222-2222-4222-8222-222222222222)",
        ),
        ("bot:alpha", None, "multiple Orca bots match 'alpha'"),
        (
            "bot:Shared | Bot",
            None,
            "paired Orcas lab, laptop each list a bot named Shared | Bot, name one as "
            "<environment>:bot:Shared | Bot "
            "(lab:bot:22222222-aaaa-bbbb-cccc-dddddddddddd, "
            "laptop:bot:11111111-aaaa-bbbb-cccc-dddddddddddd)",
        ),
    ],
)
def test_display_names_with_spaces_bot_ids_and_ambiguous_matches(tmp_path, named, saved, refusal):
    """Spaces/signs in display names, digit/letter bot IDs and ambiguity refusals."""
    world = machine(tmp_path)
    plots = declare(tmp_path / "plots-declared", "example-app", "committed", commit="allow")
    repo = target(tmp_path / "repo")
    local_rows = [
        {"id": "8a94d1db-2183-4bd3-abdf-4ff3af615b50", "name": "Build | Manager"},
        {"id": "ba1d1540-5ad4-4aa4-8c44-f7578e3bb698", "name": "Dispatcher"},
        {"id": "9a111111-1111-4111-8111-111111111111", "name": "Dup | Bot"},
        {"id": "a2222222-2222-4222-8222-222222222222", "name": "Dup | Bot"},
        {"id": "alpha", "name": "First"},
        {"id": "beta", "name": "alpha"},
        {
            "id": "1111aaaa-2222-4333-8444-555566667777",
            "name": "Remote | Bot",
            "server": {"name": "laptop", "on": "laptop"},
        },
        {
            "id": "11111111-aaaa-bbbb-cccc-dddddddddddd",
            "name": "Shared | Bot",
            "server": {"name": "laptop", "on": "laptop"},
        },
        {
            "id": "22222222-aaaa-bbbb-cccc-dddddddddddd",
            "name": "Shared | Bot",
            "server": {"name": "lab", "on": "lab"},
        },
    ]
    laptop_rows = [
        {"id": "1111aaaa-2222-4333-8444-555566667777", "name": "Remote | Bot"},
        {"id": "11111111-aaaa-bbbb-cccc-dddddddddddd", "name": "Shared | Bot"},
    ]
    lab_rows = [{"id": "22222222-aaaa-bbbb-cccc-dddddddddddd", "name": "Shared | Bot"}]
    bots = orca(
        tmp_path,
        plots,
        local={"rows": local_rows},
        laptop={"rows": laptop_rows},
        lab={"rows": lab_rows},
    )
    result = launch(
        world,
        str(repo),
        "example-app",
        "example-app-worker",
        "--managed-by",
        named,
        ok=None,
        **bots,
    )
    if refusal:
        assert result.returncode != 0 and refusal in result.stderr
        assert not (repo / ".worktrees/example-app-worker").exists()
        return
    assert result.returncode == 0, result.stderr
    state = repo / ".git/worktrees/example-app-worker/slopmeister-config/state.json"
    assert json.loads(state.read_text())["manager_run"] == saved
    route = f"SLOPMEISTER_PROMPT_ROUTE={saved}"
    assert routed(result.stdout, route)
    again = launch(world, str(repo), "example-app", "example-app-worker", "--redispatch", **bots)
    assert routed(again.stdout, route) and "not live" not in again.stderr
