import unittest
from tickets import first


class Tickets(unittest.TestCase):
    def test_earliest(self):
        self.assertEqual(first([3, 1, 2]), 1)
