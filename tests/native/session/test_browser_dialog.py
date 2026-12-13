"""Real Chrome: a session answers an alert on its own tab, and no other session can."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import shutil
import tempfile
import threading
import time

import pytest

from slopmeister.session import browser_display
from slopmeister.session import browser_runtime as runtime
from slopmeister.session import browser_state as state

pytestmark = [
    pytest.mark.skipif(not runtime.PAGE_ENTRY.is_file(), reason="run task browser:install"),
    # A failed step takes a minute, and a killed test would leave its Chrome open.
    pytest.mark.timeout(600),
]

# Without the fix every step waits for the page helper's 55 second deadline.
QUICK = 15
OPEN = "BROWSER_PAGE_REFUSED: an alert is open"
PAGE = b"""<!doctype html><title>Fixture</title>
<button id=confirm onclick="say('confirm '+confirm('private question'))">1</button>
<button id=chain onclick="if(confirm('private question'))alert('private notice');say('end')">2
</button>
<button id=reveal onclick="alert('private notice');
 document.body.insertAdjacentHTML('beforeend','<input type=password value=dummy-secret>')">3
</button>
<script>const say=text=>fetch('/saw/'+text.replace(' ','-'))</script>"""


@pytest.fixture
def site():
    """A local page and the list of what its script saw."""
    saw = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path.startswith("/saw/"):
                saw.append(self.path.removeprefix("/saw/"))
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(PAGE)

        def log_message(self, format, *args):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    yield f"http://127.0.0.1:{server.server_port}", saw
    server.shutdown()
    server.server_close()


@pytest.fixture
def sessions(site, monkeypatch):
    """Two sessions on one scratch profile, in a Chrome without a window."""
    # A socket path has a short limit, so the pytest folder is too deep for the profile.
    base = Path(tempfile.mkdtemp(prefix="sm-dialog-", dir=state.TEMP_ROOT)).resolve()
    monkeypatch.setattr(state, "PROFILES", base / "profiles")
    monkeypatch.setattr(state, "RUNTIME", base / "r")
    monkeypatch.setattr(state, "OPERATOR_PROFILE", {})
    monkeypatch.setenv(state.WORKSPACE, str(base))
    monkeypatch.setattr(browser_display, "monitorless", lambda: False)
    monkeypatch.setattr(runtime, "https_url", lambda _: (site[0], "/"))
    keeper = runtime.keeper
    monkeypatch.setattr(
        runtime, "keeper", lambda r, a, e=None: keeper(r, [x for x in a if x != "--headed"], e)
    )
    roots = []
    try:
        for _ in range(2):
            roots.append(Path(runtime.start(site[0] + "/", "dialog")["state"]))
        yield roots
    finally:
        closed = [runtime.close(root) for root in roots]
        shutil.rmtree(base, ignore_errors=True)
    assert closed == [{"result": "BROWSER_CLOSED"}] * 2


def refused(root, *command):
    """The refusal of a command, which comes quickly and leaves no output behind."""
    start = time.monotonic()
    with pytest.raises(ValueError) as error:
        runtime.page(root, list(command))
    assert time.monotonic() - start < QUICK
    assert "private" not in str(error.value) and "dummy-secret" not in str(error.value)
    assert not (root / runtime.SNAPSHOTS).exists()
    return str(error.value)


def seen(saw, count=1):
    limit = time.monotonic() + QUICK
    while len(saw) < count and time.monotonic() < limit:
        time.sleep(0.05)
    return saw


@pytest.mark.parametrize(
    ("answer", "result"), [("dialog-accept", "confirm-true"), ("dialog-dismiss", "confirm-false")]
)
def test_only_the_own_session_answers_and_the_page_sees_the_answer(sessions, site, answer, result):
    own, peer = sessions
    assert refused(own, "click", "#confirm").startswith(OPEN)
    other = runtime.page(peer, [answer])
    assert other.returncode and "requires an open dialog" in other.stdout
    assert site[1] == [], "the alert of another session stays open"
    start = time.monotonic()
    done = runtime.page(own, [answer])
    assert time.monotonic() - start < QUICK
    assert done.returncode == 0 and "private" not in done.stdout
    assert seen(site[1]) == [result]


def test_a_second_alert_says_that_the_first_one_has_its_answer(sessions, site):
    own = sessions[0]
    assert runtime.ANSWERED not in refused(own, "click", "#chain")
    again = refused(own, "dialog-accept")
    assert again.startswith(OPEN) and again.endswith(runtime.ANSWERED)
    assert runtime.page(own, ["dialog-accept"]).returncode == 0
    assert seen(site[1]) == ["end"]


def test_a_password_shown_after_the_answer_withholds_the_output(sessions):
    own = sessions[0]
    refused(own, "click", "#reveal")
    assert refused(own, "dialog-accept") == runtime.FILLED + runtime.ANSWERED
