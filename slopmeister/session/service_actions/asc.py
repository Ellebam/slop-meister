"""Read one App Store Connect app through a Team API key, signed per run, never stored."""

import base64
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import time
from urllib.parse import urlsplit

from .constants import OPENSSL
from .operations import Form, Kind, Table, _number
from .wire import label

# The key only ever authenticates to this origin, so no profile value can redirect it.
ORIGIN = "https://api.appstoreconnect.apple.com"
SUCCESS = "ASC_READ_PASS"
AUDIENCE = "appstoreconnect-v1"
# Apple refuses tokens living longer than 20 minutes. One run ends after five.
TOKEN_SECONDS = 600
KEY_LIMIT = 4096
KEY_ID = re.compile(r"[A-Z0-9]{10}")
ISSUER = re.compile(r"[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}")
PEM = re.compile(r"-----BEGIN PRIVATE KEY-----(.+)-----END PRIVATE KEY-----", re.S)
APP_ID = re.compile(r"[1-9][0-9]{0,19}")
SIGNER_ENV = {"PATH": "/usr/bin:/bin", "LANG": "C"}
UNAVAILABLE = "unavailable"
# Hosts seen serving screenshots in an authorized feedback read. Others are reported, not fetched.
SCREENSHOT_HOSTS = frozenset({"tf-feedback.itunes.apple.com"})
IMAGE_LIMIT = 8 * 1024 * 1024
IMAGES_LIMIT = 64 * 1024 * 1024
IMAGE_TYPES = ((b"\x89PNG\r\n\x1a\n", "png"), (b"\xff\xd8\xff", "jpg"))
HOST = re.compile(r"[a-z0-9.-]{1,253}")

COUNT = Kind(_number(50, 1), "a number from 1 to 50")
TABLE = Table(
    {
        flag: Form(options=("--limit",), defaults={"limit": 10})
        for flag in ("--builds", "--feedback", "--releases")
    },
    {"--limit": COUNT},
)


def _base64url(raw: bytes) -> str:
    return base64.urlsafe_b64encode(raw).rstrip(b"=").decode()


def _raw(der: bytes) -> bytes:
    """ES256 in a JWT is r and s as 32 bytes each, OpenSSL writes them as a DER sequence."""
    if len(der) < 8 or der[0] != 0x30 or der[1] != len(der) - 2:
        raise ValueError("CREDENTIAL_INPUT_INVALID")
    numbers, rest = [], der[2:]
    for _ in range(2):
        size = rest[1] if len(rest) > 2 and rest[0] == 0x02 else 0
        number = int.from_bytes(rest[2 : 2 + size], "big")
        if not 0 < size <= 33 or len(rest) < 2 + size or not 0 < number < 2**256:
            raise ValueError("CREDENTIAL_INPUT_INVALID")
        numbers.append(number.to_bytes(32, "big"))
        rest = rest[2 + size :]
    if rest:
        raise ValueError("CREDENTIAL_INPUT_INVALID")
    return b"".join(numbers)


def signature(pem: bytes, message: bytes) -> bytes:
    """Sign with the fixed OpenSSL, handing it the key through a pipe so it never lands on disk."""
    if len(pem) > KEY_LIMIT:
        raise ValueError("CREDENTIAL_INPUT_INVALID")
    key_read, key_write = os.pipe()
    try:
        # The bounded key fits the pipe buffer, so writing before the start cannot block.
        os.write(key_write, pem)
        os.close(key_write)
        key_write = -1
        result = subprocess.run(
            [str(OPENSSL), "dgst", "-sha256", "-sign", f"/dev/fd/{key_read}"],
            input=message,
            capture_output=True,
            env=SIGNER_ENV,
            pass_fds=(key_read,),
            timeout=10,
        )
    except (
        OSError,
        subprocess.SubprocessError,
    ):
        raise ValueError("CREDENTIAL_INPUT_INVALID") from None
    finally:
        os.close(key_read)
        if key_write >= 0:
            os.close(key_write)
    if result.returncode:
        raise ValueError("CREDENTIAL_INPUT_INVALID")
    return _raw(result.stdout)


def _key(text: str) -> bytes:
    """The note may hold the PEM with its line breaks changed, so rebuild its canonical shape."""
    match = PEM.fullmatch(text.strip()) if len(text) <= KEY_LIMIT else None
    body = "".join(match[1].split()) if match else ""
    if not re.fullmatch(r"[A-Za-z0-9+/]+={0,2}", body):
        raise ValueError("CREDENTIAL_INPUT_INVALID")
    lines = "\n".join(body[start : start + 64] for start in range(0, len(body), 64))
    return f"-----BEGIN PRIVATE KEY-----\n{lines}\n-----END PRIVATE KEY-----\n".encode()


def token(environ: dict = os.environ) -> str:
    """A short-lived token from the resolved key, removing the key material from the environment."""
    pem, key_id, issuer = (
        environ.pop(name, "") for name in ("ASC_KEY", "ASC_KEY_ID", "ASC_ISSUER")
    )
    key_id, issuer = key_id.strip(), issuer.strip()
    if not KEY_ID.fullmatch(key_id) or not ISSUER.fullmatch(issuer):
        raise ValueError("CREDENTIAL_INPUT_INVALID")
    issued = int(time.time())
    header = {"alg": "ES256", "kid": key_id, "typ": "JWT"}
    claims = {"iss": issuer, "iat": issued, "exp": issued + TOKEN_SECONDS, "aud": AUDIENCE}
    signing = ".".join(_base64url(json.dumps(part).encode()) for part in (header, claims))
    return signing + "." + _base64url(signature(_key(pem), signing.encode()))


def _document(response) -> tuple[list, dict]:
    """The listed resources and the attributes of every included one, keyed by type and ID."""
    if not isinstance(response, dict) or not isinstance(response.get("data"), list):
        raise ValueError("RESPONSE_INVALID")
    included = {}
    for item in response.get("included", []):
        included[(item["type"], item["id"])] = item.get("attributes", {})
    return response["data"], included


def _related(resource: dict, name: str, included: dict):
    """Related attributes, or None when the response does not carry the relationship."""
    link = resource.get("relationships", {}).get(name, {}).get("data")
    if isinstance(link, list):
        found = [included.get((item["type"], item["id"])) for item in link]
        return None if None in found else found
    return included.get((link["type"], link["id"])) if isinstance(link, dict) else None


def _text(value):
    return None if value is None else label(value)


def _build_of(resource: dict, included: dict):
    build = _related(resource, "build", included)
    link = resource.get("relationships", {}).get("build", {}).get("data")
    if build is None:
        return UNAVAILABLE
    return {"id": link["id"], "build_number": _text(build.get("version"))}


def _builds(client, app_id: str, operation: dict, _files) -> dict:
    include = "buildBetaDetail,betaBuildLocalizations,preReleaseVersion"
    query = {"filter[app]": app_id, "sort": "-uploadedDate", "limit": operation["limit"]}
    response = client.get("v1/builds", {**query, "include": include})
    items, included = _document(response)
    builds = []
    for item in items:
        attributes, version = item["attributes"], _related(item, "preReleaseVersion", included)
        detail = _related(item, "buildBetaDetail", included)
        notes = _related(item, "betaBuildLocalizations", included)
        builds.append(
            {
                "id": item["id"],
                "build_number": _text(attributes.get("version")),
                "version": UNAVAILABLE if version is None else _text(version.get("version")),
                "platform": UNAVAILABLE if version is None else _text(version.get("platform")),
                "uploaded": _text(attributes.get("uploadedDate")),
                "processing_state": _text(attributes.get("processingState")),
                "expired": attributes.get("expired"),
                "testflight": UNAVAILABLE
                if detail is None
                else {
                    "internal": _text(detail.get("internalBuildState")),
                    "external": _text(detail.get("externalBuildState")),
                },
                "what_to_test": UNAVAILABLE
                if notes is None
                else [
                    {"locale": _text(note.get("locale")), "text": _text(note.get("whatsNew"))}
                    for note in notes
                ],
            }
        )
    return {"builds": builds, "has_more": bool(response.get("links", {}).get("next"))}


def _directory(value) -> Path:
    """The entry's private directory, the only place a screenshot may be written."""
    path = Path(value) if isinstance(value, str) else None
    info = path.lstat() if path and path.is_absolute() else None
    if (
        info is None
        or not stat.S_ISDIR(info.st_mode)
        or info.st_uid != os.getuid()
        or stat.S_IMODE(info.st_mode) != 0o700
    ):
        raise ValueError("CONFIG_INVALID")
    return path


def _refusal(url) -> str | None:
    """Why a screenshot URL is not fetched: only plain HTTPS to a confirmed host passes."""
    parts = urlsplit(url) if isinstance(url, str) and len(url) <= 4096 else None
    if parts is None or any(ord(char) <= 32 or ord(char) >= 127 for char in url):
        return "URL_NOT_ALLOWED"
    try:
        port = parts.port
    except ValueError:
        return "URL_NOT_ALLOWED"
    if parts.scheme != "https" or port is not None or parts.netloc.lower() != parts.hostname:
        return "URL_NOT_ALLOWED"
    return None if parts.hostname in SCREENSHOT_HOSTS else "HOST_NOT_ALLOWED"


def _save(client, image: dict, target: Path, budget: list[int]) -> dict:
    url = image.get("url")
    entry = {"width": image.get("width"), "height": image.get("height")}
    reason = _refusal(url) or ("READ_LIMIT" if budget[0] <= 0 else None)
    if reason:
        host = urlsplit(url).hostname if reason == "HOST_NOT_ALLOWED" else None
        return {
            **entry,
            "saved": False,
            "reason": reason,
            "host": host if host and HOST.fullmatch(host) else None,
        }
    status, content = client.image(url, min(IMAGE_LIMIT, budget[0]))
    budget[0] -= len(content)
    kind = next((suffix for magic, suffix in IMAGE_TYPES if content.startswith(magic)), None)
    if status != 200 or kind is None:
        return {
            **entry,
            "saved": False,
            "reason": f"HTTP_{status:03d}" if status != 200 else "NOT_AN_IMAGE",
        }
    path = target.with_suffix("." + kind)
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600)
    with os.fdopen(fd, "wb") as stream:
        stream.write(content)
    digest = hashlib.sha256(content).hexdigest()
    return {**entry, "saved": True, "path": str(path), "bytes": len(content), "sha256": digest}


def _feedback(client, app_id: str, operation: dict, files) -> dict:
    directory = _directory(files)
    query = {"sort": "-createdDate", "limit": operation["limit"], "include": "build,tester"}
    response = client.get(f"v1/apps/{app_id}/betaFeedbackScreenshotSubmissions", query)
    items, included = _document(response)
    budget, feedback = [IMAGES_LIMIT], []
    for number, item in enumerate(items, 1):
        attributes, tester = item["attributes"], _related(item, "tester", included)
        images = attributes.get("screenshots") or []
        feedback.append(
            {
                "id": item["id"],
                "created": _text(attributes.get("createdDate")),
                "comment": _text(attributes.get("comment")),
                "email": _text(attributes.get("email")),
                "tester": UNAVAILABLE
                if tester is None
                else {
                    "first_name": _text(tester.get("firstName")),
                    "last_name": _text(tester.get("lastName")),
                    "email": _text(tester.get("email")),
                },
                "device": {
                    key: _text(attributes.get(name))
                    for key, name in (
                        ("model", "deviceModel"),
                        ("os_version", "osVersion"),
                        ("family", "deviceFamily"),
                        ("platform", "devicePlatform"),
                    )
                },
                "build": _build_of(item, included),
                "screenshots": [
                    _save(client, image, directory / f"feedback-{number:02d}-{index}", budget)
                    for index, image in enumerate(images, 1)
                ],
            }
        )
    return {"feedback": feedback, "has_more": bool(response.get("links", {}).get("next"))}


def _releases(client, app_id: str, operation: dict, _files) -> dict:
    query = {"limit": operation["limit"], "include": "build"}
    response = client.get(f"v1/apps/{app_id}/appStoreVersions", query)
    items, included = _document(response)
    names = (
        ("version", "versionString"),
        ("platform", "platform"),
        ("state", "appStoreState"),
        ("version_state", "appVersionState"),
        ("release_type", "releaseType"),
        ("created", "createdDate"),
        ("earliest_release", "earliestReleaseDate"),
    )
    releases = [
        {
            "id": item["id"],
            **{key: _text(item["attributes"].get(name)) for key, name in names},
            "build": _build_of(item, included),
        }
        for item in items
    ]
    return {"releases": releases, "has_more": bool(response.get("links", {}).get("next"))}


FORMS = {"builds": _builds, "feedback": _feedback, "releases": _releases}


def read(client, data: dict) -> dict:
    app_id, operation = data.get("app_id"), data["operation"]
    if not isinstance(app_id, str) or not APP_ID.fullmatch(app_id):
        raise ValueError("CONFIG_INVALID")
    app = client.get(f"v1/apps/{app_id}")
    resource = app.get("data") if isinstance(app, dict) else None
    if not isinstance(resource, dict) or (resource.get("type"), resource.get("id")) != (
        "apps",
        app_id,
    ):
        raise ValueError("IDENTITY_MISMATCH")
    try:
        attributes = resource.get("attributes", {})
        result = {
            "result": SUCCESS,
            "operation": operation,
            "app": {
                "id": app_id,
                "name": _text(attributes.get("name")),
                "bundle_id": _text(attributes.get("bundleId")),
            },
        }
        return result | FORMS[operation["mode"]](client, app_id, operation, data.get("files"))
    except (
        KeyError,
        TypeError,
        AttributeError,
    ):
        raise ValueError("RESPONSE_INVALID") from None
