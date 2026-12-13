"""Fixed Python entry point inside the disposable sandbox."""
import asyncio
import copy
import importlib
import inspect
import json
import os
from pathlib import Path
import signal
import sys
import time

# Python considers True == 1. A boolean replacing a number changes JSON type.
def same(before, after):
    if type(before) is not type(after):
        return False
    if isinstance(before, dict):
        return (before.keys() == after.keys()
                and all(same(v, after[k]) for k, v in before.items()))
    if isinstance(before, list):
        return len(before) == len(after) and all(same(a, b) for a, b in zip(before, after))
    return before == after


classes = {ValueError: "ValueError", IndexError: "IndexError", KeyError: "KeyError", TypeError: "TypeError"}


def classify(error):
    return next((name for cls, name in classes.items() if type(error) is cls), "other")


async def resolve(value):
    # Some Python versions only accept coroutines in asyncio.run. Await the
    # actual object here so runner setup errors stay outside the observation.
    try:
        return await value, None
    except Exception as error:
        return None, classify(error)


request = json.load(sys.stdin)
for filename, content in request.pop("files").items():
    path = Path(filename)
    if not path.resolve().is_relative_to("/work"):
        sys.exit(125)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("x", encoding="utf-8") as output:
        output.write(content)

channel = os.dup(1)
with open(os.devnull, "w") as sink:
    os.dup2(sink.fileno(), 1)
    os.dup2(sink.fileno(), 2)
signal.alarm(6)
sys.path.insert(0, "/work")
try:
    target = Path(request["module"])
    module = importlib.import_module(".".join(target.with_suffix("").parts))
    if Path(module.__file__).resolve() != target.resolve():
        sys.exit(125)
    function = getattr(module, request["export"])
    raised = None
    values, durations, changed = [], [], []
    for i in range(request["samples"]):
        source = request["batches"][request["order"][i]] if "order" in request else request["args"]
        args = copy.deepcopy(source)
        start = time.perf_counter_ns()
        try:
            value = function(*args)
        except Exception as error:
            # An argument binding error never entered the function.
            if request["samples"] != 1 or error.__traceback__.tb_next is None:
                raise
            raised = classify(error)
        else:
            if inspect.isawaitable(value):
                value, raised = asyncio.run(resolve(value))
                if raised is not None and request["samples"] != 1:
                    sys.exit(20)
        durations.append((time.perf_counter_ns() - start) / 1e6)
        if request.get("checkInputs"):
            changed.append([j + 1 for j, v in enumerate(source) if not same(v, args[j])])
        if raised is None:
            values.append(copy.deepcopy(value))
    reply = dict(values=values, durations=durations)
    if raised is not None:
        reply["raised"] = raised
    if request.get("checkInputs"):
        reply["changedArgs"] = changed
    message = json.dumps(reply, allow_nan=False)
except Exception:
    sys.exit(20)
with os.fdopen(channel, "w") as stream:
    stream.write(message)
