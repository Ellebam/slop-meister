import time


def wait_for(path, process):
    deadline = time.monotonic() + 5
    while not path.exists():
        assert process.poll() is None and time.monotonic() < deadline, path.name
        time.sleep(0.01)


def terminate(process):
    if process.poll() is None:
        process.terminate()
    process.wait(timeout=5)
