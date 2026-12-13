async def record():
    target = getattr(importlib.import_module(source), key)
    result = observe(target, inputs)
    if inspect.isawaitable(result):
        result = await result
    return json.dumps(result, sort_keys=True, allow_nan=False, separators=(",", ":"))
