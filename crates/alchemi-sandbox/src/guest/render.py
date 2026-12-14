"""Generate one self-contained page inside a disposable Python guest."""
import json
import os
import pathlib
import stat
import subprocess
import sys

LIMIT = 8 * 1024 * 1024


def render():
    request = json.load(sys.stdin)
    root = pathlib.Path("/work")
    for name, body in request["files"].items():
        path = root / name
        if not path.resolve().is_relative_to(root) or name.startswith("target/"):
            return 125
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("x", encoding="utf-8") as file:
            file.write(body)
    script = request["script"]
    if script not in request["files"] or not script.endswith(".py"):
        return 125

    # Open the destination directory before starting the child. Never follow
    # a substituted directory, symlink or pipe when retrieving the result.
    output = root / "target"
    output.mkdir()
    directory = os.open(output, os.O_DIRECTORY | os.O_RDONLY)
    child = subprocess.run(
        [sys.executable, "-I", "-B", str(root / script), "--out", str(output / "index.html")],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        timeout=20, check=False,
    )
    if child.returncode:
        return 20
    fd = os.open("index.html", os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory)
    info = os.fstat(fd)
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or not 0 < info.st_size <= LIMIT:
        return 125
    with os.fdopen(fd, "rb") as file:
        data = file.read(LIMIT + 1)
    if len(data) != info.st_size:
        return 125
    sys.stdout.buffer.write(data)
    return 0


try:
    sys.exit(render())
except subprocess.TimeoutExpired:
    sys.exit(124)
except Exception:
    sys.exit(125)
