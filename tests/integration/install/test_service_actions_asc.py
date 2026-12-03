"""App Store Connect signing and image download through the real OpenSSL and a stand-in curl."""

import base64
import json
import subprocess

import pytest

from slopmeister.install.service_actions import validate_profile
from slopmeister.session.service_actions import asc, runtime, transport
from slopmeister.session.service_actions.constants import OPENSSL
from tests.integration.install.helpers import asc_profile, consumer


def _p256():
    raw = _openssl("ecparam", "-name", "prime256v1", "-genkey", "-noout")
    return _openssl("pkcs8", "-topk8", "-nocrypt", data=raw)


def _openssl(*args, data=None):
    return subprocess.run([str(OPENSSL), *args], input=data, capture_output=True, check=True).stdout


def _der(raw: bytes) -> bytes:
    def integer(value: bytes) -> bytes:
        value = value.lstrip(b"\0") or b"\0"
        value = b"\0" + value if value[0] & 0x80 else value
        return b"\x02" + bytes([len(value)]) + value

    body = integer(raw[:32]) + integer(raw[32:])
    return b"\x30" + bytes([len(body)]) + body


def _decode(part: str) -> bytes:
    return base64.urlsafe_b64decode(part + "=" * (-len(part) % 4))


def test_token_verifies_against_the_key_and_removes_the_key_from_the_environment(tmp_path):
    """Bug: Apple refuses the token, or the key material stays in the provider's environment."""
    key = _p256()
    (public := tmp_path / "public.pem").write_bytes(_openssl("pkey", "-pubout", data=key))
    environ = {
        # A note field may keep the PEM with its line breaks turned into spaces.
        "ASC_KEY": key.decode().replace("\n", " "),
        "ASC_KEY_ID": "ABCDE12345",
        "ASC_ISSUER": "57246542-96fe-1a63-e053-0824d011072a",
        "OTHER": "kept",
    }
    header, claims, signature = asc.token(environ).split(".")
    assert environ == {"OTHER": "kept"}
    assert json.loads(_decode(header)) == {"alg": "ES256", "kid": "ABCDE12345", "typ": "JWT"}
    body = json.loads(_decode(claims))
    assert body["iss"] == "57246542-96fe-1a63-e053-0824d011072a"
    assert body["aud"] == "appstoreconnect-v1" and 0 < body["exp"] - body["iat"] <= 1200
    (signed := tmp_path / "signature.der").write_bytes(_der(_decode(signature)))

    def verify(message: str) -> int:
        command = [
            str(OPENSSL),
            "dgst",
            "-sha256",
            "-verify",
            str(public),
            "-signature",
            str(signed),
        ]
        return subprocess.run(command, input=message.encode(), capture_output=True).returncode

    assert verify(header + "." + claims) == 0
    assert verify(header + "." + claims + "x") != 0


@pytest.mark.parametrize(
    "change", [{"ASC_KEY": "op://Automation/ASC_KEY/notesPlain"}, {"ASC_KEY_ID": "abcde12345"}]
)
def test_unresolved_or_malformed_key_input_is_refused(change):
    key = _p256()
    environ = {
        "ASC_KEY": key.decode(),
        "ASC_KEY_ID": "ABCDE12345",
        "ASC_ISSUER": "57246542-96fe-1a63-e053-0824d011072a",
    } | change
    with pytest.raises(ValueError, match="CREDENTIAL_INPUT_INVALID"):
        asc.token(environ)


def test_signer_prerequisite_names_openssl_that_cannot_sign_from_a_descriptor(
    tmp_path, monkeypatch
):
    """Bug: a host whose OpenSSL cannot read the key from a pipe fails only after op resolves it."""
    fake = tmp_path / "openssl"
    fake.write_text(f'#!/bin/sh\n[ "$1" = dgst ] && exit 1\nexec {OPENSSL} "$@"\n')
    fake.chmod(0o700)
    expected = str(fake) + " signing ES256 from a descriptor"
    monkeypatch.setattr(runtime, "OPENSSL", fake)
    monkeypatch.setattr(asc, "OPENSSL", fake)
    assert expected in runtime.missing(signer=True)
    assert expected not in runtime.missing(signer=False)
    monkeypatch.setattr(asc, "OPENSSL", OPENSSL)
    monkeypatch.setattr(runtime, "OPENSSL", OPENSSL)
    assert not [item for item in runtime.missing(signer=True) if "ES256" in item]


def _curl(tmp_path, monkeypatch, body: str):
    fake = tmp_path / "curl"
    # Like curl, read the config named last, and keep it and the arguments for the test.
    record = (
        f'for a; do cfg=$a; done\ncat "$cfg" > {tmp_path}/config\necho "$@" > {tmp_path}/argv\n'
    )
    fake.write_text("#!/bin/sh\n" + record + body)
    fake.chmod(0o700)
    monkeypatch.setattr(transport, "CURL", fake)


def test_endless_image_without_a_declared_length_stops_at_the_limit(tmp_path, monkeypatch):
    """Bug: a server that sends no length streams an image past the cap into memory."""
    _curl(tmp_path, monkeypatch, "exec head -c 1048576 /dev/zero\n")
    with pytest.raises(ValueError, match="RESPONSE_TOO_LARGE"):
        transport.image("https://images.example.invalid/a.png", 5, 4096)


def test_image_link_travels_in_the_config_pipe_not_the_arguments(tmp_path, monkeypatch):
    """Bug: a screenshot link that grants access by itself is visible in curl's command line."""
    url = "https://images.example.invalid/a.png?signature=private"
    marker = transport.MARKER.decode().replace("\n", "\\n")
    _curl(tmp_path, monkeypatch, f"printf 'PNGDATA'\nprintf '{marker}200' >&2\n")
    assert transport.image(url, 5, 4096) == (200, b"PNGDATA")
    assert (tmp_path / "config").read_text() == f'url = "{url}"\n'
    argv = (tmp_path / "argv").read_text()
    assert "signature" not in argv and "--globoff" in argv


def test_asc_profile_is_accepted_without_an_origin():
    data = asc_profile("example")
    assert validate_profile(dict(data), "example", "asc-read") == data


@pytest.mark.parametrize(
    "change,message",
    [
        ({"origin": "https://api.example.invalid"}, "missing, unknown or invalid"),
        ({"expected_user": "reader"}, "missing, unknown or invalid"),
        ({"app_id": "12a"}, "numeric app ID"),
        ({"key_ref": "op://Other/ASC_KEY/notesPlain"}, "selected vault"),
    ],
)
def test_asc_profile_cannot_redirect_the_key_or_leave_its_vault(change, message):
    """Bug: a profile sends the signed token to another host or reads a key from another vault."""
    with pytest.raises(ValueError, match=message):
        validate_profile(asc_profile("example") | change, "example", "asc-read")


def test_signer_prerequisite_runs_before_any_credential_access(tmp_path, monkeypatch):
    module, data, _ = consumer(tmp_path, monkeypatch)
    (tmp_path / "config.json").write_text(json.dumps(asc_profile("example") | {"native": False}))
    seen = []

    def require(**kwargs):
        seen.append(kwargs)
        raise ValueError("LOCAL_PREREQUISITE_MISSING")

    monkeypatch.setattr(module.runtime, "require", require)
    monkeypatch.setattr(module, "service_token", lambda *args: pytest.fail("no credential access"))
    with pytest.raises(ValueError, match="LOCAL_PREREQUISITE_MISSING"):
        module.fetch(["--builds"])
    assert seen == [dict(check_current=True, module_root=tmp_path, cert=False, signer=True)]
