"""Resolve session secrets and project approved item metadata without exposing values.

A marked session also refuses a command its deny list refuses when it follows `op run` or a
route word.
"""

import json
import os
from pathlib import Path
import shlex
import sys

from slopmeister.session import memory_guard, secret_approval, secret_metadata, secret_tier
from slopmeister.session.secret_env import (
    NO_MASKING,
    cli_environment,
    command_environment,
    environment,
    parse,
    validate_names,
)

MARK = "SLOPMEISTER_SECRET_BROKER"
# The operator's word for this process tree, set by `op tier-two --` or `op desktop --`.
ROUTE = "SLOPMEISTER_OP_ROUTE"
TIER_TWO, DESKTOP = "tier-two", "desktop"
# Set for the command of an `op run`, where a route word could ride the allowed `op run` prefix.
INSIDE = "SLOPMEISTER_OP_RUN"
# The client rules the launcher writes into every workspace, for each tool.
RULES = ".claude/access-settings.json"
TOKEN = "OP_SERVICE_ACCOUNT_TOKEN"
# The real op obeys these: one prints values, two replace the chosen token's account.
OVERRIDES = ("OP_RUN_NO_MASKING", "OP_CONNECT_HOST", "OP_CONNECT_TOKEN")
# What this program decides. A request cannot bring its own.
RESERVED = (TOKEN, *OVERRIDES, ROUTE, INSIDE, secret_approval.WORKSPACE, secret_approval.PHONE)
# Disclosure commands, matched on the words of the line so flags cannot hide them.
REFUSED_WORDS = {"read", "inject"}
REFUSED_PAIRS = (("item", "get"), ("item", "share"), ("document", "get"))
# op also takes both groups in the plural, a refusal must not depend on the spelling.
GROUPS = {"items": "item", "documents": "document"}
REFUSAL = "is refused for agents; use op run, which puts the values into the command only"
ORDER_DESKTOP = "Only the operator can order the desktop route, op desktop -- <command>."
MISSING = "op: the 1Password CLI is not installed on this machine"


class Refusal(Exception):
    """This request releases nothing, the message says why and what the operator can order."""


def real_op() -> Path | None:
    """The real `op` next on PATH, never this program's own launcher."""
    own = Path(sys.argv[0]).resolve()
    for entry in os.environ.get("PATH", "").split(os.pathsep):
        candidate = Path(entry or ".") / "op"
        if candidate.resolve() != own and os.access(candidate, os.X_OK) and candidate.is_file():
            return candidate
    return None


def execute(argv: list[str], env: dict[str, str] | None = None) -> int:
    """Replace this process with the real `op` and the given line."""
    binary = real_op()
    if binary is None:
        print(MISSING, file=sys.stderr)
        return 127
    try:
        env = dict(os.environ if env is None else env)
        if os.environ.get(MARK) == "1":
            argv = command_environment(argv, env, TOKEN)
            env = cli_environment(env)
        os.execve(binary, [str(binary), *argv], env)
    except ValueError as error:
        print(f"op: {error}", file=sys.stderr)
        return 2


def normalized(token: str = "") -> dict[str, str]:
    """This environment for the real `op`: the given token or none, and no override of it."""
    env = {name: value for name, value in os.environ.items() if name not in (TOKEN, *OVERRIDES)}
    if token:
        env[TOKEN] = token
    return env


def approved(asked: dict) -> None:
    """Return once the operator approved this request in Home Assistant, else raise Refusal."""
    if os.environ.get(ROUTE) != TIER_TWO:
        raise Refusal(
            "a tier-two secret needs Home Assistant approval. "
            'Run the command as op tier-two --reason "<one line>" -- <command>.'
        )
    try:
        body = secret_approval.question(asked | secret_approval.origin())
        settings = secret_approval.route()
    except ValueError as error:
        raise Refusal(str(error)) from None
    try:
        secret_approval.ask(settings, body)
        print(
            f"op: request {body['id']} waits for Home Assistant approval",
            file=sys.stderr,
            flush=True,
        )
        state = secret_approval.decision(settings, body["id"])
    except secret_approval.Unreachable as error:
        raise Refusal(
            f"Home Assistant did not take the question, {error}. {ORDER_DESKTOP}"
        ) from None
    if state != "approved":
        raise Refusal(f"request {body['id']} {state}")


def token_for(asked: dict) -> str:
    """The token of the request's tier, after the approval a tier-two request needs."""
    try:
        tier = secret_tier.tier(asked["env"])
        if tier == secret_tier.TIER_TWO:
            approved(asked)
        return secret_tier.token(tier)
    except ValueError as error:
        raise Refusal(f"{error}. {ORDER_DESKTOP}") from None


def guard(command: list[str], name: str) -> None:
    """Raise for a command the session's deny list refuses, which the allowed op prefix hides."""
    workspace = os.environ.get(secret_approval.WORKSPACE)
    if not workspace:
        return
    path = Path(workspace) / RULES
    try:
        rules = json.loads(path.read_text())["permissions"]["deny"]
        if not isinstance(rules, list):
            raise TypeError
        # The renderer writes each denied prefix as `Bash(<prefix>)` and `Bash(<prefix> *)`.
        prefixes = [r[5:-1].removesuffix(" *").split() for r in rules if r.startswith("Bash(")]
    except OSError, ValueError, LookupError, TypeError, AttributeError:
        # A shell without launcher state gets that diagnostic, which names the supported route.
        secret_approval.origin()
        raise ValueError(f"{path} holds no readable deny list, relaunch the session") from None
    reason = (
        f"{memory_guard.DEFAULTS_REASON} Command is denied in this session, also inside op {name}"
    )
    try:
        parsed = memory_guard._read(shlex.join(command))
    except RecursionError:
        raise ValueError(reason) from None
    if any(memory_guard.defaults_global_target(cmd) for cmd in parsed):
        raise ValueError(reason)
    for words in prefixes:
        if command[: len(words)] == words:
            raise ValueError(f"{' '.join(words)} is denied in this session, also inside op {name}")


def run_desktop(args: list[str]) -> int:
    """The operator ordered the desktop app: the real `op` reads the line itself."""
    flags = args[: args.index("--") if "--" in args else len(args)]
    if any(flag.partition("=")[0] == NO_MASKING for flag in flags):
        print(f"op run: {NO_MASKING} is refused, values stay masked", file=sys.stderr)
        return 2
    try:
        for index, word in enumerate(args):
            if word != "--":
                continue
            guard(args[index + 1 :], "run")
            # The real `op` reads `--` as a value only right behind an option without `=`.
            before = args[index - 1] if index else ""
            if not before.startswith("-") or before == "--" or "=" in before:
                break
    except ValueError as error:
        print(f"op run: {error}", file=sys.stderr)
        return 1
    return execute(["run", *args], normalized())


def resolved(args: list[str]) -> tuple[list[str], dict[str, str]]:
    """The command and its environment for the real `op`, the tier's token included."""
    try:
        files, command = parse(args)
        guard(command, "run")
        if any(not path.isprintable() for path in files):
            raise ValueError("each env-file path must contain only printable characters")
        literals, references = environment(files)
        validate_names((*literals, *references), RESERVED)
    except ValueError as error:
        raise Refusal(str(error)) from None
    asked = {"env": references, "argv": command, "files": files, "literals": list(literals)}
    token = token_for(asked) if references else ""
    return command, {**normalized(token), **literals, **references, INSIDE: "1"}


def run(args: list[str]) -> int:
    """Run the command with the references the tier's token resolves, read once and here."""
    if os.environ.get(ROUTE) == DESKTOP:
        return run_desktop(args)
    try:
        command, env = resolved(args)
    except Refusal as error:
        print(f"op run: {error}", file=sys.stderr)
        return 1
    if TOKEN not in env:
        return direct(command, env)
    return execute(["run", "--", *command], env)


def direct(command: list[str], env: dict[str, str]) -> int:
    """A line without references needs no 1Password, the command runs with its literals."""
    try:
        os.execvpe(command[0], command, env)
    except (OSError, ValueError) as error:
        print(f"op: {command[0]}: {getattr(error, 'strerror', None) or error}", file=sys.stderr)
        return 127


def choose(argv: list[str]) -> int:
    """`op tier-two -- <command>` or `op desktop -- <command>`: the operator's word, then run."""
    name, rest, reason = argv[0], argv[1:], {}
    # The reason is an option because a rule cannot match a command behind a variable assignment.
    if name == TIER_TWO and rest[:1] == ["--reason"]:
        reason, rest = {"SECRET_ASK_REASON": "".join(rest[1:2])}, rest[2:]
    command = rest[1:]
    if rest[:1] != ["--"] or not command:
        print(f"op {name}: put -- and the command after it", file=sys.stderr)
        return 2
    if os.environ.get(INSIDE) or os.environ.get(ROUTE):
        print(f"op {name} must be the outermost command, here it is refused", file=sys.stderr)
        return 1
    try:
        guard(command, name)
    except ValueError as error:
        print(f"op {name}: {error}", file=sys.stderr)
        return 1
    return direct(command, {**os.environ, **reason, ROUTE: name})


def spoken(argv: list[str]) -> list[str]:
    """The line's words without its flags, each command group in its one spelling."""
    return [GROUPS.get(arg, arg) for arg in argv if not arg.startswith("-")]


def refused(argv: list[str]) -> str:
    """The refused command named by the line's words, whatever flags surround them, or empty."""
    words = spoken(argv)
    hit = next((word for word in words if word in REFUSED_WORDS), "")
    if not hit:
        hit = next((" ".join(pair) for pair in REFUSED_PAIRS if set(pair) <= set(words)), "")
    if not hit and argv[:1] != ["run"] and "run" in words:
        hit = "run with global flags"
    return hit


def pass_through(argv: list[str]) -> int:
    hit = refused(argv)
    if hit:
        print(f"op {hit} {REFUSAL}", file=sys.stderr)
        return 1
    return execute(argv)


def metadata(args: list[str]) -> int:
    try:
        vault, search = secret_metadata.parse(args)
        if os.environ.get(ROUTE) == DESKTOP:
            raise Refusal("metadata uses the vault's tier route, not the desktop route")
        binary = real_op()
        if binary is None:
            raise Refusal(MISSING)
        scope = {"VAULT_METADATA": f"op://{vault}"}
        tier = secret_tier.tier(scope)
        approved({"env": scope, "argv": ["op", "metadata", *args], "files": [], "literals": []})
        token = secret_tier.token(tier)
        env = cli_environment(normalized(token)) | {"OP_BIOMETRIC_UNLOCK_ENABLED": "false"}
        secret_metadata.output((vault, search), binary, env)
    except (ValueError, Refusal) as error:
        message = str(error).removesuffix(f". {ORDER_DESKTOP}")
        print(f"op metadata: {message}", file=sys.stderr)
        return 1
    return 0


def main(argv: list[str]) -> int:
    if os.environ.get(MARK) != "1":
        if argv[:1] == [TIER_TWO]:
            print(
                "op tier-two: this unmarked shell cannot use launcher identity; resolve in "
                "the launched session and pipe through SSH standard input; see "
                "docs/1password-access.md#remote-commands",
                file=sys.stderr,
            )
            return 1
        return execute(argv)
    if argv[:1] in (["run"], ["metadata"]):
        handler = run if argv[0] == "run" else metadata
        return handler(argv[1:])
    return choose(argv) if argv[:1] in ([TIER_TWO], [DESKTOP]) else pass_through(argv)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
