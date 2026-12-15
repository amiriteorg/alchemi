"""Supervise the fixed Python suite in a Docker guest. Never import project code here."""
from pathlib import Path
import subprocess
import sys


def sample(limit):
    try:
        # A shared ancestor can include unrelated work. Require a private v2 root.
        if Path("/proc/self/cgroup").read_bytes() != b"0::/\n":
            return None
        root = Path("/sys/fs/cgroup")
        if ((root / "memory.max").read_bytes().strip() != str(limit << 20).encode()
                or (root / "memory.swap.max").read_bytes().strip() != b"0"):
            return None
        counters = {}
        for line in (root / "memory.events.local").read_bytes().splitlines():
            key, value = line.split()
            if key in counters or not value.isdigit():
                return None
            counters[key] = int(value)
        return counters[b"oom"], counters[b"oom_kill"]
    except (OSError, KeyError, ValueError):
        return None


def observation(before, after):
    if not before or not after or any(b < a for a, b in zip(before, after)):
        return "unavailable"
    if after[0] > before[0] and after[1] > before[1]:
        return "oomKill"
    return "quiet" if before == after else "partial"


def main(limit, program):
    if limit not in ("512", "1024", "2048"):
        sys.exit(125)
    before = sample(int(limit))
    if before is None:
        sys.exit(125)
    # The parent consumes no request bytes. Child stdout is a bounded suite reply.
    with subprocess.Popen([sys.executable, "-I", "-B", "-c", program, "memory-" + limit],
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as child:
        data = child.stdout.read(65537)
        if len(data) > 65536:
            child.kill()
            sys.exit(125)
        if child.wait() != 0:
            data = b""
    event = observation(before, sample(int(limit)))
    sys.stdout.buffer.write(f"{limit} {event}\n".encode() + data)


if __name__ == "__main__":
    main(*sys.argv[1:])
