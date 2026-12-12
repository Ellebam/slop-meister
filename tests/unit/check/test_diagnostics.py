"""Structured diagnostics parse every catalogue check format cleanly."""

from pathlib import Path

from slopmeister.check import diagnostics, jobs
from tests.support.trees import write


def test_parse_pytest_short_extracts_file_line_nodeid_and_diff(tmp_path: Path) -> None:
    log = write(
        tmp_path,
        "pytest-unit.log",
        "=================================== FAILURES ===================================\n"
        "__________________________________ test_calc ___________________________________\n"
        "tests/unit/test_calc.py:12: in test_calc\n"
        "    assert actual == expected\n"
        "E   AssertionError: assert {'a': 1} == {'a': 2}\n"
        "E     Differing items:\n"
        "E     {'a': 1} != {'a': 2}\n"
        "=========================== short test summary info ============================\n"
        "FAILED tests/unit/test_calc.py::test_calc - AssertionError: assert ...\n"
        "1 failed in 0.10s\n",
    )
    items = diagnostics.parse_log("pytest-unit", log, 1, tmp_path)
    assert len(items) == 1
    item = items[0]
    assert item.file == "tests/unit/test_calc.py"
    assert item.line == 12
    assert item.target == "tests/unit/test_calc.py::test_calc"
    assert "AssertionError" in item.message
    assert any("{'a': 1} != {'a': 2}" in line for line in item.diff)


def test_parse_pytest_ci_rpfE_ignores_trailing_passed_lines(tmp_path: Path) -> None:
    passed = "".join(f"PASSED tests/integration/test_ok.py::test_{i}\n" for i in range(250))
    summary_fail = (
        "FAILED tests/integration/render/test_merge_gate.py::test_merge_refusal[bash]"
        " - AssertionError\n"
    )
    log = write(
        tmp_path,
        "pytest-integration.log",
        "=================================== FAILURES ===================================\n"
        "__________________________ test_merge_refusal[bash] ____________________________\n"
        "tests/integration/render/test_merge_gate.py:88: in test_merge_refusal\n"
        "    assert 'MERGE REFUSED' in stderr\n"
        "E   AssertionError: assert 'MERGE REFUSED' in 'ok'\n"
        "=========================== short test summary info ============================\n"
        + passed
        + summary_fail
        + "1 failed, 250 passed in 12.0s\n",
    )
    items = diagnostics.parse_log("pytest-integration", log, 1, tmp_path)
    assert len(items) == 1
    assert items[0].file == "tests/integration/render/test_merge_gate.py"
    assert items[0].line == 88
    assert (
        items[0].target == "tests/integration/render/test_merge_gate.py::test_merge_refusal[bash]"
    )
    assert "MERGE REFUSED" in items[0].message


def test_parse_pytest_deduplicates_burst_setup_errors(tmp_path: Path) -> None:
    blocks = "".join(
        f"____ ERROR at setup of test_case_{i} ____\n"
        "tests/integration/helpers.py:116: in install\n"
        "    assert rc == 0\n"
        "E   AssertionError: [Errno 122] Disk quota exceeded\n"
        for i in range(20)
    )
    log = write(
        tmp_path,
        "pytest-integration.log",
        "==================================== ERRORS ====================================\n"
        + blocks
        + "20 errors in 5.0s\n",
    )
    items = diagnostics.parse_log("pytest-integration", log, 1, tmp_path)
    assert len(items) == 1
    assert items[0].file == "tests/integration/helpers.py"
    assert items[0].line == 116
    assert items[0].similar == 19
    assert "Disk quota exceeded" in items[0].message


def test_parse_pytest_collection_error(tmp_path: Path) -> None:
    log = write(
        tmp_path,
        "pytest-unit.log",
        "ERROR collecting tests/unit/test_broken.py\n"
        "ImportError while importing test module\n"
        "ModuleNotFoundError: No module named 'missing_pkg'\n",
    )
    items = diagnostics.parse_log("pytest-unit", log, 2, tmp_path)
    assert len(items) == 1
    assert items[0].file == "tests/unit/test_broken.py"
    assert "No module named 'missing_pkg'" in items[0].message


def test_parse_static_check_formats(tmp_path: Path) -> None:
    ruff_log = write(
        tmp_path, "ruff.log", "slopmeister/a.py:4:8: F401 [*] `os` imported but unused\n"
    )
    ruff = diagnostics.parse_log("ruff", ruff_log, 1, tmp_path)
    assert ruff[0].file == "slopmeister/a.py" and ruff[0].line == 4 and ruff[0].target == "F401"

    ty_log = write(
        tmp_path,
        "typecheck.log",
        "slopmeister/b.py:9:12: error[invalid-return-type] expected int\n",
    )
    ty = diagnostics.parse_log("typecheck", ty_log, 1, tmp_path)
    assert ty[0].file == "slopmeister/b.py" and ty[0].line == 9
    assert ty[0].target == "invalid-return-type"

    sc_log = write(
        tmp_path,
        "shellcheck.log",
        "plots/home/bin/op:21:5: warning: Quote this to prevent word splitting. [SC2086]\n",
    )
    sc = diagnostics.parse_log("shellcheck", sc_log, 1, tmp_path)
    assert sc[0].file == "plots/home/bin/op" and sc[0].line == 21 and sc[0].target == "SC2086"

    mut_log = write(
        tmp_path,
        "mutate.log",
        "mutate: 1 file(s), killed=2, survived_on_changed_lines=1, unrun=0\n"
        "SURVIVED slopmeister.a.x_f__mutmut_1 at slopmeister/a.py:14\n"
        "-    return a + 1\n"
        "+    return a - 1\n",
    )
    mut = diagnostics.parse_log("mutate", mut_log, 1, tmp_path)
    assert mut[0].file == "slopmeister/a.py" and mut[0].line == 14
    assert any("-    return a + 1" in line for line in mut[0].diff)


def test_parse_infra_and_path_traversal_rejection(tmp_path: Path) -> None:
    timeout_log = write(tmp_path, "pytest-unit.log", "last active test\nCheck exceeded timeout\n")
    timed = diagnostics.parse_log("pytest-unit", timeout_log, jobs.EXIT_TIMEOUT, tmp_path)
    assert timed[0].target == "timeout"
    mut_cleanup = write(
        tmp_path,
        "mutate.log",
        "SURVIVED slopmeister.check.diagnostics.x_f__mutmut_1"
        " at slopmeister/check/diagnostics.py:121\n"
        '-    if "cleanup failed:" in ln:\n'
        '+    if "XXcleanup failed:XX" in ln:\n',
    )
    mut_items = diagnostics.parse_log("mutate", mut_cleanup, 1, tmp_path)
    assert mut_items[0].target == "slopmeister.check.diagnostics.x_f__mutmut_1"
    assert diagnostics.normalize_path("../../etc/passwd", tmp_path) is None
    assert diagnostics.normalize_path("/etc/passwd", tmp_path) is None
    assert (
        diagnostics.normalize_path(str(tmp_path / "slopmeister/x.py"), tmp_path)
        == "slopmeister/x.py"
    )
