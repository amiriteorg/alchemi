from .rates import fee


def quote(days):
    return {"fee": fee(days)}
