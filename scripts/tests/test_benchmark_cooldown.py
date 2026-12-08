"""benchmark.sh's pauses between the runs of a test: the CPU cool-down, and the port table's.

Drives the real run_one() and cooldown() with every tool stubbed and `sleep` recorded, so
nothing is started and nothing waits.
"""

import os
import pathlib
import re
import subprocess
import unittest

from test_h2load import H2


ROOT = pathlib.Path(__file__).resolve().parents[2]


def function(path, name):
    return re.search(rf"^{name}\(\) \{{\n.*?^\}}", (ROOT / path).read_text(), re.MULTILINE | re.DOTALL)[0]


HARNESS = '''
set -euo pipefail
source "$1"
parse_profile() { PROF_ENDPOINT=h2; PROF_PIPELINE=1; PROF_CPU=1; PROF_REQ=1; }
endpoint_tool() { echo h2load; }
banner() { :; }
info() { echo "[info] $*"; }
warn() { echo "$*" >&2; }
framework_start() { :; }
framework_wait_ready() { return 0; }
framework_stop() { :; }
stats_start() { :; }
stats_stop() { :; }
cpu_acct_start() { :; }
cpu_acct_stop() { :; }
sleep() { echo "SLEEP $1"; }
h2load_build_args() { echo ignored; }
h2load_check_version() { return 0; }
h2load_run() { printf '%s\\n' "$LOAD_OUTPUT"; }
save_result() { :; }
dump_benchmark_logs() { :; }
save_benchmark_logs() { :; }
FRAMEWORK=sample
CONTAINER_NAME=sample
DURATION=5s
SAVE_RESULTS=false
STATS_AVG_CPU=1%
STATS_PEAK_MEM=1MiB
STATS_BREAKDOWN=""
declare -A PROFILES=([baseline-h2]=ignored)
declare -A BEST_M
'''


class CooldownTests(unittest.TestCase):
    def pauses(self, conns, runs=3, cooldown_run=15):
        """The pauses one test takes, in order: ('cool', seconds) or ('sleep', seconds)."""
        script = (HARNESS + function("scripts/lib/common.sh", "cooldown") + "\n" + function("scripts/benchmark.sh", "run_one")
                  + f"\nRUNS={runs}\nCOOLDOWN_RUN={cooldown_run}\n"
                  + f"run_one baseline-h2 {conns}\n")
        result = subprocess.run(["bash", "-c", script, "test", str(ROOT / "scripts/lib/tools/h2load.sh")],
                                env={**os.environ, "LOAD_OUTPUT": H2}, capture_output=True, text=True, check=False)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        out = []
        for line in result.stdout.splitlines():
            m = re.match(r"^\[info\] cooling down (\d+)s \(between runs\)$", line)
            if m:
                out.append(("cool", int(m.group(1))))
                continue
            m = re.match(r"^SLEEP (\d+)$", line)
            if m:
                out.append(("sleep", int(m.group(1))))
        # a cool-down announces itself and then sleeps: count the pair once
        merged, announced = [], None
        for p in out:
            if p[0] == "sleep" and announced == p[1]:
                announced = None
                continue
            announced = p[1] if p[0] == "cool" else None
            merged.append(p)
        return merged

    def test_the_cpu_cools_down_between_runs_and_the_port_table_after_the_last(self):
        self.assertEqual(self.pauses(256), [("cool", 15), ("cool", 15), ("sleep", 2)])

    def test_a_longer_port_table_pause_is_covered_by_the_cool_down(self):
        self.assertEqual(self.pauses(32000), [("cool", 15), ("cool", 15), ("sleep", 2)])
        self.assertEqual(self.pauses(48000), [("cool", 15), ("cool", 15), ("sleep", 15)])

    def test_no_cool_down_leaves_the_old_pauses(self):
        self.assertEqual(self.pauses(256, cooldown_run=0), [("sleep", 2)] * 3)
        self.assertEqual(self.pauses(48000, cooldown_run=0), [("sleep", 15)] * 3)

    def test_a_single_run_has_nothing_to_cool_down_from(self):
        self.assertEqual(self.pauses(256, runs=1), [("sleep", 2)])

    def test_every_test_starts_after_the_test_cool_down(self):
        loop = (ROOT / "scripts/benchmark.sh").read_text()
        self.assertRegex(loop, r'for CONNS in "\$\{CONN_COUNTS\[@\]\}"; do\n\s+cooldown "\$COOLDOWN_TEST"')
        self.assertIn('COOLDOWN_TEST="${COOLDOWN_TEST:-30}"', (ROOT / "scripts/lib/common.sh").read_text())
        self.assertIn('COOLDOWN_RUN="${COOLDOWN_RUN:-15}"', (ROOT / "scripts/lib/common.sh").read_text())


if __name__ == "__main__":
    unittest.main()
