import unittest

from . import app, total


class ApiTests(unittest.TestCase):
    def test_registered_total(self):
        self.assertIs(app.handler, total)
        self.assertEqual(app.handler(), 4)
