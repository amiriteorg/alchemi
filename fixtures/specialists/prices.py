def read(key):
    return db.query(key)

def load(keys):
    for key in keys:
        read(key)

def middle(value):
    return read(value)

def outer(value):
    return middle(value)

def transform(value):
    return middle(value + 1)

def with_default(value=1):
    return middle(value)

def once(keys):
    for key in keys:
        print(key)
    return read(keys)
