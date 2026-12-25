from tides.forecast import describe


def test_name():
    assert describe("a") == "forecast a"
