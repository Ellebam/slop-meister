from tides.moon import describe


def test_name():
    assert describe("a") == "moon a"
