"""A small Chrome DevTools driver over a pipe, so the board tests need no new dependency."""

from __future__ import annotations

import base64
import fcntl
import json
import os
from pathlib import Path
import select
import shutil
import subprocess
import tempfile
import time

CANDIDATES = ("google-chrome", "chromium", "chromium-browser", "chrome")
TIMEOUT = 20
POLL = 0.05


def binary() -> str | None:
    for name in CANDIDATES:
        found = shutil.which(name)
        if found:
            return found
    return None


# A headless desktop browser has no pointer. This gives it a mouse, so hover rules can apply.
POINTER = "primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4"


class Chrome:
    """One headless browser. Messages are JSON objects ended by a NUL byte, read and written on
    file descriptors 3 and 4 of the browser process."""

    def __init__(self) -> None:
        # A short path, because Chrome binds a Unix socket under its profile and TMPDIR.
        self.profile = tempfile.mkdtemp(prefix="chrome-", dir=Path("/tmp").resolve())
        to_chrome, self.write_end = os.pipe()
        self.read_end, from_chrome = os.pipe()
        # Above 4, so the shell's own descriptors 3 and 4 never overwrite one of these.
        ends = [fcntl.fcntl(fd, fcntl.F_DUPFD, 10) for fd in (to_chrome, from_chrome)]
        os.close(to_chrome)
        os.close(from_chrome)
        to_chrome, from_chrome = ends
        line = (
            f'exec "$0" --headless=new --remote-debugging-pipe --no-first-run --disable-gpu '
            f"--blink-settings={POINTER} "
            f"--no-sandbox --disable-extensions --user-data-dir={self.profile} about:blank "
            f"3<&{to_chrome} 4>&{from_chrome}"
        )
        self.process = subprocess.Popen(
            ["/bin/bash", "-c", line, binary()],
            pass_fds=(to_chrome, from_chrome),
            env=os.environ | {"TMPDIR": self.profile},
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        os.close(to_chrome)
        os.close(from_chrome)
        self.buffer = b""
        self.counter = 0
        self.events: list[dict] = []

    def _read(self, deadline: float) -> dict:
        while b"\0" not in self.buffer:
            wait = deadline - time.monotonic()
            if wait <= 0 or not select.select([self.read_end], [], [], wait)[0]:
                raise TimeoutError("the browser sent nothing in time")
            chunk = os.read(self.read_end, 1 << 16)
            if not chunk:
                raise ConnectionError("the browser closed its pipe")
            self.buffer += chunk
        message, _, self.buffer = self.buffer.partition(b"\0")
        return json.loads(message)

    def call(self, method: str, params: dict | None = None, session: str | None = None) -> dict:
        self.counter += 1
        wanted = self.counter
        message = {"id": wanted, "method": method, "params": params or {}}
        if session:
            message["sessionId"] = session
        os.write(self.write_end, json.dumps(message).encode() + b"\0")
        deadline = time.monotonic() + TIMEOUT
        while True:
            reply = self._read(deadline)
            if reply.get("id") == wanted:
                if "error" in reply:
                    raise RuntimeError(f"{method}: {reply['error']}")
                return reply.get("result", {})
            self.events.append(reply)

    def close(self) -> None:
        self.process.terminate()
        try:
            self.process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.process.kill()
        for end in (self.write_end, self.read_end):
            os.close(end)
        shutil.rmtree(self.profile, ignore_errors=True)

    def tab(self, width: int, height: int, scheme: str = "light", mobile: bool = True) -> Tab:
        target = self.call("Target.createTarget", {"url": "about:blank"})["targetId"]
        session = self.call("Target.attachToTarget", {"targetId": target, "flatten": True})
        tab = Tab(self, session["sessionId"], target)
        tab.call("Page.enable")
        tab.call(
            "Emulation.setDeviceMetricsOverride",
            {"width": width, "height": height, "deviceScaleFactor": 2, "mobile": mobile},
        )
        tab.call("Emulation.setTouchEmulationEnabled", {"enabled": mobile})
        tab.call(
            "Emulation.setEmulatedMedia",
            {"features": [{"name": "prefers-color-scheme", "value": scheme}]},
        )
        return tab


class Tab:
    def __init__(self, chrome: Chrome, session: str, target: str) -> None:
        self.chrome, self.session, self.target = chrome, session, target

    def call(self, method: str, params: dict | None = None) -> dict:
        return self.chrome.call(method, params, self.session)

    def headers(self, pairs: dict) -> None:
        self.call("Network.enable")
        self.call("Network.setExtraHTTPHeaders", {"headers": pairs})

    def goto(self, url: str) -> None:
        self.chrome.events.clear()
        self.call("Page.navigate", {"url": url})
        self.wait("document.readyState === 'complete' && location.href !== 'about:blank'")

    def eval(self, expression: str):
        """The JSON value of one expression, a promise is awaited."""
        result = self.call(
            "Runtime.evaluate",
            {"expression": expression, "returnByValue": True, "awaitPromise": True},
        )
        if "exceptionDetails" in result:
            raise RuntimeError(f"{expression}: {result['exceptionDetails']}")
        return result["result"].get("value")

    def wait(self, condition: str, seconds: float = 10):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            try:
                value = self.eval(f"Boolean({condition})")
            except RuntimeError:
                value = None
            if value:
                return value
            time.sleep(POLL)
        raise TimeoutError(f"never true: {condition}")

    def center(self, selector: str) -> tuple[float, float]:
        box = self.eval(
            f"(() => {{ const e = document.querySelector({json.dumps(selector)});"
            "e.scrollIntoView({block: 'center'}); const r = e.getBoundingClientRect();"
            "return [r.left + r.width / 2, r.top + r.height / 2]; })()"
        )
        return box[0], box[1]

    def tap(self, selector: str) -> None:
        """A real press and release at the middle of the element, as a finger or a mouse does."""
        x, y = self.center(selector)
        for kind in ("mousePressed", "mouseReleased"):
            self.call(
                "Input.dispatchMouseEvent",
                {"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1},
            )

    def hover(self, selector: str) -> None:
        x, y = self.center(selector)
        self.call("Input.dispatchMouseEvent", {"type": "mouseMoved", "x": x, "y": y})

    def type(self, selector: str, text: str) -> None:
        self.eval(f"document.querySelector({json.dumps(selector)}).focus()")
        self.call("Input.insertText", {"text": text})

    def shot(self, path: Path) -> None:
        data = self.call("Page.captureScreenshot", {"format": "png"})["data"]
        path.write_bytes(base64.b64decode(data))

    def close(self) -> None:
        self.chrome.call("Target.closeTarget", {"targetId": self.target})
