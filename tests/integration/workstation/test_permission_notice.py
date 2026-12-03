"""The installed permission hook mails its manager bot a notice without the request's content and
decides nothing, on this host and on a paired one."""

import time

import pytest

from tests.support.prompt_notice import COMMAND, SESSION, Worker, request

SEND = ["orchestration", "send"]
BODY = (
    "A native permission prompt waits in example-app-worker. "
    "Open that worker's native dialog to inspect the action."
)


@pytest.mark.parametrize("tool", ["claude", "codex"])
@pytest.mark.parametrize("route", ["bot:Lead", "mac:bot:Dispatcher"])
def test_the_hook_mails_its_manager_bot_and_returns_at_once(tmp_path, tool, route):
    """Bug: the installed hook saved the tool input and never mailed a manager bot on a paired
    host, and on this host it waited for an answer until the client's timeout. Inherited Orca
    selectors sent the notice to another runtime."""
    worker = Worker(tmp_path, route=route, tool=tool)
    started = time.monotonic()
    worker.notice(request())
    assert time.monotonic() - started < 5
    environment, _, bot = route.rpartition(":bot:")
    where = ["--on", environment] if environment else []
    *args, body = worker.sent.read_text().splitlines()
    assert args == [
        *SEND, *where, "--from", "term_worker", "--to", f"bot:{bot}" if environment else route,
        "--type", "status", "--subject", "Permission prompt waiting", "--body-file", "-", "--json",
    ]  # fmt: skip
    assert body == BODY and COMMAND["command"] not in worker.sent.read_text()
    assert (worker.orca.parent / "selectors").read_text() == "unset|unset"
    assert not (worker.home / ".local/state/slopmeister/prompts").exists()


@pytest.mark.parametrize(
    ("route", "session"), [("", SESSION), ("run_manager", SESSION), ("bot:Lead", "other")]
)
def test_no_manager_bot_or_another_session_mails_nothing(tmp_path, route, session):
    """Bug: a hook of another session, or a session with no manager bot, mails a pending request."""
    worker = Worker(tmp_path, route=route)
    worker.notice(request(session_id=session))
    assert not worker.sent.exists()
