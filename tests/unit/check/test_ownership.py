"""Exited processes have no identity, but unverified inspection errors remain visible."""

import ctypes
import errno
from pathlib import Path
from unittest.mock import Mock

import pytest

from slopmeister.check import ownership


@pytest.mark.parametrize("error_number", (errno.ENOENT, errno.ESRCH))
def test_identity_treats_a_process_that_exits_during_stat_read_as_gone(monkeypatch, error_number):
    monkeypatch.setattr(ownership.sys, "platform", "linux")
    read = Mock(side_effect=OSError(error_number, "process exited"))
    monkeypatch.setattr(Path, "read_text", read)

    assert ownership.identity(123) is None
    read.assert_called_once()


def test_identity_does_not_hide_permission_errors(monkeypatch):
    monkeypatch.setattr(ownership.sys, "platform", "linux")
    read = Mock(side_effect=PermissionError(errno.EACCES, "inspection denied"))
    monkeypatch.setattr(Path, "read_text", read)

    with pytest.raises(PermissionError, match="inspection denied"):
        ownership.identity(123)
    read.assert_called_once()


@pytest.fixture
def darwin_inspection(monkeypatch):
    results = []

    def inspect(_pid, _flavor, _arg, buffer, _size):
        size, state, error_number = results.pop(0)
        info = buffer._obj
        info.header[1], info.details[1] = state, 123
        info.seconds, info.microseconds = 7, 8
        ctypes.set_errno(error_number)
        return size

    native = Mock(side_effect=inspect)
    monkeypatch.setattr(ownership.sys, "platform", "darwin")
    monkeypatch.setattr(ctypes, "CDLL", Mock(return_value=Mock(proc_pidinfo=native)))
    return results, native


@pytest.mark.parametrize(
    ("result", "expected"),
    [
        ((ctypes.sizeof(ownership._BSDInfo), 2, 0), "7:8"),
        ((ctypes.sizeof(ownership._BSDInfo), 5, 0), None),
        ((0, 0, errno.ESRCH), None),
    ],
    ids=["live", "zombie", "absent"],
)
def test_native_identity_does_not_reinspect_a_conclusive_result(
    darwin_inspection, result, expected
):
    results, native = darwin_inspection
    results.append(result)
    assert ownership.identity(123) == expected
    native.assert_called_once()


@pytest.mark.parametrize("first_size", [0, 1], ids=["failed", "short"])
@pytest.mark.parametrize(
    ("second", "stopped"),
    [
        ((0, 0, errno.ESRCH), True),
        ((ctypes.sizeof(ownership._BSDInfo), 5, 0), True),
        ((ctypes.sizeof(ownership._BSDInfo), 2, 0), False),
        ((0, 0, errno.EACCES), False),
        ((1, 5, errno.ESRCH), False),
    ],
    ids=["absent", "zombie", "live", "denied", "short-zombie"],
)
def test_failed_native_inspection_clears_only_a_confirmed_exit(
    darwin_inspection, first_size, second, stopped
):
    results, native = darwin_inspection
    results.extend([(first_size, 0, errno.EPERM), second])
    if stopped:
        assert ownership.identity(123) is None
    else:
        with pytest.raises(OSError, match="cannot inspect test process 123") as raised:
            ownership.identity(123)
        assert raised.value.errno == errno.EPERM
    assert native.call_count == 2
