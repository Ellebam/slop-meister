from tides.gauge import describe


def test_name():
    assert describe("a") == "gauge a"
