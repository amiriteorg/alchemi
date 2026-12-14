import importlib.util
import sys
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(BASE / "cart"))
spec = importlib.util.spec_from_file_location("PRIVATE_LABEL", BASE / "cart" / "items.py")
assert spec and spec.loader
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)


def test_items():
    assert mod.count() == 2
