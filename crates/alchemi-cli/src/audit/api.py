"""Fixed WSGI scenario inside the disposable sandbox. No host listener."""
import http.client
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

SERVICE = """
import importlib
import os
from pathlib import Path
import sys
from wsgiref.simple_server import make_server

filename, key, ready = sys.argv[1:]
sys.path.insert(0, "/work")
target = Path(filename)
module = importlib.import_module(".".join(target.with_suffix("").parts))
if Path(module.__file__).resolve() != target.resolve():
    sys.exit(125)
app = getattr(module, key)
if not callable(app):
    sys.exit(125)
with make_server("127.0.0.1", 0, app) as server:
    os.write(int(ready), str(server.server_port).encode("ascii"))
    os.close(int(ready))
    server.serve_forever()
"""


def request(port, step):
    headers = {"Accept": "application/json", "Connection": "close"}
    body = step["body"]
    if body is not None:
        headers["Content-Type"] = "application/json"
        body = body.encode("utf-8")
    client = http.client.HTTPConnection("127.0.0.1", port, timeout=2)
    try:
        start = time.perf_counter_ns()
        client.request(step["method"], step["path"], body=body, headers=headers)
        response = client.getresponse()
        raw = response.read(16385)
        elapsed = (time.perf_counter_ns() - start) // 1_000_000
        if len(raw) > 16384:
            sys.exit(22)
        if response.length:
            sys.exit(23)
        types = response.headers.get_all("Content-Type", [])
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError:
            text = None
        return dict(code=response.status, media=types[0] if len(types) == 1 else "", body=text, ms=elapsed)
    finally:
        client.close()


def timeout(_signal, _frame):
    sys.exit(124)


signal.signal(signal.SIGALRM, timeout)
signal.alarm(6)
data = json.load(sys.stdin)
for filename, content in data.pop("files").items():
    path = Path(filename)
    if not path.resolve().is_relative_to("/work"):
        sys.exit(125)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("x", encoding="utf-8", newline="") as output:
        output.write(content)

read_fd, write_fd = os.pipe()
with subprocess.Popen(
    [sys.executable, "-I", "-B", "-c", SERVICE, data["module"], data["export"], str(write_fd)],
    stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    pass_fds=(write_fd,),
) as child:
    try:
        os.close(write_fd)
        port = int(os.read(read_fd, 6))
        os.close(read_fd)
        if not 1 <= port <= 65535:
            sys.exit(125)
        try:
            replies = [request(port, step) for step in data["requests"]]
        except TimeoutError:
            sys.exit(124)
        except (OSError, http.client.HTTPException):
            sys.exit(23)
        json.dump(replies, sys.stdout, ensure_ascii=False)
    finally:
        child.kill()
