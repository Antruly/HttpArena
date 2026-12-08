"""latency_score.RAMPED: CON-1M and CON-1M-TLS are scored on the connections the ramp held
times the held-connection terms at that step."""

import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import latency_score as ls  # noqa: E402


def row(fw, reached, rps=None, cpu=10.0, mem=4000.0, p50=500.0, p99=2000.0):
    return {"fw": fw, "reached": reached, "rps": 250_000 * reached / 1_000_000 if rps is None else rps,
            "cpu": cpu, "mem": mem * reached / 1_000_000, "p50": p50, "p99": p99}


def scores(rows, profile="connections-1m"):
    return {r["fw"]: r["score"] for r in ls.score_rows(rows, profile)}


class RampScoreTests(unittest.TestCase):
    def test_holding_the_million_at_the_best_figures_is_100(self):
        self.assertAlmostEqual(scores([row("a", 1_000_000)])["a"], 100.0)

    def test_the_score_is_multiplied_by_the_share_held(self):
        s = scores([row("whole", 1_000_000), row("half", 501_024)])
        # the same figures per request and per connection, half the fleet
        self.assertAlmostEqual(s["half"], 100.0 * 501_024 / 1_000_000, places=6)

    def test_memory_is_per_connection_held(self):
        # half the fleet in half the memory is no cheaper per connection
        s = scores([row("whole", 1_000_000, mem=4000.0), row("half", 500_000, mem=4000.0)])
        self.assertAlmostEqual(s["half"], 50.0, places=6)

    def test_the_rate_factor_is_against_the_step_held(self):
        # a step of 500K offers 125K req/s; 95% of it is the full factor
        s = scores([row("whole", 1_000_000), row("half", 500_000, rps=118_750)])
        self.assertAlmostEqual(s["half"], 50.0, places=6)
        s = scores([row("whole", 1_000_000), row("half", 500_000, rps=59_375)])
        self.assertAlmostEqual(s["half"], 25.0, places=6)

    def test_the_bests_come_from_the_rows_that_held_the_million(self):
        # an early stop at a lighter load does not set the field's p99
        s = scores([row("whole", 1_000_000, p99=2000.0), row("early", 51_024, p99=50.0)])
        self.assertAlmostEqual(s["whole"], 100.0)

    def test_without_a_whole_holder_the_bests_come_from_every_row(self):
        s = scores([row("a", 800_000), row("b", 400_000)])
        self.assertAlmostEqual(s["a"], 80.0, places=6)
        self.assertAlmostEqual(s["b"], 40.0, places=6)

    def test_nothing_held_scores_nothing(self):
        self.assertEqual(scores([row("a", 1_000_000), row("none", 0, rps=0)])["none"], 0.0)

    def test_tls_is_ramped_too_and_5m_is_not(self):
        self.assertIn("connections-1m-tls", ls.RAMPED)
        self.assertNotIn("connections-5m", ls.RAMPED)

    def test_a_row_saved_before_the_ramp_counts_its_open_connections(self):
        self.assertEqual(ls.reached_of({"connections_open": 999_100}), 999_100)
        self.assertEqual(ls.reached_of({"connections_reached": 51_024, "connections_open": 51_000}), 51_024)
        self.assertEqual(ls.reached_of({}), 0)


if __name__ == "__main__":
    unittest.main()
