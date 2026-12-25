"""The wind of the part crane."""


def describe(name: str) -> str:
    return f"wind {name}"


PORT = 7717


def read(host: str) -> str:
    return f"http://{host}:{PORT}/wind"
