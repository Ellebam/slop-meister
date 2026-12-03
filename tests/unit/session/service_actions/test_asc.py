"""App Store Connect reads stay on one app and save only private images from confirmed hosts."""

from collections import deque
import hashlib

import pytest

from slopmeister.session.service_actions import arguments, asc, transport

APP = "1234567890"
PNG = b"\x89PNG\r\n\x1a\n" + b"synthetic pixels"
SHOTS = "images.example.invalid"


class Client:
    def __init__(self, *responses, images=()):
        self.responses = deque(responses)
        self.images = deque(images)
        self.calls = []
        self.fetched = []

    def get(self, path, query=None):
        self.calls.append((path, query))
        return self.responses.popleft()

    def image(self, url, limit):
        self.fetched.append((url, limit))
        return self.images.popleft()


def _app(app_id=APP):
    attributes = {"name": "Demo", "bundleId": "invalid.example.demo"}
    return {"data": {"type": "apps", "id": app_id, "attributes": attributes}}


@pytest.mark.parametrize(
    "args", [["--screenshots"], ["--builds", "--limit", "51"], ["--builds", "--limit", "0"]]
)
def test_only_the_three_forms_and_a_bounded_limit_are_accepted(args):
    assert arguments.parse("asc-read", ["--builds"]) == {"mode": "builds", "limit": 10}
    with pytest.raises(arguments.Rejected):
        arguments.parse("asc-read", args)


def test_another_app_is_refused_before_any_form_request():
    client = Client(_app("999"))
    data = {"action": "asc-read", "app_id": APP, "operation": {"mode": "builds", "limit": 1}}
    with pytest.raises(ValueError, match="IDENTITY_MISMATCH"):
        asc.read(client, data)
    assert client.calls == [(f"v1/apps/{APP}", None)]


def _link(kind, ident):
    return {"data": {"type": kind, "id": ident}}


def test_builds_carry_version_state_and_what_to_test_texts():
    builds = {
        "data": [
            {
                "type": "builds",
                "id": "b1",
                "attributes": {
                    "version": "42",
                    "uploadedDate": "2026-11-19T10:00:00Z",
                    "processingState": "VALID",
                    "expired": False,
                },
                "relationships": {
                    "preReleaseVersion": _link("preReleaseVersions", "p1"),
                    "buildBetaDetail": _link("buildBetaDetails", "d1"),
                    "betaBuildLocalizations": {
                        "data": [{"type": "betaBuildLocalizations", "id": "l1"}]
                    },
                },
            },
            {"type": "builds", "id": "b2", "attributes": {"version": "41"}},
        ],
        "included": [
            {
                "type": "preReleaseVersions",
                "id": "p1",
                "attributes": {"version": "1.4.0", "platform": "IOS"},
            },
            {
                "type": "buildBetaDetails",
                "id": "d1",
                "attributes": {
                    "internalBuildState": "IN_BETA_TESTING",
                    "externalBuildState": "READY_FOR_BETA_SUBMISSION",
                },
            },
            {
                "type": "betaBuildLocalizations",
                "id": "l1",
                "attributes": {"locale": "en-US", "whatsNew": "Try the list"},
            },
        ],
        "links": {"next": "https://api.appstoreconnect.apple.com/v1/builds?cursor=x"},
    }
    client = Client(_app(), builds)
    data = {"action": "asc-read", "app_id": APP, "operation": {"mode": "builds", "limit": 2}}
    result = asc.read(client, data)
    assert client.calls[1] == (
        "v1/builds",
        {
            "filter[app]": APP,
            "sort": "-uploadedDate",
            "limit": 2,
            "include": "buildBetaDetail,betaBuildLocalizations,preReleaseVersion",
        },
    )
    assert result["result"] == "ASC_READ_PASS" and result["has_more"] is True
    assert result["app"] == {"id": APP, "name": "Demo", "bundle_id": "invalid.example.demo"}
    assert result["builds"][0] == {
        "id": "b1",
        "build_number": "42",
        "version": "1.4.0",
        "platform": "IOS",
        "uploaded": "2026-11-19T10:00:00Z",
        "processing_state": "VALID",
        "expired": False,
        "testflight": {"internal": "IN_BETA_TESTING", "external": "READY_FOR_BETA_SUBMISSION"},
        "what_to_test": [{"locale": "en-US", "text": "Try the list"}],
    }
    absent = result["builds"][1]
    assert absent["version"] == absent["testflight"] == absent["what_to_test"] == "unavailable"


def test_releases_carry_store_state_and_their_build():
    versions = {
        "data": [
            {
                "type": "appStoreVersions",
                "id": "v1",
                "attributes": {
                    "versionString": "1.4.0",
                    "platform": "IOS",
                    "appStoreState": "WAITING_FOR_REVIEW",
                    "appVersionState": "WAITING_FOR_REVIEW",
                    "releaseType": "MANUAL",
                    "createdDate": "2026-11-18T09:00:00Z",
                },
                "relationships": {"build": _link("builds", "b1")},
            }
        ],
        "included": [{"type": "builds", "id": "b1", "attributes": {"version": "42"}}],
    }
    client = Client(_app(), versions)
    data = {"action": "asc-read", "app_id": APP, "operation": {"mode": "releases", "limit": 5}}
    result = asc.read(client, data)
    assert client.calls[1] == (f"v1/apps/{APP}/appStoreVersions", {"limit": 5, "include": "build"})
    assert result["releases"] == [
        {
            "id": "v1",
            "version": "1.4.0",
            "platform": "IOS",
            "state": "WAITING_FOR_REVIEW",
            "version_state": "WAITING_FOR_REVIEW",
            "release_type": "MANUAL",
            "created": "2026-11-18T09:00:00Z",
            "earliest_release": None,
            "build": {"id": "b1", "build_number": "42"},
        }
    ]
    assert result["has_more"] is False


def test_feedback_saves_only_private_images_from_a_confirmed_https_host(tmp_path, monkeypatch):
    """Bug: a screenshot lands world-readable, or a foreign, plain or redirected URL is fetched."""
    monkeypatch.setattr(asc, "SCREENSHOT_HOSTS", frozenset({SHOTS}))
    directory = tmp_path / "shots"
    directory.mkdir(mode=0o700)
    urls = [
        f"https://{SHOTS}/one.png",
        f"http://{SHOTS}/two.png",
        "https://elsewhere.example.invalid/three.png",
        f"https://{SHOTS}/moved.png",
    ]
    feedback = {
        "data": [
            {
                "type": "betaFeedbackScreenshotSubmissions",
                "id": "f1",
                "attributes": {
                    "createdDate": "2026-11-19T11:00:00Z",
                    "comment": "The list is empty",
                    "deviceModel": "iPhone16,1",
                    "osVersion": "26.1",
                    "screenshots": [{"url": url, "width": 1, "height": 2} for url in urls],
                },
                "relationships": {
                    "build": _link("builds", "b1"),
                    "tester": _link("betaTesters", "t1"),
                },
            }
        ],
        "included": [
            {"type": "builds", "id": "b1", "attributes": {"version": "42"}},
            {
                "type": "betaTesters",
                "id": "t1",
                "attributes": {"firstName": "Test", "email": "tester@example.invalid"},
            },
        ],
    }
    client = Client(_app(), feedback, images=[(200, PNG), (302, b"")])
    data = {
        "action": "asc-read",
        "app_id": APP,
        "files": str(directory),
        "operation": {"mode": "feedback", "limit": 1},
    }
    item = asc.read(client, data)["feedback"][0]
    assert [url for url, _ in client.fetched] == [urls[0], urls[3]]
    assert all(limit == asc.IMAGE_LIMIT for _, limit in client.fetched)
    saved, plain, foreign, moved = item["screenshots"]
    path = directory / "feedback-01-1.png"
    assert saved == {
        "width": 1,
        "height": 2,
        "saved": True,
        "path": str(path),
        "bytes": len(PNG),
        "sha256": hashlib.sha256(PNG).hexdigest(),
    }
    assert path.read_bytes() == PNG and path.stat().st_mode & 0o777 == 0o600
    assert (plain["saved"], plain["reason"]) == (False, "URL_NOT_ALLOWED")
    assert (foreign["reason"], foreign["host"]) == ("HOST_NOT_ALLOWED", "elsewhere.example.invalid")
    assert (moved["saved"], moved["reason"]) == (False, "HTTP_302")
    assert item["build"] == {"id": "b1", "build_number": "42"}
    assert item["tester"] == {
        "first_name": "Test",
        "last_name": None,
        "email": "tester@example.invalid",
    }
    assert item["device"]["model"] == "iPhone16,1" and item["comment"] == "The list is empty"


def test_feedback_refuses_a_shared_image_directory(tmp_path):
    directory = tmp_path / "shared"
    directory.mkdir()
    directory.chmod(0o755)
    data = {
        "action": "asc-read",
        "app_id": APP,
        "files": str(directory),
        "operation": {"mode": "feedback", "limit": 1},
    }
    with pytest.raises(ValueError, match="CONFIG_INVALID"):
        asc.read(Client(_app()), data)


def test_image_request_carries_no_credentials_and_follows_no_redirect():
    command = transport._image_command(9, 5, 1024)
    assert not {"--header", "-H", "--location", "-L", "--user", "-u"} & set(command)
    assert command[command.index("--proto") + 1] == "=https" and "--globoff" in command
    assert command[command.index("--config") + 1] == "/dev/fd/9"


@pytest.mark.parametrize(
    "url",
    [
        f"https://@{SHOTS}/a.png",
        f"https://:@{SHOTS}/a.png",
        f"https://{SHOTS}:/a.png",
        f"https://{SHOTS}:443/a.png",
        "https:///a.png",
    ],
)
def test_screenshot_url_authority_must_be_the_bare_host(monkeypatch, url):
    """Bug: an empty user part makes curl send an Authorization header, or a port slips through."""
    monkeypatch.setattr(asc, "SCREENSHOT_HOSTS", frozenset({SHOTS}))
    assert asc._refusal(f"https://{SHOTS}/a.png") is None
    assert asc._refusal(url) == "URL_NOT_ALLOWED"


def test_shipped_host_list_fetches_apples_screenshot_host_and_no_lookalike():
    """Bug: the shipped list refuses Apple's screenshot host, so no feedback read saves an image."""
    assert asc._refusal("https://tf-feedback.itunes.apple.com/a.jpg?token=private") is None
    for host in ("tf-feedback.itunes.apple.com.example.invalid", "itunes.apple.com"):
        assert asc._refusal(f"https://{host}/a.jpg") == "HOST_NOT_ALLOWED"
