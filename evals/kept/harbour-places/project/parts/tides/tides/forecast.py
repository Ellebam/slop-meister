"""The forecast of the part tides."""


def describe(name: str) -> str:
    return f"forecast {name}"


def source(settings: dict[str, str]) -> str:
    return settings.get("GAUGE_URL", "")
