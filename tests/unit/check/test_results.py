"""Failure-first console rendering, bounds, redaction and CI outputs stay correct."""

import io
from pathlib import Path

from slopmeister.check import diagnostics, results
from slopmeister.check.diagnostics import FailureItem
from tests.support.trees import write


def failed_result(log: Path, check_id: str = "fixture-failure") -> dict:
    return {
        "elapsed_seconds": 1.4,
        "results": [
            {"id": "ruff", "returncode": 0, "elapsed_seconds": 0.1, "log": str(log.parent / "r")},
            {"id": check_id, "returncode": 1, "elapsed_seconds": 1.0, "log": str(log)},
        ],
    }


def test_passing_gate_prints_single_compact_summary(tmp_path: Path) -> None:
    res = {
        "results": [
            {"id": "ruff", "returncode": 0, "elapsed_seconds": 0.1, "log": str(tmp_path / "r")},
            {"id": "quality", "returncode": 0, "elapsed_seconds": 1.2, "log": str(tmp_path / "q")},
        ]
    }
    lines = results.console_lines(res, terminal=False)
    assert lines == ["PASS (2): ruff 0.1s, quality 1.2s"]


def test_terminal_and_non_terminal_both_lead_with_failure_before_pass(tmp_path: Path) -> None:
    log = write(tmp_path, "failed.log", "FAILED tests/unit/test_a.py::test_x\n")
    for is_tty in (True, False):
        lines = results.console_lines(failed_result(log), terminal=is_tty, root=tmp_path)
        assert lines[0].startswith("FAIL fixture-failure 1.0s")
        assert any("FAILED tests/unit/test_a.py::test_x" in line for line in lines)
        assert lines[-1] == "PASS (1): ruff"


def test_known_check_failure_prints_targeted_fix_hint(tmp_path: Path) -> None:
    log = write(
        tmp_path,
        "typecheck.log",
        "slopmeister/a.py:3:1: error[invalid-return-type] expected int\n",
    )
    lines = results.console_lines(failed_result(log, "typecheck"), terminal=False, root=tmp_path)
    assert any(
        line.startswith(
            "  fix: fix type errors at file:line above, then rerun "
            ".venv/bin/python -m slopmeister.check.typecheck slopmeister/a.py"
        )
        for line in lines
    )
    py_item = FailureItem(
        "pytest-unit", "tests/unit/test_a.py::test_x[p0]", "tests/unit/test_a.py", 5, "fail"
    )
    py_lines = results.console_lines(
        failed_result(log, "pytest-unit"), terminal=False, failures=[py_item], root=tmp_path
    )
    assert (
        "  fix: rerun with .venv/bin/python -m pytest -q 'tests/unit/test_a.py::test_x[p0]'"
        in py_lines
    )


def test_missing_venv_prints_task_tools_fix_hint(tmp_path: Path) -> None:
    log = write(
        tmp_path,
        "vulture.log",
        "[Errno 2] No such file or directory: '/repo/.venv/bin/vulture'\n",
    )
    lines = results.console_lines(failed_result(log, "vulture"), terminal=False, root=tmp_path)
    assert any("run `task tools`" in line for line in lines)
    assert not any("delete unused code" in line for line in lines)


def test_non_terminal_failure_handles_bad_bytes(tmp_path: Path) -> None:
    log = tmp_path / "failed.log"
    log.write_bytes(b"bad byte: \xff\nFAILED tests/test_widget.py::test_broken\n")
    output = "\n".join(results.console_lines(failed_result(log), terminal=False, root=tmp_path))
    assert "bad byte: \ufffd" in output
    assert "FAILED tests/test_widget.py::test_broken" in output
    assert "truncated" not in output


def test_console_enforces_line_and_byte_bounds(tmp_path: Path) -> None:
    log = write(tmp_path, "lines.log", "placeholder\n")
    many = [
        FailureItem("pytest-unit", f"tests/t.py::test_{i}", "tests/t.py", i + 1, "boom", ("x",))
        for i in range(60)
    ]
    lines = results.console_lines(
        failed_result(log, "pytest-unit"), terminal=False, failures=many, root=tmp_path
    )
    assert any("truncated" in line for line in lines)
    assert len(lines) <= results.FAILURE_LINES + 5
    huge = [
        FailureItem("pytest-unit", "tests/t.py::test_big", "tests/t.py", 1, "big", ("a" * 500,))
        for _ in range(100)
    ]
    lines = results.console_lines(
        failed_result(log, "pytest-unit"), terminal=False, failures=huge, root=tmp_path
    )
    body = [line for line in lines if line.startswith("     | ")]
    assert len("\n".join(body).encode()) <= results.FAILURE_BYTES


def test_console_neutralizes_workflow_commands_and_redacts_secrets(tmp_path: Path) -> None:
    log = tmp_path / "commands.log"
    log.write_bytes(
        b"ok\r::add-mask::secret\n\t::warning::fake\ntext ##[error]fake\n"
        b"ANTHROPIC_API_KEY=sk-ant-api03-1234567890abcdef1234567890\n"
    )
    lines = results.console_lines(failed_result(log), terminal=False, root=tmp_path)
    joined = "\n".join(lines)
    assert "sk-ant-api03" not in joined
    assert "[REDACTED]" in joined
    assert "##[" not in joined
    assert "text ## [error]fake" in joined
    assert not any(line.lstrip().startswith("::") for line in lines)
    diff_lines = [line for line in lines if line.startswith("     | ")]
    assert len(diff_lines) == 5


def test_ci_annotations_and_step_summary_redact_and_escape(tmp_path: Path) -> None:
    secret = "sk-ant-api03-1234567890abcdef1234567890"
    item = FailureItem(
        check_id="pytest-unit",
        target="tests/unit/test_x.py::test_a",
        file="tests/unit/test_x.py",
        line=17,
        message=f"AssertionError: bad token={secret}",
        diff=(f"assert got == '{secret}'", "```injected\nline2", "::add-mask::foo"),
        regression="REGRESSION vs main",
    )
    summary = tmp_path / "summary.md"
    buf = io.StringIO()
    results.emit_ci_outputs(
        {"elapsed_seconds": 2.3},
        [item],
        {"GITHUB_ACTIONS": "true", "GITHUB_STEP_SUMMARY": str(summary)},
        buf,
    )
    ann = buf.getvalue().strip()
    assert ann.startswith(
        "::error file=tests/unit/test_x.py,line=17,"
        "title=pytest-unit%3A tests/unit/test_x.py%3A%3Atest_a [REGRESSION vs main]::"
    )
    assert secret not in ann
    assert "\n" not in ann
    assert "[REDACTED]" in ann
    md = summary.read_text()
    assert secret not in md
    assert "| pytest-unit | `tests/unit/test_x.py:17` |" in md
    assert "REGRESSION vs main" in md
    assert "````text" in md
    assert ": :add-mask::foo" in md
    quiet = io.StringIO()
    results.emit_ci_outputs({"elapsed_seconds": 1.0}, [item], {}, quiet)
    results.emit_ci_outputs({"elapsed_seconds": 1.0}, [], {"GITHUB_ACTIONS": "true"}, quiet)
    assert quiet.getvalue() == ""


def test_parametrized_nodeid_redacts_secrets_and_neutralizes_commands(tmp_path: Path) -> None:
    secret = "sk-ant-api03-1234567890abcdef1234567890"
    item = FailureItem(
        check_id="pytest-unit",
        target=f"tests/unit/test_demo.py::test_tok[{secret}-##[error]forged,x\ny]",
        file="tests/unit/test_demo.py",
        line=21,
        message="AssertionError: failed",
        diff=("assert False",),
        regression="REGRESSION vs main",
    )
    log = write(tmp_path, "pytest-unit.log", "placeholder\n")
    console = "\n".join(
        results.console_lines(
            failed_result(log, "pytest-unit"), terminal=False, failures=[item], root=tmp_path
        )
    )
    summary = tmp_path / "summary.md"
    buf = io.StringIO()
    results.emit_ci_outputs(
        {"elapsed_seconds": 1.0},
        [item],
        {"GITHUB_ACTIONS": "true", "GITHUB_STEP_SUMMARY": str(summary)},
        buf,
    )
    ann = buf.getvalue().strip()
    md = summary.read_text()
    for surface in (console, ann, md):
        assert secret not in surface
        assert "[REDACTED]" in surface
    assert "##[" not in console and "##[" not in md
    assert diagnostics.escape_gha_property("a%b\r\nc:d,e") == "a%25b%0D%0Ac%3Ad%2Ce"
    assert diagnostics.escape_gha_data("a%b\r\nc") == "a%25b%0D%0Ac"
    assert "%2C" in ann and "\n" not in ann
    assert (
        "  fix: rerun with .venv/bin/python -m pytest -q tests/unit/test_demo.py::test_tok"
        in console
    )


def test_multiline_private_key_is_redacted_across_all_surfaces(tmp_path: Path) -> None:
    key_body = "TestOnly" * 8
    log = write(
        tmp_path,
        "pytest-unit.log",
        "=================================== FAILURES ===================================\n"
        "__________________________________ test_pem ____________________________________\n"
        "tests/unit/test_pem.py:9: in test_pem\n"
        "    assert got == 'ok'\n"
        "E   AssertionError: -----BEGIN PRIVATE KEY-----\n"
        f"E   {key_body}\n"
        "E   -----END PRIVATE KEY-----\n"
        "=========================== short test summary info ============================\n"
        "FAILED tests/unit/test_pem.py::test_pem - AssertionError\n",
    )
    items = diagnostics.parse_log("pytest-unit", log, 1, tmp_path)
    console = "\n".join(
        results.console_lines(
            failed_result(log, "pytest-unit"), terminal=False, failures=items, root=tmp_path
        )
    )
    summary = tmp_path / "pem-summary.md"
    buf = io.StringIO()
    results.emit_ci_outputs(
        {"elapsed_seconds": 1.0},
        items,
        {"GITHUB_ACTIONS": "true", "GITHUB_STEP_SUMMARY": str(summary)},
        buf,
    )
    for surface in (console, buf.getvalue(), summary.read_text()):
        assert key_body not in surface
        assert "[REDACTED]" in surface
    direct = FailureItem(
        "pytest-unit",
        "tests/unit/test_pem.py::test_pem",
        "tests/unit/test_pem.py",
        9,
        "AssertionError",
        ("-----BEGIN PRIVATE KEY-----", key_body, "-----END PRIVATE KEY-----"),
    )
    direct_out = "\n".join(
        results.console_lines(
            failed_result(log, "pytest-unit"), terminal=False, failures=[direct], root=tmp_path
        )
    )
    assert key_body not in direct_out and "[REDACTED]" in direct_out
