import unittest

from library.checkout import quote


class CheckoutTests(unittest.TestCase):
    def test_short_loan(self):
        self.assertEqual(quote(2), {"fee": 0})

    def test_overdue_loan(self):
        self.assertEqual(quote(8), {"fee": 2})
