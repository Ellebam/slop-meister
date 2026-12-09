"""Choose the one live Orca agent of a workspace for context recovery."""

from slopmeister.session.worker_status_activity import now_ms, timestamp

# Orca names agy by its product.
ORCA_TOOLS = {"antigravity": "agy"}


def agent_tool(agent: dict) -> object:
    name = agent.get("agentType")
    return ORCA_TOOLS.get(name, name) if isinstance(name, str) else name


def live_agent(
    status: dict, workspace: str, tool: str, orca_session: str | None, census: bool = False
) -> dict | str:
    """The one agent in a live terminal in the workspace, never a dead row Orca keeps beside it.
    Orca reports no terminal for agy, so `census` says its host's process table shows one."""
    result = status.get("result", {})
    if (
        status.get("ok") is not True
        or not isinstance(result, dict)
        or result.get("truncated") is not False
        or not isinstance(result.get("worktrees"), list)
    ):
        return "unavailable-host"
    rows = [w for w in result["worktrees"] if isinstance(w, dict) and w.get("path") == workspace]
    groups = [w.get("agents") for w in rows]
    typed = all(isinstance(g, list) and all(_agent(a) for a in g) for g in groups)
    agents = [agent for group in groups for agent in group] if typed else []
    live = [
        agent
        for agent in agents
        if agent.get("hasLivePty") is True
        or (census and agent.get("hasLivePty") is None and agent_tool(agent) == tool)
    ]
    if not typed or len(live) != 1:
        return "unknown-agent"
    # The meter gives the newest log of the tool to the live agent, so a dead agent of that tool
    # updated since then may be the sender whose session the meter reports. Only a dead agent of
    # another named tool cannot be the sender.
    dead = [
        a
        for a in agents
        if a is not live[0] and not (text(a.get("agentType")) and agent_tool(a) != tool)
    ]
    newer = not all(_earlier(a.get("updatedAt"), live[0].get("updatedAt")) for a in dead)
    if newer or (orca_session and live[0].get("orcaSessionId") != orca_session):
        return "unknown-agent"
    return live[0]


def _agent(row: object) -> bool:
    """A row whose terminal state Orca did not state as a boolean or omit might be live."""
    return isinstance(row, dict) and (
        row.get("hasLivePty") is None or type(row["hasLivePty"]) is bool
    )


def text(value: object) -> bool:
    return isinstance(value, str) and bool(value.strip())


def _earlier(time: object, than: object) -> bool:
    """Orca times are valid only as positive milliseconds that are not in the future."""
    now = now_ms()
    time, than = timestamp(time, now), timestamp(than, now)
    return time is not None and than is not None and time < than
