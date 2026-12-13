"""Read worker progress and arm a manager bot's stall timer."""

import argparse
import json
import shutil
import sys

from slopmeister.session import prompt_record, worker_status_read, worker_status_watch

MISSING_NODE = (
    "worker_status: node is not on PATH, so Claude and Codex compaction counts are unknown. "
    "Use --environment <host> instead."
)


def parser() -> argparse.ArgumentParser:
    cli = argparse.ArgumentParser(description=__doc__)
    operations = cli.add_subparsers(dest="operation", required=True)
    reader = operations.add_parser("status")
    reader.add_argument("--environment", type=worker_status_read.environment, default="local")
    reader.add_argument("--slopmeister", type=worker_status_read.path_arg)
    collector = operations.add_parser("activity", help=argparse.SUPPRESS)
    collector.add_argument("--meter", action="store_true")
    collector.add_argument("workspace", nargs="+", type=worker_status_read.path_arg)
    worker_status_watch.arguments(operations)
    return cli


def execute(args: argparse.Namespace) -> dict:
    if args.operation == "activity":
        if len(args.workspace) > worker_status_read.STATUS_LIMIT:
            raise worker_status_read.ReadError("too many workspaces")
        return worker_status_read.local_activity(args.workspace, include_meter=args.meter)
    if args.operation == "status":
        binary = prompt_record.orca()
        if not binary:
            raise worker_status_read.ReadError("Orca CLI unavailable")
        return worker_status_read.status(binary, args.environment, args.slopmeister)
    return worker_status_watch.command(args)


def main(argv: list[str]) -> int:
    args = parser().parse_args(argv)
    try:
        output = execute(args)
    except worker_status_read.ReadError as error:
        print(json.dumps({"error": str(error)}))
        return 1
    except OSError, ValueError, RecursionError:
        print(json.dumps({"error": "worker status runtime unavailable or invalid"}))
        return 1
    if args.operation == "status" and args.environment == "local" and shutil.which("node") is None:
        print(MISSING_NODE, file=sys.stderr)
    print(json.dumps(output))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
