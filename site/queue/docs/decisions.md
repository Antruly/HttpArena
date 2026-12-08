# Decisions

## The source is in the HttpArena repository

The code lives in HttpArena's `site/queue/`, beside the workflows that feed it
(`scripts/bench_queue.py`, `.github/workflows/queue.yml`, `pr-commands.yml`, `benchmark-pr.yml`), so a
change to the protocol is reviewed in one pull request. A version of the lambda is saved from there
(tests/README.md says how); nothing here is edited by hand.

## The lambda holds the order; GitHub holds what runs

There is no approval: a request is queued the moment it is commented (pr-commands.yml). The
bench host still runs only what a PR comment asked for. The workflow pins the pull request's head
at that moment and signs the job - id, pull request, commit, entries, tests, flags - with
`QUEUE_SIGNING_KEY`, a GitHub secret this lambda never sees. The lambda stores the signature and
hands it back on `claim`; the queue workflow checks it before it starts `benchmark-pr.yml`, and
refuses (marks rejected) anything that does not verify. Whoever holds `QUEUE_KEY` - the workflows,
and maintainers on the page - can reorder, pin, waive, hold or empty the queue, but cannot start a
run no comment asked for. The id is made by the workflow, since the signature covers it; the
lambda refuses an id it has. Code pushed after a request is not what that request runs.

Without approval, anybody who can comment on a pull request gets its code run on the bench host.
That was the owner's choice (2026-12-05); the signature only keeps the lambda out of it.

## The workflows push; the lambda never calls out

The lambda needs no connectivity and no GitHub token: `pr-commands.yml` queues jobs, and `queue.yml` (every five minutes, when a request is queued, and at the end of every run) reports what GitHub says about
the job on the bench host, then claims the next one. Everything under `api/ops/` sits behind the
`X-Queue-Key` header (Keys.cs), compared in constant time, read per request so a new key needs no
deploy.

## One writer, and claims that cannot overlap

Every change takes `_write` (Queue.cs), a semaphore around a context of its own. `claim` therefore
sees and changes the state in one step: it hands out a job only when none is dispatched or running
and the bench host is not paused, and never the same job twice. The database is the platform's
SQLite, one writer anyway; the semaphore makes the rule hold without relying on that.

## Maintainers' controls

The same key as the workflows' (`QUEUE_KEY`): a maintainer can do nothing the workflows cannot,
and none of it starts a run. The page keeps the key in the tab (sessionStorage), or on the device
when asked to (localStorage), and sends it only to this lambda's `api/ops/`.

- **Move** shifts a job's effective time to halfway between the two it goes between
  (`offset_hours`). The order is recomputed later, so a move holds as long as nothing else
  changes much; it never passes a pinned job.
- **Run next** pins it (`bumped_at`); unpinning puts it back where the rules place it.
- **No wait** waives its fair-share wait (`waived`).
- **Cancel** takes a waiting job out at once. A job on the bench host gets `cancel_requested`;
  queue.yml cancels its run on GitHub at its next tick, and the run's end finishes the job.

## The order is computed, never stored

Nothing about positions is kept but what maintainers set: Planner.cs derives the order and the
ETAs from the jobs and the learned timings each time a snapshot is made, so a rule change applies
to everything already waiting. Its rules, as constants in Planner.cs:

- effective time = request time − 4 h (every entry flagship or emerging) + the fair-share wait +
  a maintainer's offset;
- the fair-share wait applies to benchmark requests only (not `spec` or `resilience`) and not to
  users on the whitelist: 1 h per hour of the bench host the requester's benchmarks used lately,
  each run's hours halved every 48 h, nothing older than 7 days, plus their own benchmarks
  already placed ahead in this queue; a maintainer can waive it per job;
- a pinned job goes first, earliest pin first.

Ties break on request time, then id, so the order is stable. A job's effective time never moves
later once its requester stops asking, so nobody waits forever.

The whitelist is a setting (`whitelist`, comma separated), MDA2AV when unset, edited on the page.

## Estimates are learned from the logs

`bench_queue.py` reads each finished run's job log (GitHub timestamps every line) and splits it at the
`##[group]benchmark <entry>` groups and the `=== <entry> / <test> / <N>c` banners into an image
build, each test, the compliance suites and the resilience suite. Queue.cs blends each sample into
`{entry}|{test}` (weight 0.5: an entry's last runs matter most) and `*|{test}` (0.2). Estimates.cs
uses the entry's own number, else the all-entries one, else built-in defaults - the medians of ~95
runs from December 2026. A job whose entries could not be resolved gets a rough guess.

The CPU cool-downs benchmark.sh takes between tests and runs are not learned: the parser leaves
out every `[info] cooling down <N>s` it finds, and each unit carries the cool-down its commit will
take (`cooldown`, from that commit's `COOLDOWN_TEST`, `COOLDOWN_RUN` and `RUNS`, and the connection
counts of its tests). So the numbers stay right for branches with and without them.

## Times as ISO 8601 text, flags as 0 and 1

As demo-crud does: a value converter writes UTC times as `O`-format text, which sorts as it should
in SQL comparisons, and booleans as integers. Columns are snake_case and mapped explicitly in
Store.cs (the code guard refuses walking the model's properties).

## Live updates with server-sent events

`events` sends the whole snapshot when a page connects, whenever a job moves (Hub.cs puts one
signal in each page's queue of one), and once a minute regardless, since the ETAs move on with the
clock. Comments in between keep proxies from closing the stream. A snapshot is computed at most once
per change or 15 seconds, however many pages ask. The page counts down between snapshots against the
server's clock.

## The page

The board's rack look (http-arena.com): its colours, LEDs and LCDs, and its fonts copied into
`resources/web/fonts/` (all SIL OFL). The header links back to the board's sections. Everything the
pull request author wrote (the title) is escaped before it reaches the page, and only
`https://github.com/` links are followed. Avatars come from GitHub. `design/og.py` renders the social
card. The "Made with GenHTTP Lambda" line links with `rel="nofollow"` while the lambda has no domain
of its own; with one it becomes plain text.

## What was left out

- Requesters cannot cancel their own runs from the page: there are no accounts, only the key.
- Runs started by hand outside the queue are not tracked.
