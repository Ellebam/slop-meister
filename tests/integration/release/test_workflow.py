"""The write token can publish only after every public check succeeds on main."""

from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[3]


def jobs() -> dict[str, str]:
    workflow = (ROOT / ".github/workflows/check.yml").read_text()
    chunks = re.split(r"^  ([a-z_]+):\n", workflow.split("jobs:\n", 1)[1], flags=re.MULTILINE)
    return dict(zip(chunks[1::2], chunks[2::2], strict=True))


def test_publisher_is_gated_and_has_the_only_write_token() -> None:
    blocks = jobs()
    assert "release" in blocks, "No automatic release after passing checks"
    release = blocks["release"]
    assert "needs: [lint, quality, required_tests, host]" in release
    # Branch protection requires the exact check name even when the matrix fails.
    required = blocks["required_tests"]
    assert "    name: tests\n" in required
    assert "    needs: tests\n" in required
    assert "    if: always()\n" in required
    assert 'run: test "${{ needs.tests.result }}" = success' in required
    assert "github.ref == 'refs/heads/main'" in release
    assert "github.event_name == 'push' || github.event_name == 'workflow_dispatch'" in release
    assert "contents: write" in release
    assert all(
        "contents: write" not in block for name, block in blocks.items() if name != "release"
    )
    assert "group: release-${{ github.repository }}" in release
    assert "cancel-in-progress: false" in release
    assert "ref: ${{ github.sha }}" in release
    assert "persist-credentials: false" in release
    assert "GH_TOKEN: ${{ github.token }}" in release
    assert "python .github/scripts/release.py" in release


def test_host_job_runs_all_synthetic_host_gates() -> None:
    blocks = jobs()
    assert "host" in blocks, "Release gates omit the optional host layer"
    host = blocks["host"]
    for command in ("host:lint", "host:syntax", "host:test", "host:ha:check"):
        assert f"run: task {command}" in host
    assert "uv sync --locked --group host" in host
    assert "node-version-file: host/.node-version" in host
    assert "npm --prefix host ci --ignore-scripts" in host
    assert "npx playwright install --with-deps chromium" in host
    assert "task check" not in host and "test:live" not in host


def test_hotfix_signs_after_smoke_and_runs_the_same_suite_after_signing() -> None:
    import yaml

    jobs = yaml.safe_load((ROOT / ".github/workflows/slop.yml").read_text())["jobs"]
    build = jobs["build"]
    steps = build["steps"]
    fast = next(step for step in steps if step.get("id") == "hotfix")
    assert "github.event.pull_request.head.repo.full_name == github.repository" in fast["if"]
    assert "github.repository == 'Ellebam/slop-meister'" in fast["if"]
    assert "github.base_ref == 'main'" in fast["if"]
    assert "startsWith(github.head_ref, 'hotfix/')" in fast["if"]
    assert 'bash .github/scripts/hotfix.sh "$BASE_COMMIT"' in fast["run"]
    smoke = next(step for step in steps if "slop 1.0.0" in step.get("run", ""))
    upload = next(step for step in steps if "upload-artifact" in step.get("uses", ""))
    assert steps.index(fast) < steps.index(smoke) < steps.index(upload)
    assert "if" not in smoke and "if" not in upload
    assert jobs["attest"]["needs"] == ["dependencies", "build"]
    assert "always()" not in jobs["attest"]["if"]
    follow = jobs["followup"]
    assert follow["needs"] == ["build", "attest"]
    assert follow["if"] == "needs.build.outputs.hotfix == 'success'"
    assert build["outputs"]["hotfix"] == "${{ steps.hotfix.outcome }}"
    commands = [s["run"] for s in steps if s.get("if") == "steps.hotfix.outcome == 'skipped'"]
    assert any("cargo test --locked --workspace" in command for command in commands)
    assert any("tests/local.py" in command for command in commands)
    for command in commands:
        assert command in [s.get("run") for s in follow["steps"] if "if" not in s]
