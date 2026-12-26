"""Offline checks for the playback clock, independent of both torrent engines."""
import unittest
from unittest.mock import patch

import player


class Clock:
    def __init__(self):
        self.now = 0

    def monotonic(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds


class PlaybackTest(unittest.TestCase):
    def test_traffic_merges_overlaps_across_seeds_and_seeks(self):
        size = player.PIECE
        traces = [[(0, size), (2 * size, size)], [(0, 3), (size, 10), (size + 5, 10)]]
        totals = player.traffic(traces, {0, 2})
        self.assertEqual(totals["played_bytes"], 2 * size)
        self.assertEqual(totals["ahead_bytes"], 15)
        self.assertEqual(totals["duplicate_bytes"], 8)
        self.assertEqual(sum(totals["seed_bytes"]), 2 * size + 23)

    def test_incomplete_upload_trace(self):
        with self.assertRaisesRegex(ValueError, "incomplete"):
            player.traffic([[(0, player.PIECE - 1)]], {0})

    def test_waits_are_disjoint(self):
        clock = Clock()
        requests = []

        def read(index, seek, refresh):
            requests.append((index, seek, refresh))
            clock.sleep(0.5 if seek else 1.25)
            return player.piece_bytes(index)

        with patch.object(player, "time", clock):
            row = player.play(read, player.PIECE, 100, 8, True, 0)
        self.assertEqual([i for i, seek, _ in requests if seek], [0, 65, 20, 80])
        self.assertEqual(row["start_ms"], 500)
        self.assertEqual(row["seeks_ms"], [500] * 3)
        self.assertEqual(row["pauses_ms"], [250] * 4)
        self.assertEqual(row["waiting_ms"], 3000)
        self.assertEqual(row["verified_bytes"], 8 * player.PIECE)
        self.assertEqual(clock.now, 11)

    def test_prefetch_hides_quick_reads(self):
        clock = Clock()

        def read(index, seek, refresh):
            clock.sleep(0.125)
            return player.piece_bytes(index)

        with patch.object(player, "time", clock):
            row = player.play(read, player.PIECE, 100, 5, False, 0)
        self.assertEqual(row["stalls"], 0)
        self.assertEqual(row["waiting_ms"], 125)
        self.assertEqual(clock.now, 5.125)

    def test_rejects_stale_piece(self):
        with self.assertRaisesRegex(ValueError, "incorrect data"):
            player.play(lambda *_: player.piece_bytes(0), player.PIECE, 100, 4, False, 0)


if __name__ == "__main__":
    unittest.main()
