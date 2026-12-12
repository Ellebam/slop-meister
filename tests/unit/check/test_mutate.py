"""Unit tests for diff-line parsing, mutant selection, and reporting in mutate."""

from pathlib import Path

import pytest

from slopmeister.check import mutate
from slopmeister.errors import UsageError


def test_parse_diff_lines_extracts_slopmeister_python_hunks() -> None:
    diff = "\n".join(
        (
            "diff --git a/slopmeister/a.py b/slopmeister/a.py",
            "--- a/slopmeister/a.py",
            "+++ b/slopmeister/a.py",
            "@@ -1,0 +2,3 @@",
            "+x = 1",
            "@@ -10,2 +15 @@",
            "+y = 2",
            "diff --git a/tests/test_a.py b/tests/test_a.py",
            "+++ b/tests/test_a.py",
            "@@ -1 +1 @@",
            "+assert True",
        )
    )
    assert mutate.parse_diff_lines(diff) == {"slopmeister/a.py": {2, 3, 4, 15}}


def test_function_starts_maps_lines_including_decorators_and_x_modules() -> None:
    source = (
        "# header\n"
        "def alpha(x: int) -> int:\n"
        "    return x + 1\n\n"
        "class Box:\n"
        "    @staticmethod\n"
        "    def beta(y: int) -> int:\n"
        "        return y * 2\n\n"
        "    def untouched(self) -> int:\n"
        "        return 0\n"
    )
    starts = mutate.function_starts(source, "slopmeister/xdg.py", {3, 8})
    assert starts == {
        "slopmeister.xdg.x_alpha__mutmut_*": 2,
        "slopmeister.xdg.x\u01c1Box\u01c1beta__mutmut_*": 6,
    }


def test_mutated_lines_from_show_and_decorated_offsets() -> None:
    show = "\n".join(
        (
            "# slopmeister.xdg.x\u01c1Box\u01c1beta__mutmut_1: survived",
            "--- slopmeister/xdg.py",
            "+++ slopmeister/xdg.py",
            "@@ -1,3 +1,3 @@",
            " @staticmethod",
            " def beta(y: int) -> int:",
            "-    return y * 2",
            "+    return y / 2",
        )
    )
    assert mutate.mutated_lines_from_show(show) == {3}
    target = mutate.Target(
        "slopmeister/xdg.py",
        frozenset({8}),
        ("slopmeister.xdg.x\u01c1Box\u01c1beta__mutmut_*",),
        {"slopmeister.xdg.x\u01c1Box\u01c1beta": 6},
    )
    assert mutate.survivor_file_lines(
        "slopmeister.xdg.x\u01c1Box\u01c1beta__mutmut_1", show, target
    ) == {8}


def test_filter_survivors_maps_x_prefix_modules_and_fails_on_unmapped(
    tmp_path: Path, monkeypatch
) -> None:
    show = (
        "--- slopmeister/xdg.py\n+++ slopmeister/xdg.py\n"
        "@@ -1,2 +1,2 @@\n def a():\n-    return 1\n+    return 2\n"
    )
    monkeypatch.setattr(
        mutate, "_run_bounded", lambda *_a: mutate.RunOutcome(0, show, timed_out=False)
    )
    target = mutate.Target(
        "slopmeister/xdg.py",
        frozenset({2}),
        ("slopmeister.xdg.x_a__mutmut_*",),
        {"slopmeister.xdg.x_a": 1},
    )
    kept, errors = mutate._filter_survivors(
        "mutmut",
        tmp_path,
        ["slopmeister.xdg.x_a__mutmut_1", "slopmeister.unknown.x_b__mutmut_1"],
        [target],
        deadline=9e9,
    )
    assert len(kept) == 1 and kept[0][:3] == (
        "slopmeister.xdg.x_a__mutmut_1",
        "slopmeister/xdg.py",
        2,
    )
    assert errors == ["slopmeister.unknown.x_b__mutmut_1: cannot map survivor to target module"]


def test_parse_results_groups_only_selected_patterns() -> None:
    output = "\n".join(
        (
            "    slopmeister.demo.x_alpha__mutmut_1: killed",
            "    slopmeister.demo.x_alpha__mutmut_2: survived",
            "    slopmeister.demo.x_alpha__mutmut_3: timeout",
            "    slopmeister.demo.x_other__mutmut_1: survived",
        )
    )
    groups = mutate.parse_results(output, ["slopmeister.demo.x_alpha__mutmut_*"])
    assert groups == {
        "killed": ["slopmeister.demo.x_alpha__mutmut_1"],
        "survived": ["slopmeister.demo.x_alpha__mutmut_2"],
        "unrun": ["slopmeister.demo.x_alpha__mutmut_3: timeout"],
    }


def test_report_fails_closed_on_survivors_errors_nonzero_run_or_timeout(capsys) -> None:
    target = mutate.Target(
        "slopmeister/demo.py", frozenset({2}), ("slopmeister.demo.x_a__mutmut_*",)
    )
    rc = mutate._report(
        [target],
        {"killed": ["m1"], "survived": ["m2"], "unrun": []},
        [("m2", "slopmeister/demo.py", 2, "- a + b\n+ a - b")],
        mutate.RunOutcome(0, "", timed_out=False),
    )
    out = capsys.readouterr().out
    assert rc == 1 and "SURVIVED m2 at slopmeister/demo.py:2" in out and "strengthen a test" in out

    rc_nonzero = mutate._report(
        [target],
        {"killed": ["m1"], "survived": [], "unrun": []},
        [],
        mutate.RunOutcome(1, "mutmut crashed", timed_out=False),
    )
    assert rc_nonzero == 1 and "mutmut crashed" in capsys.readouterr().out

    rc_err = mutate._report(
        [target],
        {"killed": ["m1"], "survived": [], "unrun": []},
        [],
        mutate.RunOutcome(0, "", timed_out=False),
        errors=["mutmut results exited 2"],
    )
    assert rc_err == 1 and "ERROR mutmut results exited 2" in capsys.readouterr().out


def test_filter_survivors_uses_meta_source_span_over_show_offset(
    tmp_path: Path, monkeypatch
) -> None:
    meta = tmp_path / "mutants" / "slopmeister" / "calc.py.meta"
    meta.parent.mkdir(parents=True)
    meta.write_text('{"source_span_by_key": {"slopmeister.calc.x_add__mutmut_1": [6, 11, 6, 16]}}')
    show = (
        "--- slopmeister/calc.py\n+++ slopmeister/calc.py\n"
        "@@ -1,3 +1,3 @@\n # comment above def\n"
        " def add(a, b):\n-    return a + b\n+    return a - b\n"
    )
    monkeypatch.setattr(
        mutate, "_run_bounded", lambda *_a: mutate.RunOutcome(0, show, timed_out=False)
    )
    target = mutate.Target(
        "slopmeister/calc.py",
        frozenset({6}),
        ("slopmeister.calc.x_add__mutmut_*",),
        {"slopmeister.calc.x_add": 5},
    )
    kept, errors = mutate._filter_survivors(
        "mutmut", tmp_path, ["slopmeister.calc.x_add__mutmut_1"], [target], deadline=9e9
    )
    assert errors == []
    assert len(kept) == 1 and kept[0][:3] == (
        "slopmeister.calc.x_add__mutmut_1",
        "slopmeister/calc.py",
        6,
    )


def test_run_mutate_fails_when_zero_mutants_match_or_results_fail(
    tmp_path: Path, monkeypatch, capsys
) -> None:
    fake_bin = tmp_path / "mutmut"
    fake_bin.write_text("")
    target = mutate.Target(
        "slopmeister/demo.py", frozenset({2}), ("slopmeister.demo.x_a__mutmut_*",)
    )
    monkeypatch.setattr(mutate, "_copy_workspace", lambda *_a: None)
    monkeypatch.setattr(mutate, "_append_mutmut_config", lambda *_a: None)
    monkeypatch.setattr(
        mutate,
        "_run_bounded",
        lambda cmd, *_a: mutate.RunOutcome(0, "", timed_out=False),
    )
    rc_zero = mutate.run_mutate(tmp_path, [target], ["tests/unit"], mutmut_bin=fake_bin)
    assert rc_zero == 1 and "ERROR no mutants matched target patterns" in capsys.readouterr().out

    monkeypatch.setattr(
        mutate,
        "_run_bounded",
        lambda cmd, *_a: mutate.RunOutcome(2 if cmd[1] == "results" else 0, "", timed_out=False),
    )
    rc_res = mutate.run_mutate(tmp_path, [target], ["tests/unit"], mutmut_bin=fake_bin)
    assert rc_res == 1 and "ERROR mutmut results exited 2" in capsys.readouterr().out


def test_main_file_flag_exercises_explicit_lines_and_missing_file(
    tmp_path: Path, monkeypatch
) -> None:
    src = tmp_path / "slopmeister" / "demo.py"
    src.parent.mkdir(parents=True)
    src.write_text("def add(a: int, b: int) -> int:\n    return a + b\n")
    seen: list[list[mutate.Target]] = []

    def fake_run(_root: Path, targets: list[mutate.Target], *_a, **_kw) -> int:
        seen.append(list(targets))
        return 0

    monkeypatch.setattr(mutate, "run_mutate", fake_run)
    rc = mutate.main(["--root", str(tmp_path), "--file", "slopmeister/demo.py"])
    assert rc == 0 and len(seen) == 1 and len(seen[0]) == 1
    assert seen[0][0].path == "slopmeister/demo.py"
    assert seen[0][0].lines == frozenset({1, 2})

    with pytest.raises(UsageError, match="missing file slopmeister/missing.py"):
        mutate.main(["--root", str(tmp_path), "--file", "slopmeister/missing.py"])
