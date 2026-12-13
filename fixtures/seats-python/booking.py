def reserve(seats):
    if seats < 0:
        raise ValueError("Choose a positive seat count")
    return seats * 5
