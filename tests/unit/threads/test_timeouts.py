"""Inspection errors are never evidence that a process is absent."""

import subprocess

import pytest

from slopmeister.threads import occupants


@pytest.mark.parametrize(
    "query,name",
    [
        (lambda: occupants.matching("fixture"), "pgrep"),
        (lambda: occupants.signature(123), "ps"),
        (lambda: occupants.cwd(123), "lsof"),
        (occupants.parents, "ps"),
    ],
)
def test_timeout_is_named_without_printing_process_arguments(monkeypatch, query, name):
    def stuck(argv, **options):
        raise subprocess.TimeoutExpired([*argv, "private-arguments"], options["timeout"])

    monkeypatch.setattr(subprocess, "run", stuck)
    with pytest.raises(occupants.CensusError, match=f"timed out: {name}") as failure:
        query()
    assert "private-arguments" not in str(failure.value)


@pytest.mark.parametrize("code,output", [(2, ""), (0, "not-a-pid"), (0, "0"), (0, "")])
def test_bad_lookup_cannot_be_treated_as_no_match(monkeypatch, code, output):
    monkeypatch.setattr(
        occupants, "run", lambda argv: subprocess.CompletedProcess(argv, code, output)
    )
    with pytest.raises(occupants.CensusError, match="pgrep"):
        occupants.matching("fixture")
