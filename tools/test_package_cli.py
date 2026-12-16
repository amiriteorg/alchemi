"""Offline controls for the native CLI's embedded package graph."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from package_cli import check_sbom


class Inventory(unittest.TestCase):
    def setUp(self):
        self.packages = [{"name": "a", "version": "2"},
                         {"name": "alchemi-cli", "version": "1", "root": True, "dependencies": [0]}]
        self.bom = {"bomFormat": "CycloneDX", "specVersion": "1.3",
                    "metadata": {"component": {"type": "application", "name": "alchemi-cli",
                                               "version": "1", "bom-ref": "1"}},
                    "components": [{"name": "a", "version": "2", "bom-ref": "0"}],
                    "dependencies": [{"ref": "1", "dependsOn": ["0"]}, {"ref": "0"}]}

    def test_graph_with_reordered_records_and_implicit_leaf(self):
        check_sbom(self.packages, self.bom, "1")

    def test_reject_swapped_root(self):
        self.bom["metadata"]["component"]["bom-ref"] = "0"
        with self.assertRaisesRegex(SystemExit, "root"):
            check_sbom(self.packages, self.bom, "1")

    def test_reject_wrong_version(self):
        self.bom["components"][0]["version"] = "3"
        with self.assertRaisesRegex(SystemExit, "component"):
            check_sbom(self.packages, self.bom, "1")

    def test_reject_missing_edge(self):
        self.bom["dependencies"][0]["dependsOn"] = []
        with self.assertRaisesRegex(SystemExit, "dependency"):
            check_sbom(self.packages, self.bom, "1")

    def test_reject_dangling_edge_even_if_both_inputs_agree(self):
        self.packages[1]["dependencies"] = [9]
        self.bom["dependencies"][0]["dependsOn"] = ["9"]
        with self.assertRaisesRegex(SystemExit, "dependency"):
            check_sbom(self.packages, self.bom, "1")


if __name__ == "__main__":
    unittest.main()
