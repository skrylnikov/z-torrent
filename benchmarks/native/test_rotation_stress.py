import unittest
from unittest.mock import Mock

from rotation_stress import Stress
from stress_report import measure


def trial(rates, dropped=0):
    received = 0
    samples = [[0, 100, 0, 0]]
    for second, mbps in enumerate(rates, 1):
        received += mbps * 125000
        samples.append([second, 100, received, received])
    return dict(mbps=80, seconds=len(rates), stress=dict(
        start=4, end=8, samples=samples, max_gap_ms=20, dropped=dropped))


class RecoveryTest(unittest.TestCase):
    def test_one_second_burst_does_not_count(self):
        row = trial([100] * 4 + [25] * 4 + [120, 45, 90, 95, 100])
        result = measure(row)
        self.assertEqual(result["before"], 100)
        self.assertEqual(result["during"], 25)
        self.assertEqual(result["onset_s"], 2)
        self.assertEqual(result["recovery_s"], 4)

    def test_disconnect_uses_removal_time(self):
        result = measure(trial([100] * 12, dropped=5))
        self.assertEqual(result["onset_s"], 0)
        self.assertEqual(result["recovery_s"], 2)

    def test_unrecovered(self):
        result = measure(trial([100] * 4 + [20] * 10))
        self.assertIsNone(result["recovery_s"])


class DisconnectTest(unittest.IsolatedAsyncioTestCase):
    async def test_only_connected_fast_seeds_are_removed(self):
        slow, fast = Mock(), Mock()
        offline = set()
        stress = Stress("disconnect", {slow: 0, fast: 1}, offline, [4, 6, 8])
        await stress.disconnect()
        self.assertEqual(offline, {1})
        slow.transport.abort.assert_not_called()
        fast.transport.abort.assert_called_once()


if __name__ == "__main__":
    unittest.main()
