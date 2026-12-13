import unittest
from booking import reserve


class Bookings(unittest.TestCase):
    def test_pair(self):
        self.assertEqual(reserve(2), 10)

    def test_negative(self):
        with self.assertRaises(ValueError):
            reserve(-1)
