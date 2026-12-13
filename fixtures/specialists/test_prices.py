import unittest
from unittest.mock import patch

from . import prices


class Prices(unittest.TestCase):
    def test_reads_each_key_in_order(self):
        with patch.object(prices, "db", create=True) as db:
            prices.load([5, 2])
            self.assertEqual([call.args for call in db.query.call_args_list], [(5,), (2,)])

    def test_wrappers_preserve_the_key(self):
        with patch.object(prices, "db", create=True) as db:
            db.query.side_effect = lambda key: key
            self.assertEqual(prices.outer(4), 4)
            self.assertEqual(prices.transform(4), 5)
            self.assertEqual(prices.with_default(), 1)
