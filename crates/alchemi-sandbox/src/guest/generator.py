"""One disposable Python generator attempt. No reference paths or values."""
import hashlib
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile

ROOT = Path("/work")
LIMIT = 65536


def digest(data):
    return hashlib.sha256(data).hexdigest()


def inventory(inputs):
    # Traverse with directory descriptors. Never open a link, device or pipe.
    remaining = inputs.copy()
    outputs = []
    pending = [("", os.open(ROOT, os.O_DIRECTORY | os.O_NOFOLLOW))]
    entries = 0
    while pending:
        parent, fd = pending.pop()
        try:
            with os.scandir(fd) as children:
                for child in children:
                    entries += 1
                    if entries > 4096:
                        raise ValueError()
                    path = parent + child.name
                    mode = child.stat(follow_symlinks=False).st_mode
                    if stat.S_ISDIR(mode):
                        sub = os.open(child.name, os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=fd)
                        pending.append((path + "/", sub))
                        continue
                    if not stat.S_ISREG(mode):
                        raise ValueError()
                    flags = os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW
                    with os.fdopen(os.open(child.name, flags, dir_fd=fd), "rb") as stream:
                        info = os.fstat(stream.fileno())
                        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
                            raise ValueError()
                        data = stream.read(2 * 1024 * 1024 + 1)
                    if len(data) > 2 * 1024 * 1024:
                        raise ValueError()
                    if path in remaining:
                        if data != remaining.pop(path).encode():
                            raise ValueError()
                    else:
                        outputs.append((digest(path.encode()), digest(data)))
                        if len(outputs) > 1024:
                            raise ValueError()
        finally:
            os.close(fd)
    if remaining:
        raise ValueError()
    return outputs


def run():
    request = json.load(sys.stdin)
    files = request["files"]
    for name, text in files.items():
        path = ROOT / name
        if path.resolve() != path or not path.is_relative_to(ROOT):
            raise ValueError()
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as stream:
            stream.write(text.encode())
    entry = request["entry"]
    if entry not in files:
        raise ValueError()
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        child = subprocess.run(
            [sys.executable, "-B", "-E", "-s", "--", str(ROOT / entry), *request["args"]],
            input=request["stdin"].encode(), stdout=out, stderr=err, timeout=6,
            env={"HOME": "/tmp", "PATH": "/usr/local/bin:/usr/bin:/bin"},
        )
        out.seek(0)
        err.seek(0)
        stdout, stderr = out.read(LIMIT + 1), err.read(LIMIT + 1)
    if child.returncode < 0 or len(stdout) + len(stderr) > LIMIT:
        raise ValueError()
    return {"command": {"exitCode": child.returncode, "stdout": digest(stdout),
                        "stderr": digest(stderr)}, "files": inventory(files)}


try:
    print(json.dumps(run(), separators=(",", ":")))
except Exception:
    sys.exit(125)
