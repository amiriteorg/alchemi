"""Small deterministic generator for the offline browser contract."""
import pathlib
import sys

assert sys.argv[1] == "--out"
assert not pathlib.Path("unselected.txt").exists()
template = pathlib.Path(__file__).with_name("page.html").read_text(encoding="utf-8")
pathlib.Path(sys.argv[2]).write_text(template.replace("@@PRICE@@", "36"), encoding="utf-8")
