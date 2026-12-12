"""HTTP API, Ikarus pointer and local answer page of the decision board backend."""

from http.server import BaseHTTPRequestHandler
from ipaddress import ip_address
import json
from pathlib import Path
import re
import subprocess
from urllib.parse import parse_qs

from . import local_page, store

MAX_BODY = 16 * 1024
API = re.compile(r"/api/(answer|remove)/([1-9][0-9]{0,8})")
IMAGE = re.compile(r"/api/image/([1-9][0-9]{0,8})/([1-9])")
LOGIN_HEADER = "Tailscale-User-Login"
TEXT_HEADERS = {
    "Content-Type": "text/plain; charset=utf-8",
    "Content-Security-Policy": "default-src 'none'; frame-ancestors 'none'",
    "Cache-Control": "no-store",
    "X-Content-Type-Options": "nosniff",
}
JSON_HEADERS = {
    "Content-Type": "application/json",
    "Cache-Control": "no-store",
    "X-Content-Type-Options": "nosniff",
    "Vary": "Origin",
}


def ikarus_pointer(settings: dict) -> str:
    """One plain-text line naming Ikarus for GET / after retiring the old HTML page."""
    origins = settings.get("ikarus_origins", "").split()
    preferred = next((url for url in origins if "://ikarus." in url), origins[0] if origins else "")
    return (
        f"Answer questions in Ikarus: {preferred}/\n"
        if preferred
        else "Answer questions in Ikarus.\n"
    )


def _whois_device_id(peer: str) -> str | None:
    try:
        address = ip_address(peer)
        result = subprocess.run(
            ["/usr/bin/tailscale", "whois", "--json", str(address)],
            capture_output=True,
            check=True,
            timeout=2,
        )
        node = json.loads(result.stdout)["Node"]
        addresses = node["Addresses"]
        if isinstance(addresses, list) and f"{address}/{address.max_prefixlen}" in addresses:
            stable_id = node["StableID"]
            return stable_id if isinstance(stable_id, str) else None
    except ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError:
        pass
    return None


class Page(BaseHTTPRequestHandler):
    """Serve the private board API and Ikarus pointer through its peer-checked Unix socket."""

    server_version = "decision-board"
    sys_version = ""

    @property
    def settings(self) -> dict:
        """The service settings on this handler's server, which socketserver types without them."""
        return vars(self.server)["settings"]

    def log_message(self, format: str, *args: object) -> None:
        """Keep the request log empty. A Unix socket peer has no address to record."""

    def _write(self, response: tuple[int, str, dict]) -> None:
        status, text, headers = response
        body = text.encode("utf-8")
        self.send_response(status)
        for name, value in headers.items():
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _json(self, payload: tuple[int, dict], origin: str = "") -> None:
        status, value = payload
        allow = {"Access-Control-Allow-Origin": origin} if origin else {}
        self._write((status, json.dumps(value, ensure_ascii=False), JSON_HEADERS | allow))

    def _device_id(self) -> str | None:
        """Resolve Serve's peer at this request, even after IP reassignment."""
        peers = self.headers.get_all("X-Forwarded-For") or []
        return _whois_device_id(peers[0]) if len(peers) == 1 else None

    @property
    def _local(self) -> bool:
        return self.settings.get("mode") == "local"

    def _local_caller(self, need_origin: bool) -> str | None:
        """A local request's allowed Origin, empty without one, or None for any other caller.

        The exact Host refuses DNS rebinding, and the Origin list refuses other browser pages.
        """
        settings = self.settings
        own = settings["origin"]
        if (self.headers.get_all("Host") or []) != [own.removeprefix("http://")]:
            return None
        origins = self.headers.get_all("Origin") or []
        if not origins:
            return None if need_origin else ""
        allowed = {own, *settings.get("ikarus_origins", "").split()}
        single = len(origins) == 1 and origins[0] != "null"
        return origins[0] if single and origins[0] in allowed else None

    def _identified(self) -> bool:
        """The operator's login, or no login from the pinned Mac, and never through Funnel."""
        if self._local:
            return self._local_caller(need_origin=False) is not None
        logins = self.headers.get_all(LOGIN_HEADER) or []
        settings = self.settings
        if "Tailscale-Funnel-Request" in self.headers:
            return False
        if len(logins) == 1 and logins[0].strip().lower() == settings["operator"].lower():
            return True
        mac = settings.get("operator_device_id")
        return bool(not logins and mac and self._device_id() == mac)

    def _source(self) -> str | None:
        """The operator's device at this request, mac or phone, when the two pins differ."""
        if self._local:
            return "local"
        settings = self.settings
        mac = settings.get("operator_device_id")
        phone = settings.get("operator_phone_device_id")
        if mac == phone:
            return None
        # Without a login, _identified has already matched the Mac on this request.
        device = self._device_id() if self.headers.get(LOGIN_HEADER) else mac
        return {mac: "mac", phone: "phone"}.get(device) if device else None

    def _api_caller(self, need_origin: bool = True) -> str | None:
        """The origin of the operator's data request, or None after refusing the request."""
        if self._local:
            origin = self._local_caller(need_origin)
            if origin is None:
                self._json((403, {"error": "this board answers this machine's operator only"}))
            return origin
        settings = self.settings
        origins = self.headers.get_all("Origin") or []
        origin = origins[0] if len(origins) == 1 else None
        allowed = set(settings.get("ikarus_origins", "").split())
        # Every opaque origin sends `null`, so a listed `null` stays refused.
        if origin == "null" or origin not in allowed:
            self._json((403, {"error": "this page may not use the board"}))
        elif not self._identified():
            self._json((403, {"error": "this board answers its operator only"}))
        else:
            return origin
        return None

    def _fields(self) -> dict[str, list[str]]:
        length = self.headers.get("Content-Length", "")
        kind = self.headers.get("Content-Type", "").partition(";")[0].strip().lower()
        if not length.isdigit() or int(length) > MAX_BODY:
            raise store.Refused("The answer is too large.")
        if kind != "application/x-www-form-urlencoded":
            raise store.Refused("The board accepts its own form only.")
        expected = int(length)
        body = self.rfile.read(expected)
        if len(body) != expected:
            raise store.Refused("The answer was incomplete. Please send it again.")
        return parse_qs(
            body.decode("utf-8"),
            keep_blank_values=True,
            max_num_fields=store.MAX_OPTIONS + 2,
            errors="strict",
            strict_parsing=True,
        )

    def _store_action(self, target: tuple[int, bool], fields: dict[str, list[str]]) -> str:
        number, remove = target
        tokens = fields.pop("token", [])
        if len(tokens) != 1:
            raise store.Refused("the form needs its question token")
        if self.settings.get("actions") is False and "action" in fields:
            raise store.Refused("action buttons are off on the local board")
        phone = self.settings.get("operator_phone_device_id")
        # A login removes from the pinned phone, or anywhere without a pin. The Mac removes too.
        if remove and self.headers.get(LOGIN_HEADER) and phone and self._device_id() != phone:
            raise store.Refused("remove questions on your phone or your Mac")
        path = Path(self.settings["store"])
        if remove:
            return store.dismiss(path, number, tokens[0])
        submission = store.Submission(number, tokens[0], fields, source=self._source())
        return store.answer(path, submission)

    def _api_read(self) -> bool:
        """Answer the operator's data read, or return False for any other path."""
        image = IMAGE.fullmatch(self.path)
        if self.path != "/api/questions" and not image:
            return False
        origin = self._api_caller(need_origin=False)
        if origin is None:
            return True
        path = Path(self.settings["store"])
        if not image:
            questions = store.opened(path)
            device = self._source() or "none"
            self._json((200, {"device": device, "questions": questions}), origin)
            return True
        try:
            self._json((200, store.image(path, int(image[1]), int(image[2]))), origin)
        except store.Refused as error:
            self._json((404, {"error": str(error)}), origin)
        return True

    def do_GET(self) -> None:
        if self._api_read():
            return
        if not self._identified():
            self._write((403, "This board answers its operator only.\n", TEXT_HEADERS))
            return
        if self.path == "/" and self._local:
            self._write((200, local_page.BODY, local_page.HEADERS))
            return
        if self.path == "/":
            self._write((200, ikarus_pointer(self.settings), TEXT_HEADERS))
            return
        self._write((404, "Not found.\n", TEXT_HEADERS))

    def _handle_api_post(self, match: re.Match, origin: str) -> None:
        number = int(match[2])
        try:
            outcome = self._store_action((number, match[1] == "remove"), self._fields())
            reply = (200, {"number": number, "outcome": outcome})
        except store.Refused as error:
            reply = (400, {"number": number, "error": str(error)})
        except ValueError:
            reply = (400, {"number": number, "error": "the board could not read this form"})
        self._json(reply, origin)

    def do_POST(self) -> None:
        api = API.fullmatch(self.path)
        if api:
            origin = self._api_caller()
            if origin is not None:
                self._handle_api_post(api, origin)
            return
        if not self._identified():
            self._write((403, "This board answers its operator only.\n", TEXT_HEADERS))
            return
        self._write((404, "Not found.\n", TEXT_HEADERS))
