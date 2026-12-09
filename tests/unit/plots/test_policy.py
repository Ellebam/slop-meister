"""Plot policy validation cannot infer permissions or provenance."""

from copy import deepcopy

import pytest

from slopmeister.plots import validate
from tests.unit.plots.cases import PATH, VALID, change


@pytest.mark.parametrize(
    "actions", ["jira-assigned", ["*"], ["../other"], [1], ["jira-assigned", "jira-assigned"]]
)
def test_service_actions_cannot_enable_wildcards_duplicates_or_paths(actions):
    with pytest.raises(ValueError, match="service_actions"):
        validate(change("target.service_actions", actions), PATH)


@pytest.mark.parametrize("actions", [[], ["jira-assigned"]])
def test_service_actions_require_an_explicit_unique_declaration(actions):
    result = validate(change("target.service_actions", actions), PATH)
    assert result["target"]["service_actions"] == actions


def test_light_tier_is_on_or_absent():
    """Bug: a typo such as off or yes reads as an allowance for the light model tier, or a plot
    that still names the former key loses its tier without a word."""
    assert validate(change("target.light_tier", "on"), PATH)["target"]["light_tier"] == "on"
    for bad in ("off", "yes", True):
        with pytest.raises(ValueError, match=r"target\.light_tier"):
            validate(change("target.light_tier", bad), PATH)
    with pytest.raises(ValueError, match=r"target\.cheap_tier: renamed, use target\.light_tier"):
        validate(change("target.cheap_tier", "on"), PATH)


@pytest.mark.parametrize(
    "key",
    ["plot", "plot.base", "target.tasks", "target.repository.commit", "slots"],
)
def test_missing_required_field_never_infers_policy(key):
    with pytest.raises(ValueError, match=key.replace(".", r"\.")) as error:
        validate(change(key, None, remove=True), PATH)
    assert str(PATH) in str(error.value)


@pytest.mark.parametrize(
    "key,bad",
    [
        ("plot", None),
        ("target", True),
        ("target.repository", 1),
        ("slots", "text"),
        ("slots.ports", []),
        ("plot", [{"commit": "allow"}]),
    ],
)
def test_wrong_table_shape_cannot_bypass_required_checks(key, bad):
    with pytest.raises(ValueError, match=key.replace(".", r"\.")):
        validate(change(key, bad), PATH)


@pytest.mark.parametrize("key", ["", "plot", "target", "target.repository", "slots"])
def test_unknown_keys_are_rejected_at_every_depth(key):
    data = deepcopy(VALID)
    parent = data
    for part in key.split(".") if key else []:
        parent = parent[part]
    parent["typo"] = True
    with pytest.raises(ValueError, match="typo"):
        validate(data, PATH)


@pytest.mark.parametrize(
    "key,values",
    [
        ("plot.base", ["", "../code", "Code", "code\n", "cоde", False, [], 1]),
        ("target.tasks", ["githb", "GitHub", "github ", "github\n", "", True, [], 1]),
        ("target.repository.commit", ["yes", "ALLOW", "allow\n", "", True, [], 1]),
    ],
)
def test_invalid_scalar_cannot_select_a_policy_or_inject_output(key, values):
    for value in values:
        with pytest.raises(ValueError, match=key.replace(".", r"\.")):
            validate(change(key, value), PATH)


@pytest.mark.parametrize(
    "seed,base,permission,tasks",
    [
        (None, "code", "allow", "github"),
        (None, "inject", "deny", "vault"),
        (False, "inject", "allow", "manual"),
        (False, "freeform", "deny", "github"),
        (True, "freeform", "allow", "vault"),
        (True, "code", "deny", "manual"),
    ],
)
def test_provenance_cannot_choose_template_permission_or_tasks(seed, base, permission, tasks):
    """Bug: freeform workers could not use a repository worktree."""
    data = deepcopy(VALID)
    data["plot"]["base"] = base
    if seed is not None:
        data["plot"]["seed"] = seed
    data["target"].update(tasks=tasks, repository={"commit": permission})
    expected = deepcopy(data)
    assert validate(data, PATH) == expected


def test_repository_default_path_is_explicit_and_safe():
    """Bug: a repo-capable area plot could not declare its local default worktree source."""
    data = change("target.repository.default", "~/projects/example-notes")
    assert validate(data, PATH) == data
    for bad in (
        "",
        "dev",
        "../dev",
        "~/../dev",
        "/tmp/../dev",
        "~/dev\nother",
        "~/dev\u2028other",
        "~/dev\u2029other",
        True,
    ):
        with pytest.raises(ValueError, match="target.repository.default"):
            validate(change("target.repository.default", bad), PATH)


@pytest.mark.parametrize("seed", [None, 0, 1, "true", [], {}])
def test_seed_history_is_a_boolean_not_a_runtime_selector(seed):
    with pytest.raises(ValueError, match="plot.seed"):
        validate(change("plot.seed", seed), PATH)


@pytest.mark.parametrize("seed", [False, True])
def test_directory_provenance_does_not_create_repository_permission(seed):
    data = {
        "plot": {"base": "freeform", "seed": seed},
        "target": {"tasks": "vault"},
    }
    assert validate(data, PATH) == data


def test_template_and_directory_lane_do_not_gain_repository_permission():
    assert validate({"plot": {"base": "code", "open-points": ["target"]}}, PATH)
    data = {"plot": {"base": "freeform"}, "target": {"tasks": "vault"}}
    assert validate(data, PATH)
    for key, value in [("commit", "allow"), ("slots", {"none": True})]:
        bad = deepcopy(data)
        bad[key] = value
        with pytest.raises(ValueError, match=key):
            validate(bad, PATH)
    data["plot"]["open-points"] = ["target"]
    with pytest.raises(ValueError, match="open-points"):
        validate(data, PATH)


@pytest.mark.parametrize(
    "points", [[], "target", [1], [""], ["target", "target"], ["a b"], ["Target"], ["a\n"]]
)
def test_invalid_open_points_cannot_hide_incomplete_composition(points):
    with pytest.raises(ValueError, match="open-points"):
        validate({"plot": {"base": "code", "open-points": points}}, PATH)


@pytest.mark.parametrize("permission", ["allow", "deny"])
def test_shipping_is_explicit_and_independent_of_commit(permission):
    data = change("target.repository.shipping", permission)
    assert validate(data, PATH)["target"]["repository"]["shipping"] == permission
    data["target"]["repository"]["commit"] = "deny"
    assert validate(data, PATH)["target"]["repository"]["shipping"] == permission
    assert "shipping" not in validate(deepcopy(VALID), PATH)["target"]["repository"]


@pytest.mark.parametrize("value", [True, None, "", "ALLOW", "allow\n", []])
def test_invalid_shipping_permission_never_grants_remote_authority(value):
    with pytest.raises(ValueError, match="target.repository.shipping"):
        validate(change("target.repository.shipping", value), PATH)


@pytest.mark.parametrize("value", ["proof", "live", "by-risk", "operator"])
def test_hypergrowth_acceptance_takes_each_declared_value(value):
    data = {**deepcopy(VALID), "hypergrowth": {"acceptance": value}}
    assert validate(data, PATH)["hypergrowth"]["acceptance"] == value


@pytest.mark.parametrize(
    ("table", "key"),
    [
        ({"acceptance": "fast"}, "hypergrowth.acceptance"),
        ({"acceptance": ""}, "hypergrowth.acceptance"),
        ({"acceptance": True}, "hypergrowth.acceptance"),
        ({}, "hypergrowth.acceptance"),
        ({"acceptance": "proof", "merge": "auto"}, "hypergrowth.merge"),
        ("proof", "hypergrowth"),
    ],
)
def test_invalid_hypergrowth_acceptance_never_launches_on_a_default(table, key):
    """Bug: a typo such as fast silently falls back to a value the operator did not choose."""
    with pytest.raises(ValueError, match=key.replace(".", r"\.") + ": "):
        validate({**deepcopy(VALID), "hypergrowth": table}, PATH)


def test_hypergrowth_on_a_plot_without_target_refuses():
    """Bug: a middle plot's acceptance never reaches the plots built on it, so they launch on the
    proof baseline while the declaration looks valid."""
    data = {"plot": {"base": "freeform"}, "hypergrowth": {"acceptance": "operator"}}
    with pytest.raises(ValueError, match=r"hypergrowth: requires target"):
        validate(data, PATH)


SIMULATOR = {"ios-simulator": {"command": "npx", "args": ["-y", "ios-simulator-mcp@2.1.0"]}}


def test_plot_tool_server_is_declared_whole():
    result = validate(change("target.mcp_servers", SIMULATOR), PATH)
    assert result["target"]["mcp_servers"] == SIMULATOR


@pytest.mark.parametrize(
    "servers",
    [
        [],
        {"Bad.Name": {"command": "npx", "args": []}},
        {"sim": {"command": "npx"}},
        {"sim": {"command": "", "args": []}},
        {"sim": {"command": "npx", "args": [1]}},
        {"sim": {"command": "npx", "args": ["a\nb"]}},
        {"sim": {"command": "npx", "args": [], "env": {}}},
    ],
)
def test_plot_tool_server_cannot_be_partial_unsafe_or_extended(servers):
    with pytest.raises(ValueError, match="target.mcp_servers"):
        validate(change("target.mcp_servers", servers), PATH)


def test_plot_tool_server_cannot_join_a_native_writer():
    """The writer gate accepts only writer pins on the Codex client, so a plot server beside a
    writer would refuse every write."""
    data = change("target.mcp_servers", SIMULATOR)
    data["target"]["service_actions"] = ["jira-write"]
    with pytest.raises(ValueError, match="target.mcp_servers: cannot join a write action"):
        validate(data, PATH)


@pytest.mark.parametrize("delivery", ["inject", "seed", "committed"])
def test_retired_delivery_field_cannot_restore_an_old_path(delivery):
    with pytest.raises(ValueError, match="target.repository.delivery"):
        validate(change("target.repository.delivery", delivery), PATH)


def test_retired_colour_field_is_refused():
    """Bug: a declaration kept a tab colour nothing reads, and the schema drifted silently."""
    with pytest.raises(ValueError, match="colour"):
        validate(change("target.colour", "#E85D75"), PATH)
