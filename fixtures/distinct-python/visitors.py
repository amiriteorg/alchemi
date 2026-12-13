from itertools import groupby


def distinct(visits):
    return sum(1 for _ in groupby(visits))
