from shop.rates import tax


def test_tax():
    assert tax() == 4
