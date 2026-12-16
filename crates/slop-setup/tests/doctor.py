"""Compare the two doctors on one synthetic workstation with fake clients."""

from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import patch

from tests.support.workstation import healthy, results


def compare(binary: Path, folder: Path) -> None:
    platform = sys.platform
    home, tools = healthy(folder, platform)
    env = {
        "HOME": str(home),
        "PATH": f"{tools}:/usr/bin:/bin",
        "PLOT_SESSION_ORCA": str(tools / "orca"),
        "LANG": "C",
    }
    with patch.dict("os.environ", env, clear=True):
        expected = results(home, tools, platform)

    def slop(*args: str) -> str:
        return subprocess.run(
            [binary, *args], env=env, text=True, capture_output=True, check=True, timeout=60
        ).stdout

    # Compare each installation against its own declarations, including the new bot links.
    for path in (
        ".codex/config.toml",
        ".claude/settings.json",
        ".codex/rules/permissions.rules",
        ".gemini/antigravity-cli/settings.json",
    ):
        slop("install", "--reset", path)
    slop("install")
    assert slop("install", "--diff").strip() == "no changes"
    report = slop("doctor")
    for name, result in expected.items():
        rows = [line for line in report.splitlines() if line.startswith(f"{name}: ")]
        assert len(rows) == 1, name
        actual = rows[0].removeprefix(f"{name}: ").split(",")[0]
        assert actual == result["status"], (name, actual, result["status"])
    print(f"{platform} matched {len(expected)} doctor rows")
    signing(binary, folder, home, env)


def signing(binary, folder, home, env):
    repo = folder / "conditional"
    subprocess.run(["git", "init", "-q", repo], check=True, env=env)
    (home / ".gitconfig").write_text(f'[includeIf "gitdir:{repo}/"]\n path = identity\n')
    signer = folder / "fixture"
    subprocess.run(
        ["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", signer], env=env, check=True
    )
    identity = home / "identity"
    identity.write_text(
        f"[user]\n name = Sample\n email = test@example.invalid\n signingkey = {signer}.pub\n"
        "[gpg]\n format = ssh\n[commit]\n gpgsign = true\n"
    )
    saved = identity.read_bytes()

    def check_at(path):
        result = subprocess.run(
            [binary, "doctor"],
            cwd=path,
            env=env,
            text=True,
            capture_output=True,
            check=True,
            timeout=60,
        )
        assert "test@example.invalid" not in result.stdout and str(signer) not in result.stdout
        return result.stdout

    report = check_at(repo)
    assert "git:identity: ok" in report and "git:signing: ok" in report
    subprocess.run(
        ["git", "commit", "--allow-empty", "-qm", "Check signer"], cwd=repo, env=env, check=True
    )
    linked = folder / "linked"
    subprocess.run(
        ["git", "worktree", "add", "-q", "--detach", linked], cwd=repo, env=env, check=True
    )
    assert "git:signing: ok" in check_at(linked)
    signer.rename(folder / "retired")
    assert "git:signing: problem" in check_at(linked)
    assert identity.read_bytes() == saved
    other = folder / "unmatched"
    subprocess.run(["git", "init", "-q", other], check=True, env=env)
    report = check_at(other)
    assert "git:identity: problem" in report and "git:signing: ok, optional" in report
    print("conditional identity, SSH signer, linked worktree and missing signer passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as scratch:
        compare(Path(sys.argv[1]).resolve(), Path(scratch).resolve())
