"""scripts/bench_queue.py: the job's signature, resolving entries and tests, and the log parser."""

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import bench_queue as q  # noqa: E402


SPEC = {"pr": 1844, "sha": "a" * 40, "framework": "paozhu", "profile": "baseline,json-tls", "save": True,
        "compare": "", "spec_only": False, "resilience_only": False}


def claimed(job="abc234", signature=None, **changes):
    """A job as the lambda's claim answers it, signed over SPEC unless told otherwise."""
    spec = dict(SPEC)
    body = {"id": job, "pr": spec["pr"], "sha": spec["sha"], "framework": spec["framework"], "profile": spec["profile"],
            "save": spec["save"], "compare": spec["compare"], "specOnly": spec["spec_only"],
            "resilienceOnly": spec["resilience_only"], "signature": signature or q.sign("k", job, spec)}
    body.update(changes)
    return body


class SignatureTests(unittest.TestCase):
    def test_a_job_signed_when_queued_verifies(self):
        self.assertTrue(q.verified("k", claimed()))

    def test_every_field_is_covered(self):
        for change in ({"pr": 1845}, {"sha": "b" * 40}, {"framework": "paozhu,other"}, {"profile": "baseline"},
                       {"save": False}, {"compare": "actix"}, {"specOnly": True}, {"resilienceOnly": True}, {"id": "abc235"}):
            with self.subTest(change=change):
                self.assertFalse(q.verified("k", claimed(**change)))

    def test_another_key_does_not_verify(self):
        self.assertFalse(q.verified("other", claimed()))

    def test_a_missing_signature_does_not_verify(self):
        body = claimed()
        del body["signature"]
        self.assertFalse(q.verified("k", body))

    def test_names_a_shell_could_read_are_refused_even_when_signed(self):
        for change in ({"framework": "a;touch x"}, {"profile": "baseline,$(id)"}, {"compare": "x y"}, {"sha": "A" * 40}):
            spec = dict(SPEC)
            spec.update({{"specOnly": "spec_only"}.get(k, k): v for k, v in change.items()})
            with self.subTest(change=change):
                self.assertFalse(q.verified("k", claimed(signature=q.sign("k", "abc234", spec), **change)))

    def test_flags_sign_the_same_however_they_are_spelled(self):
        self.assertEqual(q.canonical("j", dict(SPEC, save=True)), q.canonical("j", dict(SPEC, save="true")))
        self.assertEqual(q.canonical("j", dict(SPEC, save=False)), q.canonical("j", dict(SPEC, save="")))


class ResolveTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        self.pr, self.main = root / "pr", root / "main"
        self.meta(self.pr, "paozhu", type="experimental", tests=["baseline", "json-tls", "connections-5m", "not-a-test"], spec=["h1"])
        self.meta(self.main, "paozhu", type="flagship", tests=["baseline"])
        self.meta(self.pr, "newcomer", type="flagship", tests=["baseline", "async"], resilience=True)
        self.meta(self.pr, "retired", type="emerging", tests=["baseline"], enabled=False)
        self.meta(self.pr, "allowed", type="engine", tests=["connections-5m"])
        (self.pr / "scripts" / "lib").mkdir(parents=True)
        (self.pr / "scripts" / "lib" / "profiles.sh").write_text(
            'declare -A PROFILES=(\n    [baseline]="1|0|0-31,64-95|4096|"\n    [json-tls]="1|0|0-31,64-95|4096,16384|json-tls"\n'
            '    [async]="1|0|$DB_SERVER_CPUS|32000|async"\n    [connections-5m]="1|0|0-31|5000000|connections-5m"\n)\n'
            "PROFILE_ORDER=(\n    baseline json-tls\n    # a comment\n    async\n    connections-5m\n)\n")
        (self.pr / "scripts" / "connections-5m-allowlist.json").write_text(json.dumps({"frameworks": ["allowed"]}))

    def tearDown(self):
        self.tmp.cleanup()

    @staticmethod
    def meta(tree, name, **fields):
        (tree / "frameworks" / name).mkdir(parents=True, exist_ok=True)
        (tree / "frameworks" / name / "meta.json").write_text(json.dumps(fields))

    def resolve(self, framework, profile="", **spec):
        return q.resolve(dict(SPEC, framework=framework, profile=profile, **spec), self.pr,
                         lambda name: q.read_json(self.main / "frameworks" / name / "meta.json", self.main))

    def pace(self, test, run, runs=3):
        (self.pr / "scripts" / "lib" / "common.sh").write_text(
            f'DURATION="${{DURATION:-5s}}"\nRUNS="${{RUNS:-{runs}}}"\n'
            f'COOLDOWN_TEST="${{COOLDOWN_TEST:-{test}}}"\nCOOLDOWN_RUN="${{COOLDOWN_RUN:-{run}}}"\n')

    def test_no_cooldown_where_the_commit_has_none(self):
        self.assertEqual(self.resolve("paozhu")[0]["cooldown"], 0)

    def test_the_cooldown_is_what_benchmark_sh_at_that_commit_will_wait(self):
        self.pace(30, 15)
        # baseline (1 connection count) + json-tls (2): 3 tests of 3 runs -> 3 x 2 x 15 s, and 30 s before each
        self.assertEqual(self.resolve("paozhu")[0]["cooldown"], 3 * 2 * 15 + 3 * 30)
        self.assertEqual(self.resolve("paozhu", "baseline")[0]["cooldown"], 2 * 15 + 30)
        self.assertEqual(self.resolve("paozhu", spec_only=True)[0]["cooldown"], 0)

    def test_every_test_the_entry_subscribes_to_that_benchmark_sh_knows(self):
        [unit] = self.resolve("paozhu")
        self.assertEqual(unit["profiles"], ["baseline", "json-tls"])   # 5m not allowed, not-a-test unknown
        self.assertTrue(unit["spec"])

    def test_the_type_comes_from_main_when_main_has_the_entry(self):
        self.assertEqual(self.resolve("paozhu")[0]["type"], "flagship")
        self.assertEqual(self.resolve("newcomer")[0]["type"], "flagship")

    def test_named_tests_are_kept_only_where_the_entry_subscribes(self):
        units = self.resolve("paozhu,newcomer", "async,json-tls")
        self.assertEqual([(u["framework"], u["profiles"]) for u in units], [("paozhu", ["json-tls"]), ("newcomer", ["async"])])

    def test_connections_5m_only_for_the_allowlist(self):
        self.assertEqual(self.resolve("allowed")[0]["profiles"], ["connections-5m"])

    def test_a_meta_json_that_leads_out_of_the_tree_is_not_read(self):
        outside = Path(self.tmp.name) / "outside.json"
        outside.write_text(json.dumps({"type": "secret", "tests": ["baseline"]}))
        (self.pr / "frameworks" / "sneaky").mkdir()
        (self.pr / "frameworks" / "sneaky" / "meta.json").symlink_to(outside)
        [unit] = self.resolve("sneaky")
        self.assertEqual((unit["type"], unit["profiles"]), ("", []))

    def test_all_is_every_enabled_subscriber(self):
        self.assertEqual([u["framework"] for u in self.resolve("all", "baseline")], ["newcomer", "paozhu"])


LOG = """\
2026-12-03T18:11:00.1000000Z ##[group]Run actions/checkout@v5
2026-12-03T18:11:25.0000000Z ##[endgroup]
2026-12-03T18:11:26.0000000Z [36;1m  m = re.match(r"^=== " + re.escape(fw) + r" / (.+) / (\\d+)c .* ===$", line)[0m
2026-12-03T18:11:26.2000000Z ##[group]benchmark wastnet
2026-12-03T18:11:35.2000000Z === wastnet / connections-1m / 1000000c (tool=zrk) ===
2026-12-03T18:16:00.2000000Z === Best: 249996 req/s (CPU: 1015.3%, Mem: 11.6GiB) ===
2026-12-03T18:16:01.2000000Z === wastnet / json-comp / 4096c (tool=gcannon) ===
2026-12-03T18:16:06.2000000Z [info] cooling down 15s (between runs)
2026-12-03T18:16:31.2000000Z === wastnet / json-comp / 16384c (tool=gcannon) ===
2026-12-03T18:17:01.2000000Z ##[endgroup]
2026-12-03T18:17:01.3000000Z ##[group]spec wastnet
2026-12-03T18:18:01.3000000Z ##[endgroup]
2026-12-03T18:18:02.0000000Z ##[group]benchmark other
2026-12-03T18:18:12.0000000Z ##[endgroup]
"""


class ParseLogTests(unittest.TestCase):
    def test_a_log_splits_into_build_tests_spec_and_overhead(self):
        got = {(s["framework"], s["kind"], s["profile"]): s["seconds"] for s in q.parse_log(LOG, total=420)}
        self.assertEqual(got[("wastnet", "build", "")], 9.0)
        self.assertEqual(got[("wastnet", "profile", "connections-1m")], 266.0)
        self.assertEqual(got[("wastnet", "profile", "json-comp")], 45.0)        # both connection counts, less the cool-down
        self.assertEqual(got[("wastnet", "spec", "")], 60.0)
        self.assertEqual(got[("other", "build", "")], 10.0)                     # no banner: all build
        self.assertEqual(got[("", "job", "")], round(420 - 320.0 - 60.0 - 10.0, 1))

    def test_the_workflow_script_echoed_into_the_log_is_not_a_banner(self):
        self.assertFalse(any(s["profile"] == "(.+)" for s in q.parse_log(LOG)))

    def test_a_group_never_closed_says_nothing(self):
        self.assertEqual(q.parse_log("2026-12-03T18:11:26.2Z ##[group]benchmark x\n"), [])


if __name__ == "__main__":
    unittest.main()
