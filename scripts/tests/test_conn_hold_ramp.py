"""scripts/conn_hold.py with a step ramp (connections-1m, -1m-tls): the summary is the window
gcannon reports, ramp.best - the best one of the last step that passed - with the server's CPU
and memory over exactly that window.

A stand-in gcannon prints the windows' edges on stderr, as 0.11.0 and later do, moving a fake
cgroup's counters before each, and the ramp's JSON on stdout. Nothing listens and nothing is
measured. FAKE_WINDOWS lists each window's connections and p99, FAKE_BEST the one reported."""

import json
import os
import pathlib
import subprocess
import sys
import tempfile
import textwrap
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]

FAKE = textwrap.dedent('''\
    #!/usr/bin/env python3
    import json, os, sys, time
    if "--version" in sys.argv:
        print("gcannon " + os.environ["FAKE_VERSION"])
        sys.exit(0)
    cg = os.environ["FAKE_CGROUP"]
    def counters(cpu, current, inactive):
        open(os.path.join(cg, "cpu.stat"), "w").write("usage_usec %d\\nuser_usec 0\\n" % cpu)
        open(os.path.join(cg, "memory.current"), "w").write("%d\\n" % current)
        open(os.path.join(cg, "memory.stat"), "w").write("anon 0\\ninactive_file %d\\n" % inactive)
    windows = json.loads(os.environ["FAKE_WINDOWS"])
    best = int(os.environ["FAKE_BEST"])
    for i, (n, _) in enumerate(windows, 1):
        counters(i * 1_000_000, n * 8192 + i * 4096, 1 << 20)
        sys.stderr.write("gcannon: step %d window open, %d connections\\n" % (i, n)); sys.stderr.flush()
        time.sleep(0.15)
        counters(i * 1_000_000 + 400_000 * i, n * 8192 + i * 4096, 1 << 20)
        sys.stderr.write("gcannon: step %d window closed\\n" % i); sys.stderr.flush()
        time.sleep(0.15)
    steps = [{"connections": n, "set_up": n, "active": n, "elapsed_sec": 10.0, "responses": n * 2.5,
              "rps": n / 4.0, "latency_us": {"p50": 250, "p90": 400, "p99": p99, "p999": 2000},
              "pass": p99 < 1000000} for n, p99 in windows]
    for s in steps:
        if not s["pass"]:
            s["fail"] = "p99"
    w = steps[best] if best >= 0 else steps[-1]
    print(json.dumps({
        "version": os.environ["FAKE_VERSION"], "connections": w["connections"], "elapsed_sec": 10.0,
        "status": {"2xx": int(w["responses"])},
        "latency_us": {"avg": 300, "p50": 250, "p90": 400, "p99": w["latency_us"]["p99"], "p999": 2000},
        "errors": {"connect": 0}, "reconnects": 0,
        "ramp": {"p99_max_us": 1000000, "max_connections": w["connections"] if best >= 0 else 0,
                 "stopped": os.environ["FAKE_STOPPED"], "best": best, "steps": steps}}))
    ''')

# The ramp stops at 101,024 after three windows over 1 s; the results are the 51,024 step's
STOPPED = [[1024, 900], [51024, 950], [101024, 1_500_000], [101024, 1_400_000], [101024, 1_300_000]]
# The million takes three windows, and the second of them has the lowest p99
CEILING = [[1024, 900], [1000000, 400_000], [1000000, 90_000], [1000000, 250_000]]


class ConnHoldRampTests(unittest.TestCase):
    def run_hold(self, windows=STOPPED, best=1, stopped="p99", version="0.12.0", ramp=True):
        with tempfile.TemporaryDirectory() as tmp:
            fake = pathlib.Path(tmp) / "gcannon"
            fake.write_text(FAKE)
            fake.chmod(0o755)
            cg = pathlib.Path(tmp) / "cg"
            cg.mkdir()
            (cg / "cpu.stat").write_text("usage_usec 0\n")
            gargs = ["http://127.0.0.1:8080/baseline11?a=1&b=2", "-c", "1000000", "-t", "64", "-d", "10s",
                     "--rate", "250000", "--json"]
            if ramp:
                gargs[7:7] = ["--ramp", "1024", "--ramp-step", "+100000", "--ramp-p99", "1s",
                              "--ramp-tries", "3"]
            out = subprocess.run(
                [sys.executable, str(ROOT / "scripts/conn_hold.py"), "--profile", "connections-1m",
                 "--conns", "1000000", "--rate", "250000", "--port", "8080", "--cpu-stat", str(cg / "cpu.stat"),
                 "--kib-per-conn", "0", "--kernel-kib-per-conn", "0",
                 "--", sys.executable, str(fake), "--args--", *gargs],
                env={**os.environ, "FAKE_VERSION": version, "FAKE_CGROUP": str(cg),
                     "FAKE_WINDOWS": json.dumps(windows), "FAKE_BEST": str(best), "FAKE_STOPPED": stopped},
                capture_output=True, text=True, timeout=60)
            return json.loads(out.stdout), out.stderr

    def test_the_summary_is_the_reported_window_of_the_last_step_that_passed(self):
        d, log = self.run_hold()
        self.assertEqual(d["connections_reached"], 51024)
        self.assertEqual(d["ramp_stopped"], "p99")
        self.assertEqual(d["ramp_steps"], 5)
        self.assertEqual(d["connections_open"], 51024)
        self.assertIn("held 51024 of 1000000 connections", log)

    def test_cpu_and_memory_are_the_reported_windows_own(self):
        d, _ = self.run_hold()
        # window 2: usage_usec 2,000,000 at its open, 2,800,000 at its close
        self.assertEqual(d["server_cpu_usec"], 800_000)
        # memory.current less inactive_file, as docker stats reads it
        self.assertEqual(d["server_mem_kib"], (51024 * 8192 + 2 * 4096 - (1 << 20)) // 1024)

    def test_the_best_window_of_the_million_is_reported_not_the_last(self):
        d, _ = self.run_hold(windows=CEILING, best=2, stopped="ceiling")
        self.assertEqual(d["connections_reached"], 1000000)
        self.assertEqual(d["latency_us"]["p99"], 90_000)
        # window 3: usage_usec 3,000,000 at its open, 4,200,000 at its close
        self.assertEqual(d["server_cpu_usec"], 1_200_000)
        self.assertEqual(d["server_mem_kib"], (1000000 * 8192 + 3 * 4096 - (1 << 20)) // 1024)

    def test_the_offered_rate_is_the_steps(self):
        d, _ = self.run_hold()
        self.assertEqual(d["target_rate"], round(250000 * 51024 / 1_000_000))
        self.assertAlmostEqual(d["rate_ratio"], 1.0, places=3)

    def test_no_step_passed_is_an_error(self):
        d, _ = self.run_hold(windows=[[1024, 2_000_000]] * 3, best=-1)
        self.assertIn("no step of the ramp passed", d["hold_error"])
        self.assertEqual(d["connections_reached"], 0)

    def test_an_older_gcannon_is_refused(self):
        d, _ = self.run_hold(version="0.11.0")
        self.assertIn("needs gcannon >= 0.12.0", d["hold_error"])

    def test_a_fixed_fleet_is_unchanged(self):
        d, _ = self.run_hold(version="0.10.0", ramp=False)
        self.assertNotIn("hold_error", d)
        self.assertNotIn("connections_reached", d)


if __name__ == "__main__":
    unittest.main()
