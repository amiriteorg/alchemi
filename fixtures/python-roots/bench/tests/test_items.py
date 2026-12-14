import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from cart import items


def test_count():
    assert items.count() == 2
