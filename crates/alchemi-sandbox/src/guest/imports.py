# Embedded in each fixed Python entry point before project imports.
import importlib.util
import importlib.machinery
import sys
from pathlib import Path


def load_project(target):
    parts = target.with_suffix("").parts
    root = Path("/work")
    expected = (root / target).resolve()
    if not expected.is_relative_to(root) or not expected.is_file():
        sys.exit(125)

    # Inspect only the top-level name. Never run project code a second
    # time after a failed import. Leave ordinary dotted identities intact.
    spec = importlib.util.find_spec(parts[0])
    name = ".".join(parts)
    if spec and spec.origin and not Path(spec.origin).is_relative_to(root):
        # A private, stable package lets relative imports and initializers
        # work without evicting site, json or other interpreter modules.
        prefix = ":alchemi"
        if prefix not in sys.modules:
            package = importlib.machinery.ModuleSpec(prefix, None, is_package=True)
            package.submodule_search_locations.append(str(root))
            sys.modules[prefix] = importlib.util.module_from_spec(package)
        name = prefix + "." + name

    module = importlib.import_module(name)
    origin = getattr(module, "__file__", None)
    if not origin or Path(origin).resolve() != expected:
        sys.exit(125)
    return module
