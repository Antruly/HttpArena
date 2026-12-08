#!/usr/bin/env python3
"""HttpArena's side of the benchmark queue (the lambda in site/queue/).

The lambda keeps the queue and decides its order; GitHub decides what runs. The workflows talk
to it through this script:

  queue     pr-commands.yml, for a /benchmark, /spec or /resilience comment: pins the pull
            request's head commit, resolves the entries and their tests, signs the job with
            QUEUE_SIGNING_KEY, queues it, and comments where it landed and when it should start.
  tick      queue.yml: tells the lambda what GitHub says about the run on the bench host,
            cancels a run a maintainer cancelled, then claims the next job, checks its signature
            and starts benchmark-pr.yml for it.
  seed      by hand: teaches the lambda what each test takes, from recent benchmark-pr logs.
  timings   prints what one job log says each test took, to check the parser.

The signature is what keeps the lambda from deciding what runs: it is made here, with a key the
lambda never sees, over everything benchmark-pr.yml is started with; `tick` refuses a job whose
signature does not match. Whoever holds QUEUE_KEY (the workflows, and maintainers on the page)
can reorder, pin, waive or cancel queued jobs, but every run traces back to a PR comment.

Environment: QUEUE_URL, QUEUE_KEY (the lambda's secret of that name), QUEUE_SIGNING_KEY
(GitHub's only), GITHUB_REPOSITORY, GH_TOKEN for the gh CLI, RUNNER_LOCAL (the repository
variable that pauses the bench host). Standard library only; GitHub through gh.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import hmac
import json
import os
import random
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

NAME = re.compile(r"^[A-Za-z0-9._-]{1,64}$")
SHA = re.compile(r"^[0-9a-f]{40}$")
COMMANDS = ("benchmark", "benchmark-multiple", "benchmark-test", "spec", "resilience")
WORKFLOW = "benchmark-pr.yml"

# a dispatched job whose run GitHub never shows is put back after this long
LOST_AFTER = dt.timedelta(minutes=20)

# job ids: letters and digits that cannot be mistaken for each other, as the lambda takes them
ID_LETTERS = "23456789abcdefghjkmnpqrstuvwxyz"


# ── the job as benchmark-pr.yml takes it, and its signature ──────────────────────────────────

def flag(value) -> bool:
    return value is True or str(value).lower() == "true"


def canonical(job: str, spec: dict) -> str:
    """Everything benchmark-pr.yml is started with, one field a line, in a fixed order."""
    return "\n".join([
        "httparena-queue-v1",
        job,
        str(int(spec["pr"])),
        spec["sha"],
        spec["framework"],
        spec.get("profile") or "",
        "true" if flag(spec.get("save")) else "false",
        spec.get("compare") or "",
        "true" if flag(spec.get("spec_only")) else "false",
        "true" if flag(spec.get("resilience_only")) else "false",
    ])


def sign(key: str, job: str, spec: dict) -> str:
    return hmac.new(key.encode(), canonical(job, spec).encode(), hashlib.sha256).hexdigest()


def well_formed(job: str, spec: dict) -> bool:
    """The names a job may carry: what pr-commands.yml lets through, nothing a shell could read."""
    frameworks = spec.get("framework") or ""
    profiles = spec.get("profile") or ""
    return (bool(NAME.match(job or "")) and str(spec.get("pr", "")).isdigit() and bool(SHA.match(spec.get("sha") or ""))
            and (frameworks == "all" or (frameworks != "" and all(NAME.match(f) for f in frameworks.split(","))))
            and (profiles == "" or all(NAME.match(p) for p in profiles.split(",")))
            and (not spec.get("compare") or bool(NAME.match(spec["compare"]))))


def verified(key: str, claimed: dict) -> bool:
    """A job the lambda handed out, checked against the signature made when it was approved."""
    spec = {"pr": claimed.get("pr"), "sha": claimed.get("sha"), "framework": claimed.get("framework"),
            "profile": claimed.get("profile"), "save": claimed.get("save"), "compare": claimed.get("compare"),
            "spec_only": claimed.get("specOnly"), "resilience_only": claimed.get("resilienceOnly")}
    if not well_formed(claimed.get("id", ""), spec):
        return False
    return hmac.compare_digest(sign(key, claimed["id"], spec), claimed.get("signature") or "")


# ── the entries a job runs, and their tests ──────────────────────────────────────────────────

def inside(tree: Path, path: Path) -> bool:
    """Whether a path of a checked-out tree stays in it: a symlink out of it is not read."""
    try:
        return path.resolve().is_relative_to(tree.resolve())
    except OSError:
        return False


def read_json(path: Path, tree: Path):
    try:
        return json.loads(path.read_text()) if inside(tree, path) else None
    except (OSError, ValueError):
        return None


def read_text(path: Path, tree: Path) -> str:
    try:
        return path.read_text() if inside(tree, path) else ""
    except OSError:
        return ""


def profile_order(tree: Path) -> list[str] | None:
    """The tests benchmark.sh knows (PROFILE_ORDER in scripts/lib/profiles.sh), or None."""
    m = re.search(r"^PROFILE_ORDER=\((.*?)^\)", read_text(tree / "scripts" / "lib" / "profiles.sh", tree), re.S | re.M)
    if not m:
        return None
    words = [w for line in m.group(1).splitlines() for w in line.split("#", 1)[0].split()]
    return [w for w in words if NAME.match(w)] or None


def series(tree: Path) -> dict[str, int]:
    """How many connection counts each test runs at (PROFILES in scripts/lib/profiles.sh)."""
    found = {}
    for m in re.finditer(r'^\s*\[([A-Za-z0-9._-]+)\]="([^"]*)"', read_text(tree / "scripts" / "lib" / "profiles.sh", tree), re.M):
        fields = m.group(2).split("|")
        if len(fields) == 5:
            found[m.group(1)] = max(1, len([c for c in fields[3].split(",") if c.strip()]))
    return found


def pacing(tree: Path) -> tuple[int, int, int] | None:
    """benchmark.sh's cool-downs as the commit has them: (before a test, between runs, runs), or None."""
    text = read_text(tree / "scripts" / "lib" / "common.sh", tree)

    def default(name):
        m = re.search(r'^%s="\$\{%s:-(\d+)\}"' % (name, name), text, re.M)
        return int(m.group(1)) if m else None

    test, run, runs = default("COOLDOWN_TEST"), default("COOLDOWN_RUN"), default("RUNS")
    return (test, run, runs or 3) if test is not None and run is not None else None


def resolve(spec: dict, pr_tree: Path, main_meta) -> list[dict]:
    """What benchmark-pr.yml will run, entry by entry, as the pull request's head has it.

    An entry's type comes from main when main has it (`main_meta(name)`), so a pull request
    cannot promote its own entry to flagship for the queue's sake; a new entry's comes from the
    pull request. `cooldown` is what benchmark.sh at this commit will spend cooling the CPU:
    before every test, and between the runs of each.
    """
    wanted = [p for p in (spec.get("profile") or "").split(",") if p]
    known = profile_order(pr_tree)
    counts = series(pr_tree)
    pause = pacing(pr_tree)
    allow = read_json(pr_tree / "scripts" / "connections-5m-allowlist.json", pr_tree) or {}
    allowed_5m = set(allow.get("frameworks") or []) if isinstance(allow, dict) else set()

    if spec["framework"] == "all":
        names = []
        for meta_path in sorted((pr_tree / "frameworks").glob("*/meta.json")):
            meta = read_json(meta_path, pr_tree)
            if not isinstance(meta, dict) or not NAME.match(meta_path.parent.name) or not meta.get("enabled", True):
                continue
            if set(wanted) & set(meta.get("tests") or []):
                names.append(meta_path.parent.name)
    else:
        names = [n for n in spec["framework"].split(",") if NAME.match(n)]

    units = []
    for name in names:
        meta = read_json(pr_tree / "frameworks" / name / "meta.json", pr_tree)
        meta = meta if isinstance(meta, dict) else {}
        on_main = main_meta(name)
        on_main = on_main if isinstance(on_main, dict) else {}
        tests = [t for t in (meta.get("tests") or []) if isinstance(t, str) and NAME.match(t)]
        profiles = [p for p in wanted if p in tests] if wanted else list(tests)
        if known is not None:
            profiles = [p for p in profiles if p in known]
        if "connections-5m" in profiles and name not in allowed_5m:
            profiles.remove("connections-5m")
        cooldown = 0
        if pause and not spec.get("spec_only") and not spec.get("resilience_only"):
            n = sum(counts.get(p, 1) for p in profiles)
            cooldown = n * (pause[2] - 1) * pause[1] + n * pause[0]
        units.append({
            "framework": name,
            "type": str(on_main.get("type") or meta.get("type") or "")[:32],
            "profiles": profiles,
            "spec": bool(meta.get("spec")),
            "resilience": bool(meta.get("resilience")),
            "cooldown": cooldown,
        })
    return units


def git_show_json(tree: Path, ref_path: str):
    """A JSON file from another commit of the checkout, or None."""
    result = subprocess.run(["git", "-C", str(tree), "show", ref_path], capture_output=True, text=True)
    try:
        return json.loads(result.stdout) if result.returncode == 0 else None
    except ValueError:
        return None


# ── what a run's log says each part took ─────────────────────────────────────────────────────

_TS = r"(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?Z) "
_GROUP = re.compile(_TS + r"##\[group\](benchmark|spec|resilience) ([A-Za-z0-9._-]+)\s*$")
_END = re.compile(_TS + r"##\[endgroup\]")
_BANNER = re.compile(_TS + r"=== ([A-Za-z0-9._-]+) / ([A-Za-z0-9._-]+) / (\d+)c \(tool=")
_COOL = re.compile(_TS + r"\[info\] cooling down (\d+)s")


def _when(stamp: str) -> float:
    stamp = stamp.rstrip("Z")
    if "." in stamp:
        whole, frac = stamp.split(".")
        stamp = whole + "." + frac[:6]
    return dt.datetime.fromisoformat(stamp).replace(tzinfo=dt.timezone.utc).timestamp()


def parse_log(text: str, total: float | None = None) -> list[dict]:
    """Timing samples from a benchmark job's log, which GitHub stamps line by line.

    benchmark-pr.yml wraps each entry's benchmark.sh, spec.sh and resilience.sh in a
    `::group::<kind> <entry>`; benchmark.sh prints `=== <entry> / <test> / <N>c (tool=...) ===`
    before each measurement. A benchmark group splits into the build (up to the first banner)
    and its tests (a banner to the next test's, all connection counts of a test together).
    With `total` (the job's seconds) the rest - checkout, comparison, the comment - is the job's
    own overhead. The CPU cool-downs benchmark.sh announces (`[info] cooling down <N>s`) are left
    out of every part: the queue adds them back as the commit it runs has them.
    """
    groups, current = [], None
    for line in text.splitlines():
        m = _GROUP.match(line)
        if m:
            current = {"kind": m.group(2), "framework": m.group(3), "start": _when(m.group(1)), "end": None, "marks": [], "cool": []}
            groups.append(current)
            continue
        if current is None:
            continue
        m = _END.match(line)
        if m:
            current["end"] = _when(m.group(1))
            current = None
            continue
        m = _BANNER.match(line)
        if m and current["kind"] == "benchmark" and m.group(2) == current["framework"]:
            current["marks"].append((_when(m.group(1)), m.group(3)))
            continue
        m = _COOL.match(line)
        if m and current["kind"] == "benchmark":
            current["cool"].append((_when(m.group(1)), int(m.group(2))))

    samples, inside = [], 0.0
    for g in groups:
        if g["end"] is None:
            continue
        cooling = lambda a, b: sum(n for at, n in g["cool"] if a <= at < b)  # noqa: E731
        seconds = g["end"] - g["start"] - cooling(g["start"], g["end"])
        inside += seconds
        if g["kind"] != "benchmark":
            samples.append({"framework": g["framework"], "kind": g["kind"], "profile": "", "seconds": round(seconds, 1)})
            continue
        marks = g["marks"]
        build = (marks[0][0] - g["start"] - cooling(g["start"], marks[0][0])) if marks else seconds
        samples.append({"framework": g["framework"], "kind": "build", "profile": "", "seconds": round(build, 1)})
        per_test: dict[str, float] = {}
        for i, (at, test) in enumerate(marks):
            following = marks[i + 1][0] if i + 1 < len(marks) else g["end"]
            per_test[test] = per_test.get(test, 0.0) + (following - at) - cooling(at, following)
        samples += [{"framework": g["framework"], "kind": "profile", "profile": t, "seconds": round(s, 1)} for t, s in per_test.items()]

    if total is not None and groups and total - inside > 0:
        samples.append({"framework": "", "kind": "job", "profile": "", "seconds": round(total - inside, 1)})
    return [s for s in samples if s["seconds"] > 0]


# ── talking to the lambda and to GitHub ──────────────────────────────────────────────────────

class _NoRedirects(urllib.request.HTTPRedirectHandler):
    """The key goes only where it was sent."""

    def redirect_request(self, *args, **kwargs):
        return None


def queue(method: str, path: str, body=None):
    url = os.environ["QUEUE_URL"].rstrip("/") + "/" + path
    data = None if body is None else json.dumps(body).encode()
    opener = urllib.request.build_opener(_NoRedirects)
    for attempt in range(4):
        request = urllib.request.Request(url, data=data, method=method, headers={
            "X-Queue-Key": os.environ["QUEUE_KEY"], "Content-Type": "application/json", "User-Agent": "httparena-queue"})
        try:
            with opener.open(request, timeout=60) as response:
                text = response.read().decode()
                return json.loads(text) if text else None
        except urllib.error.HTTPError as e:
            detail = e.read().decode(errors="replace")[:500]
            if e.code < 500 or attempt == 3:
                raise SystemExit(f"queue: {method} {path} answered {e.code}: {detail}")
        except (urllib.error.URLError, TimeoutError) as e:
            if attempt == 3:
                raise SystemExit(f"queue: {method} {path} failed: {e}")
        time.sleep(2 ** attempt * 3)


def gh(*args: str, stdin: str | None = None) -> str:
    result = subprocess.run(["gh", *args], input=stdin, capture_output=True, text=True)
    if result.returncode != 0:
        raise RuntimeError(f"gh {' '.join(args[:3])}: {result.stderr.strip()[:500]}")
    return result.stdout


def gh_json(path: str):
    return json.loads(gh("api", path))


def repo() -> str:
    return os.environ.get("GITHUB_REPOSITORY", "http-arena/HttpArena")


def output(**values):
    path = os.environ.get("GITHUB_OUTPUT")
    for k, v in values.items():
        print(f"{k}={v}")
    if path:
        with open(path, "a") as f:
            for k, v in values.items():
                f.write(f"{k}={v}\n")


def parse_time(value: str | None) -> dt.datetime | None:
    if not value:
        return None
    return dt.datetime.fromisoformat(value.replace("Z", "+00:00")).astimezone(dt.timezone.utc)


def human(seconds: float) -> str:
    minutes = max(1, round(seconds / 60))
    if minutes < 60:
        return f"{minutes} min"
    h, m = divmod(minutes, 60)
    return f"{h} h {m} min" if m else f"{h} h"


# ── queue: from a PR comment straight into the queue ─────────────────────────────────────────

def git(tree: Path, *args: str) -> str:
    return subprocess.run(["git", "-C", str(tree), *args], capture_output=True, text=True, check=True).stdout.strip()


def cmd_queue(_):
    e = os.environ
    spec = {
        "pr": int(e["PR_NUMBER"]),
        "framework": e.get("FRAMEWORK", ""),
        "profile": e.get("PROFILE", ""),
        "save": flag(e.get("SAVE")),
        "compare": e.get("COMPARE", ""),
        "spec_only": flag(e.get("SPEC_ONLY")),
        "resilience_only": flag(e.get("RESILIENCE_ONLY")),
    }
    command = e["COMMAND"]
    if command not in COMMANDS:
        raise SystemExit(f"unknown command {command!r}")

    # the pull request's head as checked out: the commit that will be measured
    tree = Path(e.get("PR_TREE", "."))
    spec["sha"] = git(tree, "rev-parse", "HEAD")
    job = "".join(random.SystemRandom().choice(ID_LETTERS) for _ in range(8))
    if not well_formed(job, spec):
        raise SystemExit("the request carries names the queue does not take")

    # main's meta.json for the entries' types; the checkout has main's history already
    git(tree, "fetch", "--quiet", "origin", "main")
    units = resolve(spec, tree, lambda name: git_show_json(tree, f"origin/main:frameworks/{name}/meta.json"))

    pr = gh_json(f"repos/{repo()}/pulls/{spec['pr']}")
    run = f"{e.get('GITHUB_SERVER_URL', 'https://github.com')}/{repo()}/actions/runs/{e.get('GITHUB_RUN_ID', '')}"
    placed = queue("POST", "api/ops/jobs", {
        "id": job, "pr": spec["pr"], "prTitle": pr.get("title") or "", "prAuthor": (pr.get("user") or {}).get("login") or "",
        "requester": e["REQUESTER"], "command": command, "framework": spec["framework"], "profile": spec["profile"],
        "save": spec["save"], "compare": spec["compare"], "specOnly": spec["spec_only"], "resilienceOnly": spec["resilience_only"],
        "sha": spec["sha"], "units": units, "signature": sign(e["QUEUE_SIGNING_KEY"], job, spec),
        "commentUrl": e.get("COMMENT_URL", ""), "requestUrl": run,
    })
    output(job=job, position=placed.get("position") or "")

    position, eta = placed.get("position"), parse_time(placed.get("etaStart"))
    took = human(placed.get("estimateSeconds") or 0)
    wait = max(0.0, (eta - dt.datetime.now(dt.timezone.utc)).total_seconds()) if eta else 0
    page = e["QUEUE_URL"].rstrip("/") + f"/#job-{job}"
    if not position:
        head = "👋 Queued."
    elif wait < 120:
        head = f"👋 Queued: it runs next and should take about {took}."
    else:
        head = (f"👋 Queued at **position {position}**: it should start around {eta:%H:%M} UTC "
                f"(in about {human(wait)}) and take about {took}.")
    body = f"{head} It measures commit `{spec['sha'][:9]}`. [Live queue]({page})"
    if (placed.get("penaltyHours") or 0) >= 0.05:
        body += (f"\n\nIt is placed {placed['penaltyHours']:.1f} h later for fair share: the bench host time your "
                 "benchmarks used lately, and your benchmarks already in the queue.")
    if placed.get("replaced"):
        body += "\n\nIt replaces the same run asked for earlier, which had not started yet."
    if placed.get("paused"):
        body += "\n\nMaintainers are using the bench host right now; the queue goes on when they are done."
    try:
        gh("pr", "comment", str(spec["pr"]), "--repo", repo(), "--body", body)
    except RuntimeError as err:
        print(f"queued, but the comment could not be posted: {err}")     # the job stays queued


# ── tick: what is on the bench host, and what goes next ──────────────────────────────────────

def find_run(job: str) -> dict | None:
    runs = gh_json(f"repos/{repo()}/actions/workflows/{WORKFLOW}/runs?event=workflow_dispatch&per_page=40")
    return next((r for r in runs.get("workflow_runs", []) if f"[q:{job}]" in (r.get("display_title") or "")), None)


def bench_job(run_id) -> dict | None:
    jobs = gh_json(f"repos/{repo()}/actions/runs/{run_id}/jobs").get("jobs", [])
    return next((j for j in jobs if j.get("name") == "benchmark"), None)


def reconcile(active: dict) -> bool:
    """Brings the lambda up to date on one job it thinks is on the bench host.

    Returns whether it still is (or is about to be), so nothing else may start.
    """
    job, run_id = active["id"], active.get("runId")
    if not run_id:
        run = find_run(job)
        if run is None and active.get("cancelRequested"):
            queue("POST", f"api/ops/jobs/{job}/finish", {"conclusion": "cancelled", "timings": [], "note": ""})
            return False
        if run is None:
            dispatched = parse_time(active.get("dispatchedAt"))
            if dispatched and dt.datetime.now(dt.timezone.utc) - dispatched > LOST_AFTER:
                print(f"{job}: no run on GitHub {LOST_AFTER} after it was dispatched; back in the queue")
                queue("POST", f"api/ops/jobs/{job}/requeue", {"note": "Its run never showed up on GitHub; it was put back in line."})
                return False
            return True
        run_id = run["id"]
        queue("POST", f"api/ops/jobs/{job}/dispatched", {"runId": run_id, "runUrl": run.get("html_url", "")})

    if active.get("cancelRequested"):
        try:
            gh("api", "-X", "POST", f"repos/{repo()}/actions/runs/{run_id}/cancel")
            print(f"{job}: cancelled run {run_id}, as a maintainer asked")
        except RuntimeError as err:
            print(f"{job}: could not cancel run {run_id} (it may have ended): {err}")

    bench = bench_job(run_id)
    if bench is None:
        run = gh_json(f"repos/{repo()}/actions/runs/{run_id}")
        if run.get("status") != "completed":
            return True
        print(f"{job}: run {run_id} ended without a benchmark job")
        queue("POST", f"api/ops/jobs/{job}/finish", {"conclusion": run.get("conclusion") or "cancelled", "timings": [],
                                                     "note": "The run ended before it reached the bench host."})
        return False

    if bench.get("status") == "completed":
        conclusion = bench.get("conclusion") or "cancelled"
        if conclusion == "skipped":
            # runner-busy: RUNNER_LOCAL was set between the claim and the run
            queue("POST", f"api/ops/jobs/{job}/requeue", {"note": "The bench host was paused when its run started."})
            return False
        timings = []
        started, completed = parse_time(bench.get("started_at")), parse_time(bench.get("completed_at"))
        if started and completed and conclusion in ("success", "failure", "cancelled", "timed_out"):
            try:
                timings = parse_log(gh("api", f"repos/{repo()}/actions/jobs/{bench['id']}/logs"),
                                    (completed - started).total_seconds() if conclusion == "success" else None)
            except RuntimeError as err:
                print(f"{job}: no timings, the log could not be read: {err}")
        queue("POST", f"api/ops/jobs/{job}/finish", {"conclusion": conclusion, "startedAt": bench.get("started_at"),
                                                     "finishedAt": bench.get("completed_at"), "timings": timings, "note": ""})
        print(f"{job}: finished, {conclusion}, {len(timings)} timings learned")
        return False

    if bench.get("status") == "in_progress" and active.get("state") == "dispatched":
        queue("POST", f"api/ops/jobs/{job}/start", {"startedAt": bench.get("started_at")})
        print(f"{job}: running since {bench.get('started_at')}")
    return True


def dispatch(claimed: dict):
    job = claimed["id"]
    inputs = {
        "pr": str(claimed["pr"]), "framework": claimed["framework"], "profile": claimed.get("profile") or "",
        "save": "true" if claimed.get("save") else "", "compare": claimed.get("compare") or "",
        "spec_only": "true" if claimed.get("specOnly") else "", "resilience_only": "true" if claimed.get("resilienceOnly") else "",
        "job": job, "sha": claimed["sha"],
    }
    try:
        gh("api", "-X", "POST", f"repos/{repo()}/actions/workflows/{WORKFLOW}/dispatches", "--input", "-",
           stdin=json.dumps({"ref": "main", "inputs": inputs}))
    except RuntimeError as err:
        queue("POST", f"api/ops/jobs/{job}/requeue", {"note": "GitHub refused to start its run; it will be tried again."})
        raise SystemExit(f"{job}: dispatch failed: {err}")
    print(f"{job}: started {WORKFLOW} for #{claimed['pr']} ({claimed['framework']} / {claimed.get('profile') or 'every test'})")

    # name the run, and say when it is on the bench host, if that happens in the next minutes
    for _ in range(24):
        time.sleep(5)
        run = find_run(job)
        if run:
            queue("POST", f"api/ops/jobs/{job}/dispatched", {"runId": run["id"], "runUrl": run.get("html_url", "")})
            for _ in range(18):
                bench = bench_job(run["id"])
                if bench and bench.get("started_at") and bench.get("status") in ("in_progress", "completed"):
                    queue("POST", f"api/ops/jobs/{job}/start", {"startedAt": bench["started_at"]})
                    return
                time.sleep(5)
            return


def cmd_tick(args):
    paused = os.environ.get("RUNNER_LOCAL") == "true"
    queue("POST", "api/ops/runner", {"paused": paused})
    current = queue("GET", "api/ops/current") or {}

    busy = False
    for active in current.get("active") or []:
        busy = reconcile(active) or busy
    if busy:
        print("the bench host is busy")
        return
    if paused:
        print("the bench host is paused (RUNNER_LOCAL)")
        return

    key = os.environ["QUEUE_SIGNING_KEY"]
    for _ in range(5):
        claim = queue("POST", "api/ops/claim") or {}
        claimed = claim.get("job")
        if not claimed:
            print(f"nothing to start: {claim.get('reason')}")
            return
        if not verified(key, claimed):
            print(f"{claimed.get('id')}: its signature does not match what was approved; refused")
            queue("POST", f"api/ops/jobs/{claimed['id']}/finish", {"conclusion": "rejected", "timings": [],
                                                                    "note": "Refused: it does not match what was approved."})
            continue
        if args.dry_run:
            print(f"dry run, would start: {json.dumps(claimed)}")
            queue("POST", f"api/ops/jobs/{claimed['id']}/requeue", {"note": "dry run"})
            return
        dispatch(claimed)
        return


# ── timings from the logs of past runs ───────────────────────────────────────────────────────

def cmd_seed(args):
    runs = gh_json(f"repos/{repo()}/actions/workflows/{WORKFLOW}/runs?status=completed&per_page={min(args.runs, 100)}")
    samples = []
    for run in reversed(runs.get("workflow_runs", [])):          # oldest first: the newest weigh most
        if run.get("conclusion") not in ("success", "failure"):
            continue
        bench = bench_job(run["id"])
        if not bench or not bench.get("started_at") or not bench.get("completed_at"):
            continue
        try:
            log = gh("api", f"repos/{repo()}/actions/jobs/{bench['id']}/logs")
        except RuntimeError:
            continue
        total = (parse_time(bench["completed_at"]) - parse_time(bench["started_at"])).total_seconds()
        found = parse_log(log, total if run["conclusion"] == "success" else None)
        samples += found
        print(f"run {run['id']}: {len(found)} timings")
    learned = queue("POST", "api/ops/timings", {"timings": samples})
    print(f"learned {learned.get('samples')} samples; the lambda knows {learned.get('keys')} timings")


def cmd_timings(args):
    for s in parse_log(Path(args.log).read_text(errors="replace")):
        print(f"{s['framework'] or '-':28s} {s['kind']:10s} {s['profile'] or '':22s} {s['seconds']:8.1f}s")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("queue").set_defaults(run=cmd_queue)
    tick = sub.add_parser("tick")
    tick.add_argument("--dry-run", action="store_true", help="claim and verify, but put the job back instead of starting it")
    tick.set_defaults(run=cmd_tick)
    seed = sub.add_parser("seed")
    seed.add_argument("--runs", type=int, default=100)
    seed.set_defaults(run=cmd_seed)
    timings = sub.add_parser("timings")
    timings.add_argument("log")
    timings.set_defaults(run=cmd_timings)
    args = parser.parse_args()
    args.run(args)


if __name__ == "__main__":
    sys.exit(main())
