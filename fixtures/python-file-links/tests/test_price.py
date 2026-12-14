from pathlib import Path
import importlib.util

SOURCE = Path(__file__).resolve().parents[1] / "lib" / "price.py"
spec = importlib.util.spec_from_file_location("PRIVATE_LABEL", SOURCE)
assert spec and spec.loader
pricing = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pricing)


def test_price():
    assert pricing.price(2) == 6
