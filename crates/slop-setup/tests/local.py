"""Time a real incremental edit and rollback in an isolated installation."""

from hashlib import sha256
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from time import monotonic

VERSION = "slop 1.0.0"


def setup(binary: Path, folder: Path):
    home = folder / "home"
    root = home / ".local/share/slop"
    original = sha256(binary.read_bytes()).hexdigest()
    prior = root / "releases" / original / "slop"
    prior.parent.mkdir(parents=True)
    shutil.copyfile(binary, prior)
    prior.chmod(0o755)
    current = root / "current"
    previous = root / "previous"
    current.symlink_to(prior.parent.relative_to(root))
    slop = home / ".local/bin/slop"
    slop.parent.mkdir(parents=True)
    slop.symlink_to("../share/slop/current/slop")
    return slop, prior, previous / "slop"


def command(slop: Path, folder: Path):
    home = folder / "home"
    env = dict(os.environ, HOME=str(home), CARGO_PROFILE_DEV_DEBUG="0")
    env.setdefault("CARGO_HOME", str(Path.home() / ".cargo"))
    env.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))
    env.pop("CARGO_TARGET_DIR", None)

    def run(*args, error=None):
        result = subprocess.run(
            [slop, *args], env=env, cwd=folder, capture_output=True, timeout=150, text=True
        )
        assert result.returncode == int(error is not None), (args, result.stderr)
        if error is not None:
            assert error in result.stderr, result.stderr
        return result.stdout.strip()

    return run, env


def edit(checkout: Path, env: dict):
    checkout.mkdir()
    for name in ("crates", "xtask", "assets", "src", "plots"):
        shutil.copytree(name, checkout / name, symlinks=True)
    for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
        shutil.copyfile(name, checkout / name)
    for name in ("slopmeister/session/service_actions/openssl.cnf", "host/dil/bloom.js.gz"):
        (checkout / name).parent.mkdir(parents=True)
        shutil.copyfile(name, checkout / name)
    subprocess.run(
        ["cargo", "build", "--locked", "-p", "slop", "--bin", "slop"],
        cwd=checkout,
        env=env,
        check=True,
        timeout=300,
    )
    source = checkout / "crates/slop/src/main.rs"
    text = source.read_text()
    marker = '.version(env!("CARGO_PKG_VERSION"))'
    assert text.count(marker) == 1
    source.write_text(text.replace(marker, '.version("1.0.0-local")'))


def drill(binary: Path, folder: Path) -> None:
    slop, prior, previous = setup(binary, folder)
    run, env = command(slop, folder)
    checkout = folder / "local source"
    assert run("--version") == VERSION
    run("update", "--rollback", error="no previous release")
    run("update", "--local", checkout, "--rollback", error="select one")
    run("update", "--local", folder, error="expected a local slop checkout")
    assert slop.resolve() == prior and not previous.parent.is_symlink()
    edit(checkout, env)
    started = monotonic()
    run("update", "--local", checkout)
    assert run("--version") == "slop 1.0.0-local"
    build = monotonic() - started
    local = slop.resolve()
    assert local != prior and previous.resolve() == prior
    assert local.parent.name == sha256(local.read_bytes()).hexdigest()
    preserve(run, checkout, slop, previous)
    rollback = restore(run)
    assert slop.resolve() == prior and previous.resolve() == local
    assert local.parent.name == sha256(local.read_bytes()).hexdigest()
    print(f"{sys.platform} incremental build and use {build:.2f}s, rollback {rollback:.2f}s")
    assert build < 120 and rollback < 60


def preserve(run, checkout, slop, previous):
    local = slop.resolve()
    prior = previous.resolve()
    source = checkout / "crates/slop/src/main.rs"
    assert prior.parent.name == sha256(prior.read_bytes()).hexdigest()
    source.write_text('compile_error!("fixture");\n')
    run("update", "--local", checkout, error="local build failed")
    assert slop.resolve() == local and previous.resolve() == prior
    saved = prior.read_bytes()
    prior.write_bytes(b"damaged")
    run("update", "--rollback", error="invalid release link")
    assert slop.resolve() == local and previous.resolve() == prior
    prior.write_bytes(saved)
    assert prior.parent.name == sha256(prior.read_bytes()).hexdigest()


def restore(run):
    started = monotonic()
    run("update", "--rollback")
    assert run("--version") == VERSION
    return monotonic() - started


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as scratch:
        drill(Path(sys.argv[1]).resolve(), Path(scratch).resolve())
