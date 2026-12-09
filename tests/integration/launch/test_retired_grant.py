"""The retired Night mode plot key refuses a launch, so no plot reads as still granting it."""

from tests.integration.launch.helpers import declare, launch, machine, target


def test_retired_night_mode_key_refuses_the_launch(tmp_path):
    """Bug: a plot that still sets night_mode launches as if the key still controlled a grant."""
    world = machine(tmp_path)
    plots = declare(tmp_path / "plots-declared", "example-app", "committed", commit="allow")
    declaration = plots / "example-app/plot.toml"
    retired = 'tasks = "manual"\nnight_mode = "off"\n'
    declaration.write_text(declaration.read_text().replace('tasks = "manual"\n', retired))
    result = launch(
        world, str(target(tmp_path / "repo")), "example-app", "example-app-worker", ok=False,
        PLOT_DECLARATIONS=str(plots),
    )  # fmt: skip
    assert "target.night_mode: retired" in result.stderr
