import unittest

from rotation_report import measure


class RotationReportTest(unittest.TestCase):
    def test_partial_pieces_and_duplicate_payload(self):
        size = 100 << 20
        # 10 MiB/s on the wire, 1 s startup, 0.5 s idle at the end.
        # At 90% verified, 5 MiB more are already buffered.
        marks = {str(percent): dict(seconds=1 + received / 10, received=received << 20)
                 for percent, received in [(10, 15), (80, 85), (90, 95), (95, 98), (99, 101)]}
        row = dict(seconds=11.6, checkpoints=marks, mbps=72.3,
                   received=101 << 20, sent=102 << 20)
        result = measure(row, size)
        self.assertAlmostEqual(result["start_extra_ms"], 1000)
        self.assertAlmostEqual(result["tail_extra_ms"], 500)
        self.assertAlmostEqual(result["last_10_ms"], 1100)
        self.assertAlmostEqual(result["last_1_ms"], 500)
        self.assertEqual(result["sent_extra_mib"], 2)
        self.assertEqual(result["received_extra_mib"], 1)
        self.assertNotIn("repeated_pieces", result)
        row["repeated_pieces"] = {"3": {"excess": 65536}, "5": {"excess": 0}}
        result = measure(row, size)
        self.assertEqual(result["repeated_pieces"], 2)
        self.assertEqual(result["repeat_extra_mib"], 0.0625)


if __name__ == "__main__":
    unittest.main()
