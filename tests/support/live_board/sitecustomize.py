"""Every test process and its Python children refuse the sockets of a real decision board.

A board host runs its tests too. A client in pytest or in a fresh interpreter can fall back to the
host's settings, and it must then fail instead of posting a fixture question to the live board.
"""

import os
import sys

LIVE = "/run/decision-board/"


def refuse(event, args):
    address = args[1] if event == "socket.connect" else None
    if isinstance(address, (str, bytes)) and os.fsdecode(address).startswith(LIVE):
        raise PermissionError(f"a test must not reach the live decision board in {LIVE}")


sys.addaudithook(refuse)
