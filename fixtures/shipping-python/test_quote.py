import unittest

from quote import fee


class Shipping(unittest.TestCase):
    def test_small(self):
        self.assertEqual(fee(1), 5)

    def test_large(self):
        self.assertEqual(fee(8), 0)
