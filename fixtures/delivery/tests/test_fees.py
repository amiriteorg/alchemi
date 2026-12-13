import unittest

from fees import delivery


class DeliveryTests(unittest.TestCase):
    def test_free_standard(self):
        self.assertEqual(delivery(50, "standard"), {"fee": 0})

    def test_paid_express(self):
        self.assertEqual(delivery(51, "express"), {"fee": 12})
