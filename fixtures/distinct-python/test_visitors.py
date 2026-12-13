import unittest
from visitors import distinct


class Visitors(unittest.TestCase):
    def test_empty_day(self):
        self.assertEqual(distinct([]), 0)

    def test_repeated_visit(self):
        self.assertEqual(distinct(["A", "A", "B"]), 2)
