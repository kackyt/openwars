import unittest
from compare_shadow import classify_warning, validate_turns, opportunity


class Comparison(unittest.TestCase):
    def test_temporary_occupancy_is_not_a_lost_route(self):
        blocked = {'kind': 'Start', 'now': {'Err': 'Occupied'}}
        last = {'kind': 'Start', 'now': {'Ok': {'wait': 0}}}
        lost = {'kind': 'Drop', 'now': {'Ok': {'wait': 2}}, 'next': {'Err': 'NoRouteWithinFuel'}}
        self.assertEqual(opportunity([blocked]), 'occupied')
        self.assertEqual(opportunity([last]), 'last')
        self.assertEqual(opportunity([blocked, lost]), 'loss')
        self.assertEqual(opportunity([{'kind': 'Start', 'now': {'Err': 'NoRouteWithinFuel'}}]), 'unavailable')

    def test_missing_turn_is_not_a_negative(self):
        with self.assertRaises(ValueError):
            validate_turns([], [1])

    def test_no_order_and_repeated_warning(self):
        start = {'kind': 'Start', 'turn': 4, 'now': {'Ok': {'wait': 0}}}
        self.assertEqual(classify_warning([start], 4), ('timely', 'NoOrder'))
        cmd = {'kind': 'Wait', 'turn': 4, 'next': {'Err': 'NoRouteWithinFuel'}}
        self.assertEqual(classify_warning([start, cmd, cmd], 4), ('timely', 'Wait'))
        self.assertEqual(classify_warning([cmd], 3), ('late', 'NoOrder'))
        self.assertEqual(classify_warning([], 4), ('miss', 'NoOrder'))
        self.assertEqual(classify_warning([dict(cmd, kind='Board')], 4), ('timely', 'Board'))

    def test_prior_transient_blockage_is_not_a_persistent_warning(self):
        blocked = {'kind': 'Start', 'turn': 2, 'now': {'Err': 'Occupied'}}
        ok = {'kind': 'Start', 'turn': 3, 'now': {'Ok': {'wait': 4}}}
        self.assertEqual(classify_warning([blocked, ok], 3), ('miss', 'NoOrder'))


if __name__ == '__main__':
    unittest.main()
